use crate::cli::arg_value;
use crate::{app, handlers, keys, models, ui};

use app::App;
use crossterm::event::{self, Event, KeyEventKind, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{backend::CrosstermBackend, Terminal};
use std::io;
use std::time::{Duration, Instant};

fn rect_contains(rect: ratatui::layout::Rect, x: u16, y: u16) -> bool {
    x >= rect.x && x < rect.x + rect.width && y >= rect.y && y < rect.y + rect.height
}

pub fn run_app() -> anyhow::Result<()> {
    let mut app = App::new()?;
    // main() has already entered the alternate screen and enabled raw mode:
    // the TUI owns the terminal from here on, so git_cmd may hand it to
    // git for interactive push/pull/fetch.
    app.tui_active = true;
    // Combine CLI flag, environment overrides and config into the effective
    // mode before resolving glyphs/truecolor.
    app.config.display.glyphs = ui::effective_glyph_mode(
        arg_value("--glyphs").or_else(|| arg_value("-g")).as_deref(),
        &app.config.display.glyphs,
    );
    app.config.display.truecolor = ui::effective_truecolor_mode(
        arg_value("--truecolor")
            .or_else(|| arg_value("-t"))
            .as_deref(),
        &app.config.display.truecolor,
    );
    app.config.display.keyboard = keys::effective_keyboard_mode(
        arg_value("--keyboard")
            .or_else(|| arg_value("-k"))
            .as_deref(),
        &app.config.display.keyboard,
    );
    // The theme, transparency and clipboard timeout flags override the
    // config for this run only. They are applied to the in-memory config
    // rather than to a separate layer, so everything downstream - the UI
    // colors, the editor's generator, the clipboard timer - sees one
    // consistent set of values, and nothing is written back to disk.
    //
    // Validation already ran in main(), before the terminal was taken over;
    // an invalid value cannot reach here.
    let cli = crate::cli::overrides().unwrap_or_default();
    if let Some(theme) = cli.theme {
        app.config.colors.theme = theme;
    }
    if let Some(transparent) = cli.transparent {
        app.config.colors.transparent = transparent;
    }
    if let Some(seconds) = cli.timeout_seconds {
        app.config.clipboard.timeout_seconds = seconds;
    }
    // The keyboard platform must be resolved BEFORE the first draw: the
    // help body and the status bar advertise chords through keys::advertised.
    keys::set_keyboard(keys::resolve_keyboard(&app.config.display.keyboard));
    ui::set_glyphs(ui::resolve_glyphs(&app.config.display.glyphs));
    ui::set_truecolor(&app.config.display.truecolor);
    if let Some(entry_path) = arg_value("--entry").or_else(|| arg_value("-e")) {
        app.select_initial_entry(&entry_path);
    }
    let stdout = io::stdout();
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;
    let tick_rate = Duration::from_millis(100);
    let mut last_tick = Instant::now();

    loop {
        let size = terminal.size()?;
        terminal.draw(|f| ui::draw(f, &mut app))?;

        // Pulse a prompt as it is raised, whatever raised it. Doing it here
        // rather than at each `mode = Confirm*` site means a new prompt
        // cannot be added without getting the pulse: there are five raising
        // sites across the editor, menu, git and delete flows, and a missed
        // one would be silent. Detecting the transition needs the previous
        // mode, so this is the one place that sees every change.
        let mode_before = app.mode;

        let timeout = tick_rate
            .checked_sub(last_tick.elapsed())
            .unwrap_or_else(|| Duration::from_secs(0));

        if crossterm::event::poll(timeout)? {
            match event::read()? {
                Event::Key(key) => {
                    if key.kind == KeyEventKind::Press {
                        handle_key_event(&mut app, key)?;
                    }
                }
                Event::Mouse(mouse) => {
                    handle_mouse_event(&mut app, mouse, size)?;
                }
                Event::FocusGained => {
                    app.on_focus_gained();
                }
                _ => {}
            }
        }

        // Only pulse when ARRIVING at a prompt from outside one. Moving
        // between prompts is a step within a flow the user is already in -
        // Move staging a ConfirmMove, or backing out of it - and alerting
        // again there is noise: they know where they are, they just put
        // themselves there deliberately. The refusal paths still re-arm the
        // pulse on any rejected input, which is the case that needs it.
        if arrived_at_prompt(mode_before, app.mode) {
            app.pulse_prompt();
        }

        // A tty-handoff subcommand (push/pull/fetch) left and re-entered
        // the alternate screen: EnterAlternateScreen clears on entry, so
        // ratatui's diff would consider every cell unchanged and repaint
        // nothing. Force a full clear before the next draw.
        if app.needs_clear {
            terminal.clear()?;
            app.needs_clear = false;
        }

        if last_tick.elapsed() >= tick_rate {
            app.update();
            last_tick = Instant::now();
        }

        if app.should_quit {
            app.wipe_all_sensitive_data();
            break;
        }
    }
    Ok(())
}

/// True when a mode change means the user has ARRIVED at a modal prompt
/// from outside one, which is the only transition worth pulsing.
///
/// Moving between two prompts is a step inside a flow the user is already
/// in - Move staging a ConfirmMove, or a ConfirmMove returning to Move -
/// so alerting again is noise rather than news. Refused input still re-arms
/// the pulse through the refusal paths.
fn arrived_at_prompt(before: models::AppMode, after: models::AppMode) -> bool {
    before != after && after.is_modal_prompt() && !before.is_modal_prompt()
}

fn handle_key_event(app: &mut App, key: crossterm::event::KeyEvent) -> anyhow::Result<()> {
    use crossterm::event::KeyModifiers;
    use models::AppMode;

    // Help is reachable from every mode: Ctrl+/ and F1 anywhere, "?"
    // wherever it is not a printable character. Runs before the per-mode
    // handlers so the universal chord wins over mode-specific bindings.
    if handlers::maybe_open_help(app, &key) {
        return Ok(());
    }

    if app.mode == AppMode::Editor
        && key.code == crossterm::event::KeyCode::Char('s')
        && key.modifiers.contains(KeyModifiers::CONTROL)
    {
        match app.save_entry(false) {
            Ok(true) => {
                app.editor = None;
                app.mode = AppMode::Normal;
            }
            Ok(false) => {}
            Err(e) => {
                app.message = Some((format!("Error: {}", e), Instant::now()));
            }
        }
        return Ok(());
    }

    if app.mode == AppMode::ContextMenu {
        return handle_context_menu_keys(app, key.code);
    }

    match app.mode {
        AppMode::Normal => handlers::handle_normal_mode(app, key)?,
        AppMode::Search => handlers::handle_search_mode(app, key.code)?,
        AppMode::Editor => handlers::handle_editor_mode(app, key)?,
        AppMode::Git => handlers::handle_git_mode(app, key)?,
        AppMode::Help => handlers::handle_help_mode(app, key)?,
        AppMode::ConfirmDelete => handlers::handle_confirm_delete(app, key.code)?,
        AppMode::ConfirmSave => handlers::handle_confirm_save(app, key.code)?,
        AppMode::ConfirmDiscard => handlers::handle_confirm_discard(app, key.code)?,
        AppMode::ConfirmMove => handlers::handle_confirm_move(app, key.code)?,
        AppMode::AddFolder => handlers::handle_add_folder_mode(app, key.code)?,
        AppMode::Move => handlers::handle_move_mode(app, key.code)?,
        AppMode::NewStore => handlers::handle_new_store_mode(app, key)?,
        AppMode::ContextMenu => unreachable!(),
    }
    Ok(())
}

fn handle_mouse_event(
    app: &mut App,
    mouse: MouseEvent,
    size: ratatui::layout::Rect,
) -> anyhow::Result<()> {
    use ratatui::layout::{Constraint, Direction, Layout, Rect};

    let (x, y) = (mouse.column, mouse.row);

    let (is_double_click, is_triple_click) =
        if matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left)) {
            let now = Instant::now();
            let count = match app.last_click {
                Some((time, pos, count))
                    if time.elapsed() < Duration::from_millis(400) && pos == (x, y) =>
                {
                    count.saturating_add(1).min(3)
                }
                _ => 1,
            };
            app.last_click = Some((now, (x, y), count));
            (count == 2, count == 3)
        } else {
            (false, false)
        };

    // A pulse is a response to something the user DID, so it must not fire
    // on mere pointer motion: EnableMouseCapture reports every mouse move,
    // and pulsing on those made the prompt strobe whenever the pointer
    // crossed the window. Clicks and wheel events are deliberate; motion is
    // not.
    let is_action = !matches!(mouse.kind, MouseEventKind::Moved);

    match app.mode {
        models::AppMode::Editor => {
            if is_triple_click {
                return handlers::handle_editor_triple_click(app, x, y, size);
            }
            if is_double_click {
                return handlers::handle_editor_double_click(app, x, y, size);
            }
            return handlers::handle_editor_mouse(app, mouse, size);
        }
        models::AppMode::Git => {
            match mouse.kind {
                MouseEventKind::Down(MouseButton::Left) => {
                    // The setup prompts (Uninitialized/AskRemote/AskProxy) are modal,
                    // like ConfirmSave: ignore outside clicks so a stray click cannot
                    // abandon a half-typed remote URL. The Ready pane is non-modal:
                    // clicking outside it exits Git mode and the click falls through
                    // to the shared navigation handling below (tree selection,
                    // search focus, preview).
                    if !matches!(app.git_pane, models::GitPaneState::Ready) {
                        return Ok(());
                    }

                    let main_chunks = Layout::default()
                        .direction(Direction::Vertical)
                        .constraints([Constraint::Min(5), Constraint::Max(2)])
                        .split(size);

                    let main_panes = Layout::default()
                        .direction(Direction::Horizontal)
                        .constraints([Constraint::Percentage(40), Constraint::Percentage(60)])
                        .split(main_chunks[0]);

                    let git_area = main_panes[1];

                    if rect_contains(git_area, x, y) {
                        return Ok(());
                    }

                    app.mode = models::AppMode::Normal;
                    // Fall through to the shared click handling below.
                }
                MouseEventKind::ScrollDown => {
                    app.git_scroll += 3;
                    return Ok(());
                }
                MouseEventKind::ScrollUp => {
                    if app.git_scroll >= 3 {
                        app.git_scroll -= 3;
                    } else {
                        app.git_scroll = 0;
                    }
                    return Ok(());
                }
                _ => {
                    return Ok(());
                }
            }
        }
        models::AppMode::ConfirmSave | models::AppMode::ConfirmDiscard => {
            // Block navigation while a confirmation prompt is pending.
            // The user must answer with the keyboard (y/n/Esc) first. The
            // pulse makes that refusal visible: a click that silently does
            // nothing reads as a broken app, not as a pending question.
            if is_action {
                app.pulse_prompt();
            }
            return Ok(());
        }
        models::AppMode::ConfirmDelete => {
            // A pending y/n prompt is modal, for the same reason as the
            // other confirmations above: the prompt names a target that was
            // fixed when it was raised, so letting a click move the tree
            // selection would leave the sentence describing one entry while
            // the highlight - and any later keyboard action - points at
            // another. That is how the delete flow could abandon its own
            // deletion.
            if is_action {
                app.pulse_prompt();
            }
            return Ok(());
        }
        models::AppMode::ConfirmMove => {
            // The prompt names a source/destination pair fixed when Enter
            // was pressed, so a click must not change what it describes.
            if is_action {
                app.pulse_prompt();
            }
            return Ok(());
        }
        models::AppMode::AddFolder | models::AppMode::Move => {
            // Both prompts are typed into and commit against the selection
            // (Move reads it directly), so a click must not move the tree
            // selection out from under a half-typed name or destination.
            // Pulse like the confirm prompts: a refused click is just as
            // silent here.
            if is_action {
                app.pulse_prompt();
            }
            return Ok(());
        }
        models::AppMode::Help => {
            // The full-screen help view is modal like the setup prompts:
            // ignore mouse input so a click cannot mutate the tree
            // selection hidden underneath it.
            return Ok(());
        }
        models::AppMode::NewStore => {
            // First-run setup is modal: ignore mouse input entirely until
            // the store exists (or the user quits).
            return Ok(());
        }
        _ => {}
    }

    let main_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(5), Constraint::Max(2)])
        .split(size);

    let main_panes = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(40), Constraint::Percentage(60)])
        .split(main_chunks[0]);

    let left_column = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(0)])
        .split(main_panes[0]);

    let search_area = left_column[0];
    let tree_area = left_column[1];
    let preview_area = main_panes[1];

    match mouse.kind {
        MouseEventKind::Moved => {}

        MouseEventKind::Down(MouseButton::Left) => {
            if app.mode == models::AppMode::ContextMenu {
                if let Some(ref menu) = app.context_menu {
                    // Must match the width computed in ui::draw_context_menu:
                    // +6 = 2 padding + 2 border + 2 for the selected item's
                    // rounded caps.
                    let menu_height = menu.items.len() as u16 + 2;
                    let menu_width =
                        menu.items.iter().map(|i| i.label.len()).max().unwrap_or(10) as u16 + 6;
                    let menu_area = Rect::new(menu.x, menu.y, menu_width, menu_height);

                    if rect_contains(menu_area, x, y) {
                        let clicked_row = (y.saturating_sub(menu_area.y + 1)) as usize;
                        if clicked_row < menu.items.len() && menu.items[clicked_row].enabled {
                            let action = menu.items[clicked_row].action.clone();
                            app.execute_menu_action(action);
                        } else {
                            app.context_menu = None;
                            app.mode = models::AppMode::Normal;
                        }
                    } else {
                        app.context_menu = None;
                        app.mode = models::AppMode::Normal;
                    }
                }
                return Ok(());
            }

            if rect_contains(search_area, x, y) {
                app.mode = models::AppMode::Search;
                app.search_query.clear();
                app.rebuild_filtered();
            } else if rect_contains(tree_area, x, y) && !app.filtered_entries.is_empty() {
                let row = if y > tree_area.y && y < tree_area.y + tree_area.height - 1 {
                    (y - tree_area.y - 1) as usize
                } else {
                    return Ok(());
                };
                let entry_idx = app.scroll_offset + row;

                if entry_idx < app.filtered_entries.len() {
                    app.selected = entry_idx;
                    app.clear_preview();

                    if is_double_click {
                        if let Some(&idx) = app.filtered_entries.get(app.selected) {
                            let entry = &app.entries[idx];
                            if entry.is_dir {
                                app.toggle_folder();
                            } else if let Err(e) = app.decrypt_current_entry(true) {
                                app.message = Some((format!("Error: {}", e), Instant::now()));
                            }
                        }
                    }
                }
            } else if rect_contains(preview_area, x, y) && app.current_content.is_some() {
                let relative_y = y.saturating_sub(preview_area.y + 1) as usize;
                let display_line = relative_y + app.preview_scroll_offset;
                if display_line == 1 {
                    app.show_password = !app.show_password;
                    app.preview_selected_line = Some(0);
                } else if display_line >= 3 {
                    let content_idx = display_line - 2;
                    if let Some(ref c) = app.current_content {
                        if content_idx < c.lines.len() {
                            app.preview_selected_line = Some(content_idx);
                        }
                    }
                }
            }
        }

        MouseEventKind::Down(MouseButton::Right) => {
            if rect_contains(tree_area, x, y) || rect_contains(preview_area, x, y) {
                if rect_contains(tree_area, x, y) && !app.filtered_entries.is_empty() {
                    let row = if y > tree_area.y && y < tree_area.y + tree_area.height - 1 {
                        (y - tree_area.y - 1) as usize
                    } else {
                        return Ok(());
                    };
                    let entry_idx = app.scroll_offset + row;
                    if entry_idx < app.filtered_entries.len() {
                        app.selected = entry_idx;
                    }
                }
                app.show_context_menu(x, y);
            }
        }

        MouseEventKind::ScrollUp => {
            if rect_contains(tree_area, x, y) && !app.filtered_entries.is_empty() {
                app.move_selection(-1);
            } else if rect_contains(preview_area, x, y) && app.current_content.is_some() {
                if app.preview_scroll_offset >= 3 {
                    app.preview_scroll_offset -= 3;
                } else {
                    app.preview_scroll_offset = 0;
                }
            }
        }

        MouseEventKind::ScrollDown => {
            if rect_contains(tree_area, x, y) && !app.filtered_entries.is_empty() {
                app.move_selection(1);
            } else if rect_contains(preview_area, x, y) && app.current_content.is_some() {
                app.preview_scroll_offset += 3;
            }
        }
        _ => {}
    }

    Ok(())
}

fn handle_context_menu_keys(app: &mut App, code: crossterm::event::KeyCode) -> anyhow::Result<()> {
    let Some(ref mut menu) = app.context_menu else {
        app.mode = models::AppMode::Normal;
        return Ok(());
    };

    match code {
        crossterm::event::KeyCode::Esc => {
            app.context_menu = None;
            app.mode = models::AppMode::Normal;
        }
        crossterm::event::KeyCode::Up => {
            if menu.selected > 0 {
                menu.selected -= 1;
            }
        }
        crossterm::event::KeyCode::Down => {
            if menu.selected < menu.items.len().saturating_sub(1) {
                menu.selected += 1;
            }
        }
        crossterm::event::KeyCode::Enter if menu.items[menu.selected].enabled => {
            let action = menu.items[menu.selected].action.clone();
            app.execute_menu_action(action);
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyModifiers, MouseEvent};
    use models::AppMode;
    use ratatui::layout::Rect;

    fn mouse_down(x: u16, y: u16) -> MouseEvent {
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: x,
            row: y,
            modifiers: KeyModifiers::NONE,
        }
    }

    /// A tree row's screen position for the default 80x24 layout: the
    /// search box takes 3 rows, so the first entry sits on row 4 inside
    /// the tree pane that starts at row 3.
    const TREE_ROW_1: u16 = 4;
    const TREE_COL: u16 = 5;

    fn size() -> Rect {
        Rect::new(0, 0, 80, 24)
    }

    #[test]
    fn test_click_moves_selection_in_normal_mode() {
        // Baseline: the click handling the modal arms below suppress does
        // move the selection when no prompt is pending.
        let mut app = crate::handlers::app_with_entries(&["one", "two", "three"]);
        assert_eq!(app.selected, 0);

        handle_mouse_event(&mut app, mouse_down(TREE_COL, TREE_ROW_1 + 1), size()).unwrap();
        assert_eq!(
            app.selected, 1,
            "a plain click must move the tree selection"
        );
    }

    #[test]
    fn test_confirm_delete_ignores_clicks() {
        let mut app = crate::handlers::app_with_entries(&["one", "two", "three"]);
        app.selected = 0;
        app.entry_to_delete = Some(0);
        app.mode = AppMode::ConfirmDelete;

        handle_mouse_event(&mut app, mouse_down(TREE_COL, TREE_ROW_1 + 1), size()).unwrap();

        assert_eq!(
            app.selected, 0,
            "a click must not move the selection away from the entry a delete prompt names"
        );
        assert_eq!(
            app.mode,
            AppMode::ConfirmDelete,
            "the prompt must survive a click so y/n can still answer it"
        );
        assert_eq!(
            app.entry_to_delete,
            Some(0),
            "the pending delete target must not be changed by a click"
        );
    }

    #[test]
    fn test_confirm_delete_ignores_right_click_and_scroll() {
        let mut app = crate::handlers::app_with_entries(&["one", "two", "three"]);
        app.selected = 0;
        app.entry_to_delete = Some(0);
        app.mode = AppMode::ConfirmDelete;

        let right = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Right),
            column: TREE_COL,
            row: TREE_ROW_1 + 1,
            modifiers: KeyModifiers::NONE,
        };
        handle_mouse_event(&mut app, right, size()).unwrap();
        assert_eq!(app.selected, 0);
        assert!(
            app.context_menu.is_none(),
            "a right click must not open a context menu over a pending delete prompt"
        );

        let scroll = MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: TREE_COL,
            row: TREE_ROW_1,
            modifiers: KeyModifiers::NONE,
        };
        handle_mouse_event(&mut app, scroll, size()).unwrap();
        assert_eq!(
            app.selected, 0,
            "scrolling must not move the selection either"
        );
        assert_eq!(app.mode, AppMode::ConfirmDelete);
    }

    #[test]
    fn mouse_motion_does_not_pulse_but_clicks_do() {
        // EnableMouseCapture reports every pointer move, so pulsing on any
        // mouse event made the prompt strobe as the pointer crossed the
        // window. Only deliberate input may pulse.
        let mut app = crate::handlers::app_with_entries(&["one", "two", "three"]);
        app.selected = 0;
        app.entry_to_delete = Some(0);
        app.mode = AppMode::ConfirmDelete;

        let moved = MouseEvent {
            kind: MouseEventKind::Moved,
            column: TREE_COL,
            row: TREE_ROW_1,
            modifiers: KeyModifiers::NONE,
        };
        handle_mouse_event(&mut app, moved, size()).unwrap();
        assert!(
            !app.attention_active(),
            "pointer motion alone must not pulse the prompt"
        );

        handle_mouse_event(&mut app, mouse_down(TREE_COL, TREE_ROW_1 + 1), size()).unwrap();
        assert!(
            app.attention_active(),
            "a refused click must pulse the prompt"
        );
    }

    #[test]
    fn test_confirm_move_ignores_clicks() {
        // The prompt names a staged source/destination pair; a click must
        // not move the selection underneath it.
        let mut app = crate::handlers::app_with_entries(&["one", "two", "three"]);
        app.selected = 0;
        app.move_source = Some("one".to_string());
        app.move_dest = Some("two".to_string());
        app.mode = AppMode::ConfirmMove;

        handle_mouse_event(&mut app, mouse_down(TREE_COL, TREE_ROW_1 + 1), size()).unwrap();

        assert_eq!(app.selected, 0, "the staged move must not be disturbed");
        assert_eq!(app.mode, AppMode::ConfirmMove);
        assert_eq!(app.move_dest.as_deref(), Some("two"));
    }

    #[test]
    fn test_move_prompt_ignores_clicks() {
        // Move commits relative to the selection, so a click must not move
        // it out from under a half-typed destination.
        let mut app = crate::handlers::app_with_entries(&["one", "two", "three"]);
        app.selected = 0;
        app.move_source = Some("one".to_string());
        app.mode = AppMode::Move;

        handle_mouse_event(&mut app, mouse_down(TREE_COL, TREE_ROW_1 + 1), size()).unwrap();

        assert_eq!(
            app.selected, 0,
            "the move source must not change under the prompt"
        );
        assert_eq!(app.mode, AppMode::Move);
    }

    #[test]
    fn arriving_at_a_prompt_from_normal_pulses() {
        // The accidental-`d` case: entering a prompt from outside one is
        // exactly what the pulse is for.
        assert!(arrived_at_prompt(AppMode::Normal, AppMode::ConfirmDelete));
        assert!(arrived_at_prompt(AppMode::Normal, AppMode::AddFolder));
        assert!(arrived_at_prompt(AppMode::Git, AppMode::ConfirmDelete));
    }

    #[test]
    fn stepping_between_prompts_does_not_pulse() {
        // Moving a folder: Normal -> Move pulses (arriving), then
        // Move -> ConfirmMove must NOT pulse again - the user is mid-flow
        // and put themselves there deliberately.
        assert!(
            !arrived_at_prompt(AppMode::Move, AppMode::ConfirmMove),
            "staging a move must not re-alert the user"
        );
        // Backing out of the confirm returns to Move: also mid-flow.
        assert!(
            !arrived_at_prompt(AppMode::ConfirmMove, AppMode::Move),
            "cancelling back to Move must not re-alert either"
        );
        // Between two y/n prompts.
        assert!(!arrived_at_prompt(
            AppMode::ConfirmSave,
            AppMode::ConfirmDiscard
        ));
    }

    #[test]
    fn leaving_a_prompt_does_not_pulse() {
        assert!(!arrived_at_prompt(AppMode::ConfirmDelete, AppMode::Normal));
        assert!(!arrived_at_prompt(AppMode::ConfirmDelete, AppMode::Git));
    }

    #[test]
    fn unrelated_mode_changes_do_not_pulse() {
        assert!(!arrived_at_prompt(AppMode::Normal, AppMode::Normal));
        assert!(!arrived_at_prompt(AppMode::Normal, AppMode::Search));
        assert!(!arrived_at_prompt(AppMode::Help, AppMode::Normal));
        assert!(!arrived_at_prompt(AppMode::Editor, AppMode::Git));
    }

    #[test]
    fn add_folder_and_move_clicks_pulse() {
        // These prompts refuse clicks just as silently as the confirm
        // prompts, so they must pulse too.
        for mode in [AppMode::AddFolder, AppMode::Move] {
            let mut app = crate::handlers::app_with_entries(&["one", "two", "three"]);
            app.selected = 0;
            if mode == AppMode::Move {
                app.move_source = Some("one".to_string());
            }
            app.mode = mode;

            handle_mouse_event(&mut app, mouse_down(TREE_COL, TREE_ROW_1 + 1), size()).unwrap();

            assert!(
                app.attention_active(),
                "{mode:?} must pulse on a refused click"
            );
            assert_eq!(app.selected, 0, "{mode:?} must still block the click");
        }
    }

    #[test]
    fn add_folder_motion_does_not_pulse() {
        // The motion exclusion applies here too.
        let mut app = crate::handlers::app_with_entries(&["one", "two", "three"]);
        app.mode = AppMode::AddFolder;

        let moved = MouseEvent {
            kind: MouseEventKind::Moved,
            column: TREE_COL,
            row: TREE_ROW_1,
            modifiers: KeyModifiers::NONE,
        };
        handle_mouse_event(&mut app, moved, size()).unwrap();

        assert!(!app.attention_active());
    }

    #[test]
    fn test_add_folder_prompt_ignores_clicks() {
        let mut app = crate::handlers::app_with_entries(&["one", "two", "three"]);
        app.mode = AppMode::AddFolder;
        app.command_buffer = "half/typed".to_string();

        handle_mouse_event(&mut app, mouse_down(TREE_COL, TREE_ROW_1 + 1), size()).unwrap();

        assert_eq!(app.selected, 0);
        assert_eq!(app.mode, AppMode::AddFolder);
        assert_eq!(app.command_buffer, "half/typed");
    }
}
