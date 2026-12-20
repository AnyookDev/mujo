use crate::app::App;
use crate::keys::{accepts, Action};
use crate::models::AppMode;
use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent, MouseButton, MouseEvent, MouseEventKind};
use std::time::Instant;

/// Shown when the Additional Content box has no room to draw a line, so
/// input there is refused.
///
/// Names the remedy rather than the condition: "no room" alone tells the
/// user nothing they can act on. It does not name the Additional Content
/// box either - naming it needs "Additional Cont." to fit inside the status
/// bar's message slot (the bar CLIPS a message at the terminal width with no
/// wrapping and no ellipsis, and the key hints step aside while one is up),
/// which pushes the message from 22 characters to 43 and its fit threshold
/// from 33 columns to 55. The box is visible on screen and is the only thing
/// the editor refuses input in, so the remedy alone identifies it.
const NO_ROOM_MESSAGE: &str = "Resize terminal taller";

/// True for the keys that would modify the editor's content. Used to refuse
/// input in a box that has no room to draw what is typed, while leaving
/// navigation (Esc, Up, arrows) and the read-only chords free - the user
/// must never be trapped in a box they cannot see.
fn writes_content(key: &KeyEvent) -> bool {
    use crossterm::event::KeyModifiers;
    match key.code {
        KeyCode::Enter | KeyCode::Backspace | KeyCode::Delete | KeyCode::Tab | KeyCode::BackTab => {
            true
        }
        // Ctrl+v pastes into the content, so it writes too.
        KeyCode::Char('v') if key.modifiers.contains(KeyModifiers::CONTROL) => true,
        // Plain characters are typed text. Ctrl-modified ones are not: they
        // are chords (Ctrl+c copy, Ctrl+a/e line start/end), and the ones
        // that do write are guarded on the Password field.
        KeyCode::Char(_) => !key.modifiers.contains(KeyModifiers::CONTROL),
        _ => false,
    }
}

pub fn handle_editor_mode(app: &mut App, key: KeyEvent) -> Result<()> {
    use crossterm::event::KeyModifiers;

    // Ctrl+g generates a password with the editor's current Length/Charset
    // settings and replaces the Password field in place. No mode change:
    // the editor stays open and Ctrl+g can be pressed again to re-roll.
    if key.code == KeyCode::Char('g') && key.modifiers.contains(KeyModifiers::CONTROL) {
        app.generate_password_in_editor();
        return Ok(());
    }

    // The Additional Content box may have no room to draw a single line (a
    // short terminal, or a resize while the cursor was inside it). Text
    // typed there still reaches to_content() and so would be SAVED without
    // the user ever having seen it, so it is refused outright and said so.
    // Only content-writing keys are turned away: Esc, Up and the copy
    // chords keep working, so a cursor that is already inside the box can
    // always be brought back out.
    if app.editor_content_rows == Some(0) {
        let in_content = app
            .editor
            .as_ref()
            .map(|e| e.cursor_line >= 2)
            .unwrap_or(false);
        if in_content && writes_content(&key) {
            app.message = Some((NO_ROOM_MESSAGE.to_string(), Instant::now()));
            return Ok(());
        }
    }

    let mut text_to_copy: Option<String> = None;
    // Set when the key was refused because the content box has no room.
    // Applied after the editor borrow ends, like text_to_copy.
    let mut refused_no_room = false;

    if let Some(ref mut editor) = app.editor {
        match key.code {
            KeyCode::Esc => {
                if app.has_unsaved_changes() {
                    // Unsaved work must not be silently discarded: ask
                    // whether to save, discard, or keep editing.
                    app.mode = AppMode::ConfirmDiscard;
                } else {
                    app.editor = None;
                    app.mode = AppMode::Normal;
                }
            }
            KeyCode::Enter => {
                editor.insert_char('\n');
            }
            KeyCode::Backspace => {
                editor.backspace();
            }
            KeyCode::Delete => {
                editor.delete();
            }
            KeyCode::Left if key.modifiers.contains(KeyModifiers::SHIFT) => {
                if !editor.has_selection {
                    editor.start_selection();
                }
                editor.move_cursor_left();
                editor.update_selection();
            }
            KeyCode::Left => {
                editor.clear_selection();
                editor.move_cursor_left();
            }
            KeyCode::Right if key.modifiers.contains(KeyModifiers::SHIFT) => {
                if !editor.has_selection {
                    editor.start_selection();
                }
                editor.move_cursor_right();
                editor.update_selection();
            }
            KeyCode::Right => {
                editor.clear_selection();
                editor.move_cursor_right();
            }
            // Password generation controls, active only while the Password
            // field is focused (cursor_line == 1) so plain arrows keep
            // working as field navigation in the path and content fields.
            // Ctrl+Up increases and Ctrl+Down decreases the generated
            // password length; these arms must come before the plain
            // Up/Down arms, which carry no modifier guard.
            // Generated password length: Ctrl+Up/Down everywhere, plus
            // Ctrl+u/d (advertised on Mac). Same action enum as the tree
            // jump, different effect per pane. Active only while the
            // Password field is focused, like before.
            KeyCode::Up | KeyCode::Char('u')
                if editor.cursor_line == 1 && accepts(Action::JumpUp, key.code, key.modifiers) =>
            {
                editor.gen_length += 1;
            }
            KeyCode::Down | KeyCode::Char('d')
                if editor.cursor_line == 1
                    && accepts(Action::JumpDown, key.code, key.modifiers) =>
            {
                editor.gen_length = editor.gen_length.saturating_sub(1).max(8);
            }
            KeyCode::Up if key.modifiers.contains(KeyModifiers::SHIFT) => {
                if !editor.has_selection {
                    editor.start_selection();
                }
                editor.move_cursor_up();
                editor.update_selection();
            }
            // Explicit field navigation (Path -> Password -> Additional
            // Content). Backspace never changes fields; only Up/Down do.
            KeyCode::Up => {
                editor.clear_selection();
                match editor.cursor_line {
                    // Path is the topmost field: stay.
                    0 => {}
                    // Password -> Path, but only for new entries: for an
                    // existing entry the Path field is locked (read-only),
                    // so it cannot be focused and Up stays on Password.
                    1 if editor.is_new => {
                        editor.cursor_line = 0;
                        editor.cursor_col = editor.path.len();
                    }
                    // Password of an existing entry: Path is locked, stay.
                    1 => {}
                    // Top line of Additional Content -> Password.
                    2 => {
                        editor.cursor_line = 1;
                        let pw_len = editor.content.lines().next().map(|l| l.len()).unwrap_or(0);
                        editor.cursor_col = editor.cursor_col.min(pw_len);
                    }
                    // Within Additional Content: previous line, column clamped.
                    _ => {
                        editor.cursor_line -= 1;
                        let line_len = editor
                            .content
                            .lines()
                            .nth(editor.cursor_line - 1)
                            .map(|l| l.len())
                            .unwrap_or(0);
                        editor.cursor_col = editor.cursor_col.min(line_len);
                    }
                }
            }
            KeyCode::Down if key.modifiers.contains(KeyModifiers::SHIFT) => {
                if !editor.has_selection {
                    editor.start_selection();
                }
                editor.move_cursor_down();
                editor.update_selection();
            }
            KeyCode::Down => {
                editor.clear_selection();
                if editor.cursor_line == 0 {
                    // Path -> Password.
                    editor.cursor_line = 1;
                    let pw_len = editor.content.lines().next().map(|l| l.len()).unwrap_or(0);
                    editor.cursor_col = editor.cursor_col.min(pw_len);
                } else if editor.cursor_line == 1 {
                    // Password -> first line of Additional Content. This
                    // must be unconditional: a new entry's content is
                    // "\n", whose lines().count() is 1, so a generic
                    // `cursor_line < total` check would wrongly make Down
                    // a no-op here. The box always has a first line, and
                    // insert_char pads content lines as needed.
                    //
                    // Except when the box has no room to draw a line: the
                    // cursor would land somewhere invisible and accept
                    // typing there, so Down stays on the Password field and
                    // says why instead.
                    if app.editor_content_rows == Some(0) {
                        refused_no_room = true;
                    } else {
                        editor.cursor_line = 2;
                        let first_len = editor.content.lines().nth(1).map(|l| l.len()).unwrap_or(0);
                        editor.cursor_col = editor.cursor_col.min(first_len);
                    }
                } else {
                    // Within Additional Content: the bottom line is
                    // `total`. Down from the bottom line is a no-op since
                    // nothing is below Additional Content.
                    let total = editor.content.lines().count();
                    if editor.cursor_line < total {
                        editor.cursor_line += 1;
                        let line_len = editor
                            .content
                            .lines()
                            .nth(editor.cursor_line - 1)
                            .map(|l| l.len())
                            .unwrap_or(0);
                        editor.cursor_col = editor.cursor_col.min(line_len);
                    }
                }
            }
            // Line start/end: Home/End everywhere, plus Ctrl+a/e (advertised
            // on Mac). Works on every field line, like Home/End before it.
            KeyCode::Home | KeyCode::Char('a')
                if accepts(Action::LineStart, key.code, key.modifiers) =>
            {
                editor.cursor_col = 0;
            }
            KeyCode::End | KeyCode::Char('e')
                if accepts(Action::LineEnd, key.code, key.modifiers) =>
            {
                let line_len = editor.current_line_len();
                editor.cursor_col = line_len;
            }
            // Charset cycling is active only while the Password field is
            // focused (cursor_line == 1). In Additional Content (lines 2+)
            // Tab inserts 4 spaces of indentation and Shift+Tab dedents
            // back to the previous tab stop; in the Path field Tab inserts
            // a literal tab (unchanged). Ctrl+g generates with these
            // settings from anywhere in the editor.
            KeyCode::Tab if editor.cursor_line == 1 => {
                editor.gen_charset = match editor.gen_charset.as_str() {
                    "all" => "alphanumeric",
                    "alphanumeric" => "letters",
                    "letters" => "custom",
                    // "custom" (and anything unknown) rejoins the cycle
                    // at "all".
                    _ => "all",
                }
                .to_string();
            }
            KeyCode::Tab if editor.cursor_line >= 2 => {
                editor.insert_indent();
            }
            // Some terminals report Shift+Tab as BackTab; dedent only in
            // Additional Content, matching the Tab indent arm above.
            KeyCode::BackTab if editor.cursor_line >= 2 => {
                editor.clear_selection();
                editor.dedent();
            }
            KeyCode::Tab => {
                editor.insert_char('\t');
            }
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                if editor.has_selection {
                    text_to_copy = editor.get_selected_text();
                    editor.clear_selection();
                }
            }
            KeyCode::Char('v') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                editor.clear_selection();
                if let Some(text) = App::paste_from_clipboard() {
                    for c in text.chars() {
                        if c == '\n' {
                            editor.insert_char('\n');
                        } else {
                            editor.insert_char(c);
                        }
                    }
                    app.message = Some(("Pasted from clipboard".to_string(), Instant::now()));
                } else {
                    app.message =
                        Some(("Clipboard empty or unavailable".to_string(), Instant::now()));
                }
            }
            // The Ctrl+u/d chords are matched by the guarded length arms
            // above only inside the Password field; swallow them elsewhere
            // so the text catch-all below never inserts their letter.
            KeyCode::Char('u') | KeyCode::Char('d')
                if key.modifiers.contains(KeyModifiers::CONTROL) => {}
            KeyCode::Char(c) => {
                editor.clear_selection();
                editor.insert_char(c);
            }
            _ => {}
        }
    }

    if let Some(text) = text_to_copy {
        if app.copy_to_clipboard(&text) {
            app.message = Some((app.copy_success_message("Selection"), Instant::now()));
        }
    }

    // Down was pressed on the Password field with no box to move into.
    // Refused, so the cursor did not land somewhere invisible where typing
    // would be accepted and saved unseen. Said so, because a Down that
    // silently does nothing reads as a broken key.
    if refused_no_room {
        app.message = Some((NO_ROOM_MESSAGE.to_string(), Instant::now()));
    }

    Ok(())
}

fn rect_contains(rect: ratatui::layout::Rect, x: u16, y: u16) -> bool {
    x >= rect.x && x < rect.x + rect.width && y >= rect.y && y < rect.y + rect.height
}

pub fn handle_editor_double_click(
    app: &mut App,
    x: u16,
    y: u16,
    size: ratatui::layout::Rect,
) -> anyhow::Result<()> {
    let editor_area = crate::ui::editor::editor_pane_rect(size);

    if let Some(ref mut editor) = app.editor {
        let chunks = crate::ui::editor::editor_chunks(editor, editor_area);

        let content_idx = crate::ui::editor::content_chunk_idx(editor);

        // Same refusal as the single click and the keyboard: a double click
        // into a box with no room must not move the cursor in, and must say
        // why rather than doing nothing.
        if rect_contains(chunks[content_idx], x, y) && app.editor_content_rows == Some(0) {
            app.message = Some((NO_ROOM_MESSAGE.to_string(), Instant::now()));
        } else if rect_contains(chunks[content_idx], x, y) {
            let line_in_content = (y.saturating_sub(chunks[content_idx].y + 2)) as usize
                + editor.content_scroll_offset;
            let lines: Vec<&str> = editor.content.lines().skip(1).collect();

            if let Some(line) = lines.get(line_in_content) {
                let click_col =
                    x.saturating_sub(chunks[content_idx].x + 1) as usize + editor.content_h_scroll;
                let click_col = click_col.min(line.len());

                let word_separators: &[char] = &[' ', '\t'];
                let start = line[..click_col]
                    .rfind(word_separators)
                    .map(|i| i + 1)
                    .unwrap_or(0);

                let end = if click_col < line.len() {
                    line[click_col..]
                        .find(word_separators)
                        .map(|i| click_col + i)
                        .unwrap_or(line.len())
                } else {
                    line.len()
                };

                if start < end {
                    editor.cursor_line = 2 + line_in_content;
                    editor.cursor_col = start;
                    editor.sel_start_line = editor.cursor_line;
                    editor.sel_start_col = start;
                    editor.sel_end_line = editor.cursor_line;
                    editor.sel_end_col = end;
                    editor.has_selection = true;
                    editor.selecting = false;
                }
            }
        }
    }

    Ok(())
}

pub fn handle_editor_triple_click(
    app: &mut App,
    x: u16,
    y: u16,
    size: ratatui::layout::Rect,
) -> anyhow::Result<()> {
    let editor_area = crate::ui::editor::editor_pane_rect(size);

    if let Some(ref mut editor) = app.editor {
        let chunks = crate::ui::editor::editor_chunks(editor, editor_area);

        let content_idx = crate::ui::editor::content_chunk_idx(editor);

        if rect_contains(chunks[content_idx], x, y) && app.editor_content_rows == Some(0) {
            app.message = Some((NO_ROOM_MESSAGE.to_string(), Instant::now()));
        } else if rect_contains(chunks[content_idx], x, y) {
            let line_in_content = (y.saturating_sub(chunks[content_idx].y + 2)) as usize
                + editor.content_scroll_offset;
            let lines: Vec<&str> = editor.content.lines().skip(1).collect();

            if let Some(line) = lines.get(line_in_content) {
                editor.cursor_line = 2 + line_in_content;
                editor.cursor_col = 0;
                editor.sel_start_line = editor.cursor_line;
                editor.sel_start_col = 0;
                editor.sel_end_line = editor.cursor_line;
                editor.sel_end_col = line.len();
                editor.has_selection = true;
                editor.selecting = false;
            }
        }
    }

    Ok(())
}

pub fn handle_editor_mouse(
    app: &mut App,
    mouse: MouseEvent,
    size: ratatui::layout::Rect,
) -> anyhow::Result<()> {
    let (x, y) = (mouse.column, mouse.row);

    let editor_area = crate::ui::editor::editor_pane_rect(size);

    if let Some(editor) = &mut app.editor {
        let chunks = crate::ui::editor::editor_chunks(editor, editor_area);

        let path_idx = 1;
        let password_idx = if editor.is_new { 2 } else { 3 };
        let content_idx = crate::ui::editor::content_chunk_idx(editor);

        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                // A click in a box with no room to draw would put the cursor
                // where it cannot be seen, and typing there would be accepted
                // and saved. Refused, and said so with the same message the
                // keyboard's refusal uses - a click that silently does
                // nothing reads as a broken app, not as a refused one.
                // None means no frame has been drawn yet, so the box's
                // height is unknown: allow the click rather than guess.
                let content_clickable = app.editor_content_rows != Some(0);
                let in_content = rect_contains(chunks[content_idx], x, y);
                if in_content && !content_clickable {
                    app.message = Some((NO_ROOM_MESSAGE.to_string(), Instant::now()));
                } else if in_content {
                    let line_in_content = (y.saturating_sub(chunks[content_idx].y + 2)) as usize
                        + editor.content_scroll_offset;
                    let lines: Vec<&str> = editor.content.lines().skip(1).collect();

                    editor.cursor_line = 2 + line_in_content;
                    if let Some(line) = lines.get(line_in_content) {
                        let click_col = x.saturating_sub(chunks[content_idx].x + 1) as usize
                            + editor.content_h_scroll;
                        editor.cursor_col = click_col.min(line.len());
                    } else {
                        editor.cursor_col = 0;
                    }

                    editor.clear_selection();
                    editor.start_selection();
                } else if rect_contains(chunks[path_idx], x, y) && editor.is_new {
                    editor.clear_selection();
                    editor.cursor_line = 0;
                    let click_col =
                        x.saturating_sub(chunks[path_idx].x + 1) as usize + editor.path_h_scroll;
                    editor.cursor_col = click_col.min(editor.path.len());
                } else if rect_contains(chunks[password_idx], x, y) {
                    editor.clear_selection();
                    editor.cursor_line = 1;
                    let password_len = editor.get_password().unwrap_or("").len();
                    let click_col = x.saturating_sub(chunks[password_idx].x + 1) as usize
                        + editor.password_h_scroll;
                    editor.cursor_col = click_col.min(password_len);
                } else {
                    editor.clear_selection();
                }
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                if rect_contains(chunks[content_idx], x, y) && editor.selecting {
                    let line_in_content = (y.saturating_sub(chunks[content_idx].y + 2)) as usize
                        + editor.content_scroll_offset;
                    let lines: Vec<&str> = editor.content.lines().skip(1).collect();

                    editor.cursor_line = 2 + line_in_content;
                    if let Some(line) = lines.get(line_in_content) {
                        let click_col = x.saturating_sub(chunks[content_idx].x + 1) as usize
                            + editor.content_h_scroll;
                        editor.cursor_col = click_col.min(line.len());
                    } else {
                        editor.cursor_col = 0;
                    }
                    editor.update_selection();
                }
            }
            MouseEventKind::Up(MouseButton::Left) => {
                editor.selecting = false;
            }
            _ => {}
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::EntryEditor;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    /// Drive the real draw loop at a chosen size, so editor_content_rows
    /// holds a real measurement - the handlers depend on it, and a test that
    /// set it by hand would not exercise the measurement.
    fn draw_at(app: &mut App, height: u16) -> ratatui::buffer::Buffer {
        let mut terminal = Terminal::new(TestBackend::new(100, height)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, app)).unwrap();
        terminal.backend().buffer().clone()
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, crossterm::event::KeyModifiers::NONE)
    }

    fn edit_app(content: &str) -> App {
        let mut app = crate::handlers::app_with_entries(&[]);
        app.editor = Some(EntryEditor::from_decrypted("work/github", content));
        app.mode = AppMode::Editor;
        app
    }

    /// A terminal height at which the Additional Content box cannot draw a
    /// single line, for the Editor:Edit layout.
    const NO_ROOM_EDIT: u16 = 20;
    /// A height at which it can.
    const ROOMY_EDIT: u16 = 30;

    #[test]
    fn typing_into_a_box_with_no_room_is_refused() {
        // The bug this guards: text typed into a box that cannot draw it
        // still reaches to_content(), so it would be SAVED without the user
        // ever having seen it.
        let mut app = edit_app("hunter2\nL00");
        draw_at(&mut app, NO_ROOM_EDIT);
        assert_eq!(
            app.editor_content_rows,
            Some(0),
            "this height must leave the box with no content row"
        );

        // Walk down to the box, then type. Down must be refused too, so the
        // cursor stays on the Password field rather than landing somewhere
        // invisible.
        for _ in 0..4 {
            handle_editor_mode(&mut app, key(KeyCode::Down)).unwrap();
        }
        let cursor_line = app.editor.as_ref().unwrap().cursor_line;
        assert!(
            cursor_line < 2,
            "the cursor must not enter a box that cannot draw it (cursor_line {cursor_line})"
        );

        for c in "ZZZ".chars() {
            handle_editor_mode(&mut app, key(KeyCode::Char(c))).unwrap();
        }
        // The text lands in the Password field, where the cursor visibly
        // sits - that is fine and expected. What must never happen is text
        // reaching Additional Content (everything past the password line),
        // because the box cannot draw it there.
        let into_content = app
            .editor
            .as_ref()
            .unwrap()
            .content
            .lines()
            .skip(1)
            .any(|l| l.contains("ZZZ"));
        assert!(
            !into_content,
            "nothing may reach Additional Content while the box cannot show it"
        );
        assert_eq!(
            app.message.as_ref().map(|(m, _)| m.as_str()),
            Some(NO_ROOM_MESSAGE),
            "the refusal must say why, or the dead key reads as broken"
        );
    }

    #[test]
    fn typing_is_accepted_once_the_box_has_room() {
        // The guard must not overreach: when the box can draw, the ordinary
        // path is untouched.
        let mut app = edit_app("hunter2\nL00");
        draw_at(&mut app, ROOMY_EDIT);
        assert!(
            app.editor_content_rows.unwrap_or(0) > 0,
            "this height must leave the box room"
        );

        for _ in 0..4 {
            handle_editor_mode(&mut app, key(KeyCode::Down)).unwrap();
        }
        // The cursor must actually have entered the box, and the text must
        // land in Additional Content - not in the password line, which
        // would satisfy a looser "content contains ZZZ" check while the box
        // was in fact still refusing entry.
        assert!(
            app.editor.as_ref().unwrap().cursor_line >= 2,
            "Down must enter the box when it has room"
        );
        for c in "ZZZ".chars() {
            handle_editor_mode(&mut app, key(KeyCode::Char(c))).unwrap();
        }
        assert!(
            app.editor
                .as_ref()
                .unwrap()
                .content
                .lines()
                .skip(1)
                .any(|l| l.contains("ZZZ")),
            "with room to draw it, typing must land in Additional Content"
        );
    }

    #[test]
    fn a_cursor_already_in_the_box_is_not_trapped_by_a_shrink() {
        // Resizing while the cursor is inside the box leaves it in content
        // that can no longer be drawn. Typing must be refused, but Esc and
        // the other navigation keys must still work - a refusal that also
        // trapped the cursor would be worse than the bug.
        let mut app = edit_app("hunter2\nL00\nL01");
        app.editor.as_mut().unwrap().cursor_line = 2;
        draw_at(&mut app, ROOMY_EDIT);
        assert!(app.editor_content_rows.unwrap_or(0) > 0);

        draw_at(&mut app, NO_ROOM_EDIT);
        assert_eq!(app.editor_content_rows, Some(0));

        let before = app.editor.as_ref().unwrap().content.clone();
        handle_editor_mode(&mut app, key(KeyCode::Char('Z'))).unwrap();
        assert_eq!(
            app.editor.as_ref().unwrap().content,
            before,
            "typing must be refused while the box has no room"
        );

        // Esc still leaves the editor, so the user is never stuck.
        handle_editor_mode(&mut app, key(KeyCode::Esc)).unwrap();
        assert_ne!(
            app.mode,
            AppMode::Editor,
            "Esc must still escape from a box with no room"
        );
    }

    #[test]
    fn unmeasured_box_height_does_not_refuse_input() {
        // editor_content_rows is None until the first draw. Treating that as
        // "no room" would refuse the first keystroke of a session on the
        // strength of a default, so an unmeasured box must accept input.
        let mut app = edit_app("hunter2\nL00");
        app.editor_content_rows = None;

        for _ in 0..4 {
            handle_editor_mode(&mut app, key(KeyCode::Down)).unwrap();
        }
        assert!(
            app.editor.as_ref().unwrap().cursor_line >= 2,
            "an unmeasured box must let Down enter it, not refuse on a default"
        );
        for c in "ZZZ".chars() {
            handle_editor_mode(&mut app, key(KeyCode::Char(c))).unwrap();
        }
        assert!(
            app.editor
                .as_ref()
                .unwrap()
                .content
                .lines()
                .skip(1)
                .any(|l| l.contains("ZZZ")),
            "an unmeasured box must not refuse input"
        );
    }

    /// Where the Additional Content box is, in frame coordinates, for a
    /// click. Derived from the same helpers the handlers use, so the test
    /// cannot drift from the layout.
    fn content_click_point(app: &App, size: ratatui::layout::Rect) -> (u16, u16) {
        let editor = app.editor.as_ref().unwrap();
        let chunks =
            crate::ui::editor::editor_chunks(editor, crate::ui::editor::editor_pane_rect(size));
        let c = chunks[crate::ui::editor::content_chunk_idx(editor)];
        // Inside the box: one row past its title, a few columns in.
        (c.x + 3, c.y + 1)
    }

    fn click(app: &mut App, size: ratatui::layout::Rect, x: u16, y: u16) {
        handle_editor_mouse(
            app,
            MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: x,
                row: y,
                modifiers: crossterm::event::KeyModifiers::NONE,
            },
            size,
        )
        .unwrap();
    }

    #[test]
    fn clicking_a_box_with_no_room_reports_like_the_keyboard() {
        // The keyboard refusal sets a message. A click that silently did
        // nothing would read as a broken app, so every click path must say
        // the same thing - in both editor flows, for single, double and
        // triple clicks alike, since each reaches the box separately.
        for is_new in [false, true] {
            for how in ["single", "double", "triple"] {
                let mut app = if is_new {
                    let mut app = crate::handlers::app_with_entries(&[]);
                    let mut editor = EntryEditor::new("");
                    editor.path = "work/new".to_string();
                    app.editor = Some(editor);
                    app.mode = AppMode::Editor;
                    app
                } else {
                    edit_app("hunter2\nL00")
                };

                // A height that leaves the box drawn but with no content row.
                let height = if is_new { 17 } else { NO_ROOM_EDIT };
                let terminal_size = *draw_at(&mut app, height).area();
                assert_eq!(
                    app.editor_content_rows,
                    Some(0),
                    "this height must leave the box with no content row"
                );

                let (x, y) = content_click_point(&app, terminal_size);
                let before = app.editor.as_ref().unwrap().cursor_line;
                match how {
                    "single" => click(&mut app, terminal_size, x, y),
                    "double" => handle_editor_double_click(&mut app, x, y, terminal_size).unwrap(),
                    _ => handle_editor_triple_click(&mut app, x, y, terminal_size).unwrap(),
                }

                assert_eq!(
                    app.message.as_ref().map(|(m, _)| m.as_str()),
                    Some(NO_ROOM_MESSAGE),
                    "a {how} click into a box with no room must say why, like the keyboard does"
                );
                assert_eq!(
                    app.editor.as_ref().unwrap().cursor_line,
                    before,
                    "and a {how} click must not move the cursor into the box"
                );
            }
        }
    }

    #[test]
    fn clicking_a_box_with_room_still_moves_the_cursor() {
        // The refusal must not overreach into the ordinary case.
        let mut app = edit_app("hunter2\nL00\nL01");
        let terminal_size = *draw_at(&mut app, ROOMY_EDIT).area();
        assert!(app.editor_content_rows.unwrap_or(0) > 0);

        let (x, y) = content_click_point(&app, terminal_size);
        click(&mut app, terminal_size, x, y);

        assert!(
            app.editor.as_ref().unwrap().cursor_line >= 2,
            "a click with room must enter the box"
        );
        assert!(
            app.message.is_none(),
            "and must not report a refusal: {:?}",
            app.message.as_ref().map(|(m, _)| m.clone())
        );
    }
}
