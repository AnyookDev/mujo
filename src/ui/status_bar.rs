use super::hints::{
    editor_hints, git_ready_hints, help_hints, key_unit, normal_mode_hints, pack_units,
};
use super::{cap_style, get_colors, glyphs, message_style};
use crate::app::{App, PULL_CONFIRM_SENTENCE};
use crate::models::{AppMode, GitPaneState, NewStoreStage};
use ratatui::{
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span, Text},
    widgets::{Block, Borders, Paragraph},
    Frame,
};

pub(crate) fn clamp_menu_rect(
    click_x: u16,
    click_y: u16,
    menu_w: u16,
    menu_h: u16,
    frame: Rect,
) -> Rect {
    let menu_width = menu_w.min(frame.width);
    let menu_height = menu_h.min(frame.height);
    let menu_x = click_x.min(frame.width.saturating_sub(menu_width));
    let menu_y = click_y.min(frame.height.saturating_sub(menu_height));
    Rect::new(menu_x, menu_y, menu_width, menu_height)
}

pub(crate) fn draw_context_menu(
    f: &mut Frame,
    menu: &crate::models::ContextMenu,
    primary: Color,
    secondary: Color,
    text: Color,
    base_bg: Color,
) {
    let frame = f.size();
    let menu_height = menu.items.len() as u16 + 2;
    // +6 = 2 padding + 2 border + 2 for the selected item's rounded caps,
    // so the pill's right cap stays inside the menu even on long labels.
    let menu_width = menu.items.iter().map(|i| i.label.len()).max().unwrap_or(10) as u16 + 6;

    let area = clamp_menu_rect(menu.x, menu.y, menu_width, menu_height, frame);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(primary));

    let items: Vec<Line> = menu
        .items
        .iter()
        .enumerate()
        .map(|(i, item)| {
            let style = if i == menu.selected {
                Style::default()
                    .bg(primary)
                    .fg(Color::Black)
                    .add_modifier(Modifier::BOLD)
            } else if !item.enabled {
                Style::default().fg(secondary)
            } else {
                Style::default().fg(text)
            };

            if item.label == "---" {
                Line::from("─".repeat(menu_width.saturating_sub(2) as usize))
            } else if i == menu.selected {
                // Rounded-cap pill, matching the sidebar's selection tag: the
                // caps use the terminal background so they blend into the menu,
                // and the body carries the primary color.
                Line::from(vec![
                    Span::styled(glyphs().cap_left, cap_style(primary, base_bg)),
                    Span::styled(
                        format!(" {} ", item.label),
                        Style::default()
                            .fg(Color::Black)
                            .bg(primary)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(glyphs().cap_right, cap_style(primary, base_bg)),
                ])
            } else {
                Line::from(Span::styled(format!(" {} ", item.label), style))
            }
        })
        .collect();

    let paragraph = Paragraph::new(Text::from(items)).block(block);
    f.render_widget(paragraph, area);
}

/// Units for the ConfirmDelete status bar, shared by the delete flow and
/// the pull-confirmation flow (pending_pull says which): only the sentence
/// differs - "Delete <target>?" vs the pull confirmation from
/// PULL_CONFIRM_SENTENCE - while the y/n key units are common to both.
/// Extracted from draw_status_bar so tests can render the real units
/// rather than a copy of their literals.
pub(crate) fn confirm_delete_units(
    pending_pull: bool,
    target: Option<String>,
    text: Color,
    key_style: Style,
    dim: Style,
) -> Vec<Vec<Span<'static>>> {
    let sentence = if pending_pull {
        PULL_CONFIRM_SENTENCE.to_string()
    } else {
        format!(
            "Delete {}? ",
            target.unwrap_or_else(|| "this entry".to_string())
        )
    };
    vec![
        vec![Span::styled(sentence, Style::default().fg(text))],
        key_unit("y", key_style, ":confirm ", dim),
        key_unit("n", key_style, ":cancel", dim),
    ]
}

/// Units for the ConfirmMove status bar. The sentence names the exact
/// source/destination pair the handler staged - both halves come from the
/// held values, never from the live command buffer - so what the user reads
/// is what `y` will commit. Extracted from draw_status_bar so tests can
/// assert on the real units rather than a copy of their literals.
pub(crate) fn confirm_move_units(
    app: &App,
    text: Color,
    key_style: Style,
    dim: Style,
) -> Vec<Vec<Span<'static>>> {
    let source = app.move_source.clone().unwrap_or_default();
    let dest = app.move_dest.clone().unwrap_or_default();

    let mut units = vec![vec![Span::styled(
        format!("Move '{}' \u{2192} '{}'? ", source, dest),
        Style::default().fg(text),
    )]];

    // A destination under a folder that does not exist yet makes the move
    // create it. The old immediate path announced this in app.message,
    // which does not render while a prompt is up, so it rides on the prompt
    // sentence instead - and this is the better moment for it anyway.
    if crate::handlers::move_creates_parent(app, &dest) {
        units.push(vec![Span::styled("(creates the folder) ".to_string(), dim)]);
    }

    units.push(key_unit("y", key_style, ":confirm ", dim));
    units.push(key_unit("n", key_style, ":cancel", dim));
    units
}

/// The style a prompt's spans take while the attention pulse is live: the
/// accent as the text colour, the background left as it is.
///
/// The highlight REPLACES the spans' colours rather than inverting them.
/// The prompts are built from three colours by design - the sentence in the
/// foreground, the keys in the accent, the actions in the secondary - and
/// inverting each independently inverts three different pairs, which reads
/// as noise rather than as a highlight. One uniform style across the whole
/// prompt is what makes the pulse legible.
///
/// No bold: the colour change alone is a strong enough signal, and bold
/// reads as too heavy in a two-row status bar.
///
/// A colour shift rather than a filled block: filling the row competed with
/// the mode pill and key hints sharing the line, and the muted-secondary
/// block read as heavy for a signal this transient.
///
/// The theme may leave the background unset (transparent terminals get
/// Color::Reset). bg(Reset) is the terminal's own background, so the accent
/// text lands on whatever the user is already looking at.
pub(crate) fn attention_style(primary: Color, bg: Color) -> Style {
    Style::default().fg(primary).bg(bg)
}

/// Visible width of a group of spans, in characters. Used to indent a
/// prompt's second line to the width its first line's prefix occupies.
fn spans_width(spans: &[Span]) -> usize {
    spans.iter().map(|s| s.content.chars().count()).sum()
}

/// Recolour the prompt's spans to the attention style. Used by the prompts
/// that build their bar from Lines directly (AddFolder, Move) rather than
/// from the shared units list, so the pulse looks the same whichever path
/// drew the bar.
///
/// Spans that set their own background are left alone: those are the mode
/// pill and the sub-pill (" Add ", " Folder "), which are defined by their
/// backgrounds and must keep them. In the shared-units path the pill is not
/// part of `units` at all, so this keeps both paths consistent - the pulse
/// covers the prompt text and the key hints, never the pills.
///
/// Generic over the span lifetime: these lines borrow from `app` (the typed
/// buffer), so they are not 'static.
fn apply_attention(lines: &mut [Line<'_>], style: Style) {
    for line in lines.iter_mut() {
        for span in line.spans.iter_mut() {
            if span.style.bg.is_none() {
                span.style = style;
            }
        }
    }
}

/// Whether the context slot may show a pending message in this mode.
/// Messages only surface where they are produced, so a stale toast can
/// never hide a prompt. A Ready git pane does take them - blocked and
/// successful syncs report there - but the git setup prompts keep the
/// slot for their own hints.
fn message_slot_available(mode: &AppMode, git_pane: &GitPaneState) -> bool {
    matches!(mode, AppMode::Normal | AppMode::Editor | AppMode::NewStore)
        || (matches!(mode, AppMode::Git) && matches!(git_pane, GitPaneState::Ready))
}

pub(crate) fn draw_status_bar(f: &mut Frame, app: &App, area: Rect) {
    let (primary, secondary, text, bg) = get_colors(app);

    let mode_str = match app.mode {
        AppMode::Normal => "Normal",
        AppMode::Search => "Search",
        AppMode::Editor => "Editor",
        AppMode::Git => "Git",
        AppMode::Help => "Help",
        AppMode::ConfirmDelete => "Confirm",
        AppMode::ConfirmSave => "Confirm",
        AppMode::ConfirmDiscard => "Confirm",
        AppMode::ConfirmMove => "Confirm",
        AppMode::AddFolder => "Add",
        AppMode::Move => "Move",
        AppMode::ContextMenu => "Menu",
        AppMode::NewStore => "New",
    };

    let cyan_bold = Style::default().fg(primary).add_modifier(Modifier::BOLD);
    let dim = Style::default().fg(secondary);

    // The delete confirmation names the target by its store-relative path
    // (e.g. "Delete work/github?"), matching how the other operation
    // prompts and messages reference entries ("Move 'work/github' to:",
    // "Saved work/github") instead of the bare display name.
    let delete_target = if let Some(idx) = app.entry_to_delete {
        app.filtered_entries
            .get(idx)
            .and_then(|&filtered_idx| app.entries.get(filtered_idx))
            .map(|e| {
                let rel_path = e
                    .path
                    .strip_prefix(&app.store_path)
                    .unwrap_or(&e.path)
                    .to_string_lossy()
                    .to_string();
                rel_path
                    .strip_suffix(".gpg")
                    .unwrap_or(&rel_path)
                    .to_string()
            })
    } else {
        None
    };

    let has_message = app.message.is_some();

    // The Preview pane is a sub-view of Normal mode: an entry is decrypted
    // and shown while the tree remains navigable. Surface it in the status
    // bar as "Normal | Preview" so the user can tell the two states apart.
    let preview_active = app.mode == AppMode::Normal && app.current_content.is_some();

    let mode_style = Style::default()
        .bg(primary)
        .fg(Color::Black)
        .add_modifier(Modifier::BOLD);

    if app.mode == AppMode::AddFolder {
        // The prefix - mode pill, sub-pill and the space between - is built
        // separately so the second line can be indented to the width it
        // actually occupies. A hardcoded indent drifts with the glyph mode
        // ("[" vs a nerd-font cap) and with the label length.
        let prefix = vec![
            Span::styled(glyphs().cap_left, cap_style(primary, bg)),
            Span::styled(format!(" {} ", mode_str), mode_style),
            Span::styled(glyphs().cap_right, cap_style(primary, secondary)),
            Span::styled(
                " Folder ",
                Style::default()
                    .fg(primary)
                    .bg(secondary)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(glyphs().cap_right, cap_style(secondary, bg)),
            Span::styled(" ", Style::default()),
        ];
        let indent = spans_width(&prefix);

        let mut line1 = prefix;
        line1.push(Span::styled(
            "Type folder name (e.g., work/vpn): ",
            Style::default().fg(text),
        ));
        line1.push(Span::styled(
            &app.command_buffer,
            Style::default().fg(primary),
        ));

        // Aligned with the message above, not tucked under the pill.
        let line2 = vec![
            Span::styled(" ".repeat(indent), Style::default()),
            Span::styled("Enter", cyan_bold),
            Span::styled(":done  ", Style::default().fg(secondary)),
            Span::styled("Esc", cyan_bold),
            Span::styled(":clear", Style::default().fg(secondary)),
        ];

        let mut lines = vec![Line::from(line1), Line::from(line2)];
        if app.attention_active() {
            apply_attention(&mut lines, attention_style(primary, bg));
        }

        let paragraph = Paragraph::new(Text::from(lines));
        f.render_widget(paragraph, area);
        return;
    }

    if app.mode == AppMode::Move {
        let source = app.move_source.clone().unwrap_or_default();
        // The sub-pill names what is being moved: a directory or a password
        // file, based on the selected entry.
        let move_label = app
            .filtered_entries
            .get(app.selected)
            .and_then(|&idx| app.entries.get(idx))
            .map(|e| if e.is_dir { "Folder" } else { "Password" })
            .unwrap_or("Password");
        let prefix = vec![
            Span::styled(glyphs().cap_left, cap_style(primary, bg)),
            Span::styled(format!(" {} ", mode_str), mode_style),
            Span::styled(glyphs().cap_right, cap_style(primary, secondary)),
            Span::styled(
                format!(" {} ", move_label),
                Style::default()
                    .fg(primary)
                    .bg(secondary)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(glyphs().cap_right, cap_style(secondary, bg)),
            Span::styled(" ", Style::default()),
        ];
        let indent = spans_width(&prefix);

        let mut line1 = prefix;
        line1.push(Span::styled(
            format!("Move '{}' to: ", source),
            Style::default().fg(text),
        ));
        line1.push(Span::styled(
            &app.command_buffer,
            Style::default().fg(primary),
        ));

        // Aligned with the message above, not tucked under the pill.
        let line2 = vec![
            Span::styled(" ".repeat(indent), Style::default()),
            Span::styled("Enter", cyan_bold),
            // ":move" would now overstate what Enter does - it stages the
            // destination and asks. The prompt itself says ":confirm".
            Span::styled(":continue  ", Style::default().fg(secondary)),
            Span::styled("Esc", cyan_bold),
            Span::styled(":cancel", Style::default().fg(secondary)),
        ];

        let mut lines = vec![Line::from(line1), Line::from(line2)];
        if app.attention_active() {
            apply_attention(&mut lines, attention_style(primary, bg));
        }

        let paragraph = Paragraph::new(Text::from(lines));
        f.render_widget(paragraph, area);
        return;
    }

    // The status bar is two rows tall and reads "[ModeBox] | [Context]
    // [helpbar units]". The context slot sits between the mode box and the
    // key hints: a pending operation message (success or error, e.g.
    // "Password store created" or "GPG key not found: ...") takes it over
    // in the theme foreground color (red only for errors); otherwise it
    // carries the
    // state-derived label ("Setup", "New", "Edit", "Preview") in the
    // foreground color. Messages are only surfaced in the modes that
    // produce them - see message_slot_available - so a stale toast can
    // never hide a prompt like "Delete x?" in ConfirmDelete.
    let message_modes = message_slot_available(&app.mode, &app.git_pane);
    let message_text = app
        .message
        .as_ref()
        .map(|(m, _)| m.clone())
        .unwrap_or_default();

    let context: Option<(String, Style, bool)> = if has_message && message_modes {
        // Compute the style BEFORE moving message_text into the tuple:
        // both in one expression would move the String and then borrow it.
        // The bool flags whether the context renders as a sub-pill.
        // Messages always render as plain text (no pill caps); only the
        // state-derived contexts below render as sub-pills.
        let style = message_style(&message_text, text);
        Some((message_text, style, false))
    } else {
        let ctx: Option<String> = match app.mode {
            AppMode::NewStore => Some("Setup".to_string()),
            AppMode::Editor => {
                let is_new = app.editor.as_ref().map(|e| e.is_new).unwrap_or(false);
                Some(if is_new { "New" } else { "Edit" }.to_string())
            }
            AppMode::Git if !matches!(app.git_pane, GitPaneState::Ready) => {
                Some("Setup".to_string())
            }
            AppMode::Normal if !app.jump_buf.is_empty() => Some(format!("jump: {}", app.jump_buf)),
            AppMode::Normal if preview_active => Some("Preview".to_string()),
            AppMode::ContextMenu => Some("Context menu".to_string()),
            // The Confirm modes carry no context sub-pill: their sentence
            // ("Delete x?", "Entry modified!", "Unsaved changes — ...") is
            // rendered as a plain help span ahead of the key hints in the
            // units section below.
            _ => None,
        };
        ctx.map(|c| (c, Style::default().fg(text), true))
    };

    // The helpbar is area.height rows tall (normally two, but one on a
    // short terminal). Content is built as a list of unbreakable units (a
    // keybinding plus its action, or a standalone text chunk) and packed
    // manually: line 1 gets what fits after the mode prefix and context
    // slot, everything else moves to the following full-width rows as
    // complete units. This replaces ratatui's Wrap, which breaks at
    // arbitrary characters and could split a pair like "Ctrl+s:save" or
    // overflow line 1.
    let mut prefix: Vec<Span<'static>> = vec![
        Span::styled(glyphs().cap_left, cap_style(primary, bg)),
        Span::styled(format!(" {} ", mode_str), mode_style),
    ];
    if let Some((ctx, style, is_pill)) = context {
        if is_pill {
            prefix.push(Span::styled(
                glyphs().cap_right,
                cap_style(primary, secondary),
            ));
            prefix.push(Span::styled(
                format!(" {} ", ctx),
                Style::default()
                    .fg(primary)
                    .bg(secondary)
                    .add_modifier(Modifier::BOLD),
            ));
            prefix.push(Span::styled(glyphs().cap_right, cap_style(secondary, bg)));
        } else {
            // Plain message: close the mode pill with its right cap (same
            // as the no-context case), then a single leading space and the
            // message. No secondary background and no caps - prose, not a
            // pill. Errors keep their red foreground; other messages use
            // the theme's foreground color.
            prefix.push(Span::styled(glyphs().cap_right, cap_style(primary, bg)));
            prefix.push(Span::styled(" ".to_string(), dim));
            prefix.push(Span::styled(ctx, style));
        }
        prefix.push(Span::styled(" ".to_string(), dim));
    } else {
        prefix.push(Span::styled(glyphs().cap_right, cap_style(primary, bg)));
        prefix.push(Span::styled(" ", Style::default()));
    }

    let mut units: Vec<Vec<Span<'static>>> = Vec::new();
    let width = area.width as usize;
    let prefix_width: usize = prefix.iter().map(|s| s.content.chars().count()).sum();
    let first_capacity = width.saturating_sub(prefix_width);

    // While a message occupies the context slot, the key hints step aside
    // so the feedback is what the user reads.
    if !(has_message && message_modes) {
        match app.mode {
            AppMode::Normal => {
                units.extend(normal_mode_hints(
                    preview_active,
                    width,
                    area.height as usize,
                    prefix_width,
                    cyan_bold,
                    dim,
                ));
            }
            AppMode::NewStore => match app.new_store_stage {
                NewStoreStage::Confirm => {
                    units.push(key_unit("Y", cyan_bold, ":set up store ", dim));
                    units.push(key_unit("Esc", cyan_bold, ":quit", dim));
                }
                NewStoreStage::AskGpgId => {
                    units.push(key_unit("Enter", cyan_bold, ":create ", dim));
                    units.push(key_unit("Esc", cyan_bold, ":back", dim));
                }
            },
            AppMode::ConfirmDelete => {
                units.extend(confirm_delete_units(
                    app.pending_pull,
                    delete_target.clone(),
                    text,
                    cyan_bold,
                    dim,
                ));
            }
            AppMode::Search => {
                units.push(vec![Span::styled(
                    "Type to filter entries ".to_string(),
                    dim,
                )]);
                units.push(key_unit("Enter", cyan_bold, ":done ", dim));
                units.push(key_unit("Esc", cyan_bold, ":clear", dim));
            }
            AppMode::Editor => {
                units.extend(editor_hints(cyan_bold, dim));
            }
            AppMode::ContextMenu => {
                units.push(key_unit("↑↓", cyan_bold, ":nav ", dim));
                units.push(key_unit("Enter", cyan_bold, ":select ", dim));
                units.push(key_unit("Esc", cyan_bold, ":close", dim));
            }
            AppMode::Git => match app.git_pane {
                GitPaneState::Uninitialized => {
                    units.push(key_unit("Y", cyan_bold, ":set up ", dim));
                    units.push(key_unit("Esc", cyan_bold, ":cancel", dim));
                }
                GitPaneState::AskRemote => {
                    units.push(key_unit("Enter", cyan_bold, ":add remote ", dim));
                    units.push(key_unit("Esc", cyan_bold, ":skip", dim));
                }
                GitPaneState::AskIdentityName | GitPaneState::AskIdentityEmail => {
                    units.push(key_unit("Enter", cyan_bold, ":next ", dim));
                    units.push(key_unit("Esc", cyan_bold, ":skip commit", dim));
                }
                GitPaneState::Ready => {
                    units.extend(git_ready_hints(cyan_bold, dim));
                }
            },
            AppMode::Help => {
                units.extend(help_hints(cyan_bold, dim));
            }
            AppMode::ConfirmSave => {
                // The editor is still open while this prompt shows, so its
                // is_new flag distinguishes creating an entry from editing
                // an existing one; each gets wording that matches the act.
                let is_new = app.editor.as_ref().map(|e| e.is_new).unwrap_or(false);
                if is_new {
                    units.push(vec![Span::styled(
                        "Save new password? - ".to_string(),
                        Style::default().fg(text),
                    )]);
                    units.push(key_unit("y", cyan_bold, ":yes ", dim));
                } else {
                    units.push(vec![Span::styled(
                        "Entry modified - ".to_string(),
                        Style::default().fg(text),
                    )]);
                    units.push(key_unit("y", cyan_bold, ":save ", dim));
                }
                units.push(key_unit("n", cyan_bold, ":cancel", dim));
            }
            AppMode::ConfirmDiscard => {
                units.push(vec![Span::styled(
                    "Unsaved changes — ".to_string(),
                    Style::default().fg(text),
                )]);
                units.push(key_unit("y", cyan_bold, ":save ", dim));
                units.push(key_unit("n", cyan_bold, ":discard ", dim));
                units.push(key_unit("Esc", cyan_bold, ":keep editing", dim));
            }
            AppMode::ConfirmMove => {
                units.extend(confirm_move_units(app, text, cyan_bold, dim));
            }
            AppMode::AddFolder | AppMode::Move => unreachable!(),
        }
    }

    // A refused input (or the prompt appearing) highlights the prompt for a
    // moment, so a user who is clicking and pressing keys that do nothing
    // sees that the bar is waiting for an answer.
    //
    // The highlight REPLACES the spans' colours rather than inverting them.
    // The prompt is built from three colours by design - the sentence in the
    // foreground, the keys in the accent, the actions in the secondary - and
    // inverting each independently inverts three different pairs, which
    // reads as noise rather than as a highlight. One uniform style across
    // the whole prompt is what makes the pulse legible.
    //
    // No bold: the colour change alone is a strong enough signal, and bold
    // reads as too heavy in a two-row status bar.
    //
    // Reversal is the mechanism for the unset-background case because it
    // needs no terminal support to speak of: it is a core SGR attribute, so
    // it renders identically in every terminal, under tmux, and over SSH -
    // unlike a bell or a blink, which are per-terminal settings. Because the
    // style is uniform, there is only one colour pair to get right.
    if app.attention_active() {
        let highlight = attention_style(primary, bg);
        for unit in &mut units {
            for span in unit.iter_mut() {
                span.style = highlight;
            }
        }
    }

    let packed = pack_units(units, width, first_capacity);

    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut line1 = prefix;
    if let Some(first_units) = packed.first() {
        line1.extend(first_units.iter().cloned());
    }
    lines.push(Line::from(line1));
    for line in packed
        .iter()
        .skip(1)
        .take(area.height.saturating_sub(1) as usize)
    {
        lines.push(Line::from(line.clone()));
    }

    let text = Text::from(lines);

    let paragraph = Paragraph::new(text);

    f.render_widget(paragraph, area);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_menu_fits_normally() {
        let frame = Rect::new(0, 0, 80, 24);
        let rect = clamp_menu_rect(10, 5, 20, 10, frame);
        assert_eq!(rect.x, 10);
        assert_eq!(rect.y, 5);
        assert_eq!(rect.width, 20);
        assert_eq!(rect.height, 10);
    }

    #[test]
    fn test_menu_clamped_bottom_right() {
        let frame = Rect::new(0, 0, 80, 24);
        let rect = clamp_menu_rect(79, 23, 20, 10, frame);
        assert!(rect.x + rect.width <= 80);
        assert!(rect.y + rect.height <= 24);
        assert_eq!(rect.x, 60);
        assert_eq!(rect.y, 14);
    }

    #[test]
    fn test_menu_clamped_top_left() {
        let frame = Rect::new(0, 0, 80, 24);
        let rect = clamp_menu_rect(0, 0, 20, 10, frame);
        assert_eq!(rect.x, 0);
        assert_eq!(rect.y, 0);
        assert!(rect.x + rect.width <= 80);
        assert!(rect.y + rect.height <= 24);
    }

    /// Render the status bar and return the buffer, so the attention pulse
    /// can be asserted on what the user actually sees.
    fn render_bar(app: &App) -> ratatui::buffer::Buffer {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;
        let backend = TestBackend::new(100, 4);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|f| draw_status_bar(f, app, f.size()))
            .unwrap();
        terminal.backend().buffer().clone()
    }

    /// True when any cell on the row containing `needle` carries the
    /// attention highlight (the accent as a background, or REVERSED when
    /// the theme leaves the background unset).
    /// True when the text of `needle` renders in `accent`, which is what the
    /// attention highlight does: it turns the prompt's foreground to the
    /// accent and leaves the background alone.
    ///
    /// Checking every cell of the matched word, not just any cell on the
    /// row, matters: the mode pill paints its own background on the same
    /// line, so a row-wide check would pass even with no pulse.
    fn row_text_is_accent(buf: &ratatui::buffer::Buffer, needle: &str, accent: Color) -> bool {
        let width = buf.area().width as usize;
        let flat: String = buf
            .content()
            .iter()
            .map(|c| c.symbol.chars().next().unwrap_or(' '))
            .collect();
        for start in (0..flat.chars().count()).step_by(width) {
            let row: String = flat.chars().skip(start).take(width).collect();
            // Offset in CHARACTERS, not bytes: the row contains multi-byte
            // glyphs, so a byte offset from find() would index the wrong
            // cell.
            if let Some(byte_off) = row.find(needle) {
                let char_off = row[..byte_off].chars().count();
                return buf
                    .content()
                    .iter()
                    .skip(start + char_off)
                    .take(needle.chars().count())
                    .all(|c| c.fg == accent);
            }
        }
        false
    }

    /// True when the row containing `needle` differs in style from the same
    /// row rendered without the pulse. Comparing two renders is what makes
    /// this robust: the bar legitimately paints backgrounds for the mode
    /// pill and sub-pills, so "has a background" alone would always be true.
    fn row_style_changed(
        plain: &ratatui::buffer::Buffer,
        pulsed: &ratatui::buffer::Buffer,
        needle: &str,
    ) -> bool {
        let width = plain.area().width as usize;
        let flat: String = plain
            .content()
            .iter()
            .map(|c| c.symbol.chars().next().unwrap_or(' '))
            .collect();
        for start in (0..flat.chars().count()).step_by(width) {
            let row: String = flat.chars().skip(start).take(width).collect();
            if row.contains(needle) {
                return plain
                    .content()
                    .iter()
                    .skip(start)
                    .take(width)
                    .zip(pulsed.content().iter().skip(start).take(width))
                    .any(|(a, b)| a.style() != b.style());
            }
        }
        false
    }

    #[test]
    fn confirm_prompt_highlights_while_attention_is_live() {
        use crate::models::AppMode;
        let mut app = crate::handlers::app_with_entries(&["one", "two"]);
        app.mode = AppMode::ConfirmDelete;
        app.entry_to_delete = Some(0);

        let plain = render_bar(&app);
        app.pulse_prompt();
        let pulsed = render_bar(&app);

        assert!(
            row_style_changed(&plain, &pulsed, "Delete"),
            "a refused input must highlight the prompt so the user sees why nothing happened"
        );
        // The highlight must be uniform across the sentence, the keys and
        // the actions: three independently-styled spans would each invert
        // their own colours and read as noise rather than as one highlight.
        let accent = crate::ui::glyphs::downgrade(
            crate::config::Config::default()
                .parse_color(&crate::config::Config::default().effective_theme().accent),
        );
        assert!(
            row_text_is_accent(&pulsed, "Delete", accent),
            "the sentence must turn accent-coloured"
        );
        assert!(
            row_text_is_accent(&pulsed, "confirm", accent),
            "the key hint must share the same style, not keep its own colour"
        );
    }

    #[test]
    fn attention_pulse_expires() {
        // The reversal is transient: after the TTL it must clear, or the
        // prompt would look stuck in a state the user cannot dismiss.
        use crate::models::AppMode;
        let mut app = crate::handlers::app_with_entries(&["one", "two"]);
        app.mode = AppMode::ConfirmDelete;
        app.entry_to_delete = Some(0);
        app.pulse_prompt();
        assert!(app.attention_active());

        // Backdate the pulse past its TTL and run the tick that clears it.
        app.attention = Some(
            std::time::Instant::now()
                - crate::app::ATTENTION_TTL
                - std::time::Duration::from_millis(1),
        );
        app.update();

        assert!(!app.attention_active(), "the pulse must expire");
        // After expiry the row renders exactly as it does with no pulse at
        // all, so the highlight is gone rather than stuck on.
        let plain = render_bar(&app);
        app.pulse_prompt();
        let armed = render_bar(&app);
        assert!(
            row_style_changed(&plain, &armed, "Delete"),
            "sanity: the highlight does change this row when armed"
        );

        app.attention = Some(
            std::time::Instant::now()
                - crate::app::ATTENTION_TTL
                - std::time::Duration::from_millis(1),
        );
        app.update();
        assert!(!app.attention_active());
        let expired = render_bar(&app);
        assert!(
            !row_style_changed(&plain, &expired, "Delete"),
            "an expired pulse must leave the row styled as if never armed"
        );
    }

    #[test]
    fn attention_does_not_highlight_non_prompt_modes() {
        // Only the confirm prompts pulse: a click refused in, say, the
        // help view is not a y/n question and must not flash as one.
        use crate::models::AppMode;
        let mut app = crate::handlers::app_with_entries(&["one", "two"]);
        app.mode = AppMode::Help;

        app.pulse_prompt();

        assert!(
            !app.attention_active(),
            "pulse_prompt must be a no-op outside the confirm prompts"
        );
        // The help row renders identically before and after the no-op call,
        // so nothing was armed.
        let before = render_bar(&app);
        app.pulse_prompt();
        let after = render_bar(&app);
        assert!(
            !row_style_changed(&before, &after, "Help"),
            "a refused click in a non-prompt mode must not style anything"
        );
    }

    #[test]
    fn typed_prompt_bars_pulse_too() {
        // AddFolder and Move draw their bar from Lines via an early return,
        // bypassing the units path. Their pulse must still reach the screen,
        // or the extension would look like it worked in only half the modes.
        use crate::models::AppMode;
        let accent = crate::ui::glyphs::downgrade(
            crate::config::Config::default()
                .parse_color(&crate::config::Config::default().effective_theme().accent),
        );

        for mode in [AppMode::AddFolder, AppMode::Move] {
            let mut app = crate::handlers::app_with_entries(&["one", "two"]);
            app.mode = mode;
            app.move_source = Some("one".to_string());
            app.command_buffer = "typed".to_string();

            let plain = render_bar(&app);
            app.pulse_prompt();
            let pulsed = render_bar(&app);

            assert!(
                row_style_changed(&plain, &pulsed, "typed"),
                "{mode:?} must visibly pulse on a refused input"
            );
            assert!(
                row_text_is_accent(&pulsed, "typed", accent),
                "{mode:?} must take the accent style like the confirm prompts"
            );
        }
    }

    #[test]
    fn typed_prompt_second_line_aligns_with_the_message() {
        // The key hints on line 2 must start where the message on line 1
        // starts, not tucked under the pill. Measured from the rendered
        // buffer so the real glyph widths are used.
        use crate::models::AppMode;
        for mode in [AppMode::AddFolder, AppMode::Move] {
            let mut app = crate::handlers::app_with_entries(&["one", "two"]);
            app.mode = mode;
            app.move_source = Some("one".to_string());
            app.command_buffer = "typed".to_string();

            let buf = render_bar(&app);
            let width = buf.area().width as usize;
            let rows: Vec<String> = {
                let flat: String = buf
                    .content()
                    .iter()
                    .map(|c| c.symbol.chars().next().unwrap_or(' '))
                    .collect();
                (0..flat.chars().count())
                    .step_by(width)
                    .map(|start| flat.chars().skip(start).take(width).collect())
                    .collect()
            };

            // Line 1 carries the message, line 2 the key hints.
            let msg_row = rows
                .iter()
                .find(|r| r.contains("to:") || r.contains("Type folder name"))
                .unwrap_or_else(|| panic!("{mode:?}: message row not found in {rows:?}"));
            let key_row = rows
                .iter()
                .find(|r| r.contains("Enter"))
                .unwrap_or_else(|| panic!("{mode:?}: key row not found in {rows:?}"));

            // Character offsets, not byte offsets: the caps are multi-byte.
            let char_col = |row: &str, needle: &str| -> usize {
                let byte = row.find(needle).expect("needle");
                row[..byte].chars().count()
            };
            let msg_col = if mode == AppMode::Move {
                char_col(msg_row, "Move '")
            } else {
                char_col(msg_row, "Type folder name")
            };
            let key_col = char_col(key_row, "Enter");
            assert_eq!(
                msg_col, key_col,
                "{mode:?}: key hints must align with the message (message at {msg_col}, keys at {key_col})\nmsg: {msg_row:?}\nkey: {key_row:?}"
            );
        }
    }

    #[test]
    fn typed_prompt_pulse_leaves_the_pills_alone() {
        // The mode pill and the sub-pill are defined by their backgrounds.
        // The pulse must not repaint them: it covers the prompt text and key
        // hints only, matching the shared-units path where the pill is not
        // part of the pulsed list at all.
        use crate::models::AppMode;
        let mut app = crate::handlers::app_with_entries(&["one", "two"]);
        app.mode = AppMode::AddFolder;
        app.command_buffer = "typed".to_string();

        let plain = render_bar(&app);
        app.pulse_prompt();
        let pulsed = render_bar(&app);

        let width = plain.area().width as usize;
        let flat: String = plain
            .content()
            .iter()
            .map(|c| c.symbol.chars().next().unwrap_or(' '))
            .collect();
        let mut checked_pill = false;
        let mut checked_prompt = false;
        for start in (0..flat.chars().count()).step_by(width) {
            let row: String = flat.chars().skip(start).take(width).collect();
            // The mode pill reads " Add " and the sub-pill " Folder ".
            for (needle, is_pill) in [("Add", true), ("Folder", true), ("typed", false)] {
                if let Some(byte_off) = row.find(needle) {
                    let char_off = row[..byte_off].chars().count();
                    let len = needle.chars().count();
                    let same = plain
                        .content()
                        .iter()
                        .skip(start + char_off)
                        .take(len)
                        .zip(pulsed.content().iter().skip(start + char_off).take(len))
                        .all(|(a, b)| a.style() == b.style());
                    if is_pill {
                        assert!(
                            same,
                            "the {needle:?} pill must not be repainted by the pulse"
                        );
                        checked_pill = true;
                    } else {
                        assert!(!same, "the typed text must be repainted by the pulse");
                        checked_prompt = true;
                    }
                }
            }
        }
        assert!(
            checked_pill && checked_prompt,
            "both must have been checked"
        );
    }

    #[test]
    fn attention_highlight_is_not_bold() {
        // Bold reads as too heavy in a two-row bar; the colour block alone
        // carries the signal. Pin it so a later tweak cannot quietly add it
        // back.
        use crate::models::AppMode;
        let mut app = crate::handlers::app_with_entries(&["one", "two"]);
        app.mode = AppMode::ConfirmDelete;
        app.entry_to_delete = Some(0);
        app.pulse_prompt();

        let buf = render_bar(&app);
        let width = buf.area().width as usize;
        let flat: String = buf
            .content()
            .iter()
            .map(|c| c.symbol.chars().next().unwrap_or(' '))
            .collect();
        let mut checked = false;
        for start in (0..flat.chars().count()).step_by(width) {
            let row: String = flat.chars().skip(start).take(width).collect();
            // Start at the sentence, not the row: the "[Confirm]" mode pill
            // shares this line and is legitimately bold.
            if let Some(offset) = row.find("Delete") {
                for cell in buf
                    .content()
                    .iter()
                    .skip(start + offset)
                    .take(width - offset)
                {
                    assert!(
                        !cell.modifier.contains(ratatui::style::Modifier::BOLD),
                        "the attention highlight must not be bold: cell {:?} is",
                        cell.symbol
                    );
                }
                checked = true;
            }
        }
        assert!(checked, "the prompt row must have been found to check");
    }

    #[test]
    fn confirm_move_prompt_names_both_halves() {
        // End-to-end through the real renderer: the sentence the user sees
        // must contain the staged source and destination, so what they read
        // is what y commits.
        use crate::models::AppMode;
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let mut app = crate::handlers::app_with_entries(&["one", "two"]);
        app.mode = AppMode::ConfirmMove;
        app.move_source = Some("work/github".to_string());
        app.move_dest = Some("work/gitlab".to_string());

        let backend = TestBackend::new(100, 4);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|f| draw_status_bar(f, &app, f.size()))
            .unwrap();

        let rendered: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol.chars().next().unwrap_or(' '))
            .collect();
        assert!(
            rendered.contains("work/github") && rendered.contains("work/gitlab"),
            "the prompt must name source and destination: {rendered}"
        );
        assert!(
            rendered.contains("y") && rendered.contains("cancel"),
            "the prompt must offer the y/n answers: {rendered}"
        );
    }

    #[test]
    fn messages_surface_in_ready_git_pane_but_not_setup_prompts() {
        assert!(message_slot_available(&AppMode::Git, &GitPaneState::Ready));
        assert!(!message_slot_available(
            &AppMode::Git,
            &GitPaneState::AskRemote
        ));
        assert!(!message_slot_available(
            &AppMode::Git,
            &GitPaneState::AskIdentityName
        ));
        assert!(!message_slot_available(
            &AppMode::Git,
            &GitPaneState::Uninitialized
        ));
        assert!(message_slot_available(
            &AppMode::Normal,
            &GitPaneState::Ready
        ));
    }

    #[test]
    fn test_menu_larger_than_frame() {
        let frame = Rect::new(0, 0, 80, 24);
        let rect = clamp_menu_rect(40, 12, 100, 30, frame);
        assert!(rect.width <= 80);
        assert!(rect.height <= 24);
        assert_eq!(rect.width, 80);
        assert_eq!(rect.height, 24);
    }
}
