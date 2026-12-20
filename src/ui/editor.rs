use super::get_colors;
use super::glyphs;
use super::hints::chord_pair;
use crate::app::App;
use crate::keys::{self, Action};
use crate::models::EntryEditor;
use crate::utils::hslice;
use ratatui::{
    layout::{Alignment, Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span, Text},
    widgets::block::{Position, Title},
    widgets::{Block, Borders, Paragraph},
    Frame,
};

/// The editor pane's rect within the frame: the right column, above the
/// status bar. Shared so the draw path and the handlers that take a raw
/// mouse/key position agree on where the pane is.
pub(crate) fn editor_pane_rect(size: Rect) -> Rect {
    let main_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(5), Constraint::Max(2)])
        .split(size);
    let main_panes = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(40), Constraint::Percentage(60)])
        .split(main_chunks[0]);
    main_panes[1]
}

/// The editor's vertical chunks inside its pane. The single source of truth
/// for this layout: the draw path, the mouse handlers and the key handler's
/// content-box gate all need to agree on where the Additional Content box
/// is and how tall it is, and three hand-copied splits would drift.
///
/// Chunk indices:
///   new:      0=spacer 1=path 2=password 3=generation 4=content
///   existing: 0=spacer 1=path 2=note    3=password 4=generation 5=content
pub(crate) fn editor_chunks(editor: &EntryEditor, pane: Rect) -> Vec<Rect> {
    let inner = Block::default().borders(Borders::ALL).inner(pane);
    let constraints: Vec<Constraint> = if editor.is_new {
        vec![
            Constraint::Length(1),
            Constraint::Length(3),
            Constraint::Length(3),
            Constraint::Length(4),
            Constraint::Min(0),
        ]
    } else {
        vec![
            Constraint::Length(1),
            Constraint::Length(3),
            Constraint::Length(3),
            Constraint::Length(3),
            Constraint::Length(4),
            Constraint::Min(0),
        ]
    };
    Layout::default()
        .direction(Direction::Vertical)
        .constraints(constraints)
        .split(inner)
        .to_vec()
}

/// Index of the Additional Content chunk in editor_chunks.
pub(crate) fn content_chunk_idx(editor: &EntryEditor) -> usize {
    if editor.is_new {
        4
    } else {
        5
    }
}

/// Content rows the Additional Content box can actually draw. The box is
/// height - 3: two border rows plus the blank line the renderer always
/// emits first. Zero means the box cannot show a single line of content -
/// either squeezed to its borders on a short terminal, or gone entirely.
pub(crate) fn content_box_rows(editor: &EntryEditor, pane: Rect) -> usize {
    let chunks = editor_chunks(editor, pane);
    chunks[content_chunk_idx(editor)].height.saturating_sub(3) as usize
}

pub(crate) fn draw_editor(f: &mut Frame, app: &mut App, area: Rect) {
    let (primary, secondary, text, _) = get_colors(app);

    if let Some(editor) = &mut app.editor {
        let title = if editor.is_new {
            " New Entry "
        } else {
            " Edit Entry "
        };

        let block = Block::default()
            .title(title)
            .borders(Borders::ALL)
            .border_style(Style::default().fg(secondary));

        f.render_widget(block, area);

        // A 1-line spacer at the top matches the Preview pane's white space
        // below the pane title. The password generation controls sit between
        // the Password and Additional Content fields, with a blank line
        // above and below them. See editor_chunks for the layout, which the
        // mouse and key handlers share so all three agree on the box's
        // position and height.
        let chunks = editor_chunks(editor, area);

        let path_idx = 1;
        let password_idx = if editor.is_new { 2 } else { 3 };
        let gen_idx = if editor.is_new { 3 } else { 4 };
        let content_idx = content_chunk_idx(editor);

        let is_path_active = editor.cursor_line == 0;
        let is_path_editable = editor.is_new;

        let path_title = " Path ";

        let path_box = Block::default()
            .title(path_title)
            .borders(Borders::ALL)
            .border_style(if is_path_active && is_path_editable {
                Style::default().fg(primary)
            } else if is_path_editable {
                Style::default().fg(secondary)
            } else {
                Style::default().fg(Color::DarkGray)
            });

        let path_inner_w = chunks[path_idx].width.saturating_sub(2) as usize;
        if is_path_active && is_path_editable {
            editor.ensure_h_scroll(path_inner_w);
        }

        let path_text = if editor.path.ends_with('/') && is_path_editable && is_path_active {
            Text::from(Line::from(vec![
                Span::styled(&editor.path, Style::default().fg(text)),
                Span::styled("type a name here...", Style::default().fg(Color::DarkGray)),
            ]))
        } else {
            Text::from(hslice(&editor.path, editor.path_h_scroll))
        };

        let path_para = Paragraph::new(path_text).block(path_box);
        f.render_widget(path_para, chunks[path_idx]);

        if !editor.is_new {
            let note_text = Text::from(vec![
                Line::from(""),
                Line::from(vec![
                    Span::styled("Path locked: Use ", Style::default().fg(secondary)),
                    Span::styled("m", Style::default().fg(primary)),
                    Span::styled(
                        " in main view to move/rename",
                        Style::default().fg(secondary),
                    ),
                ]),
                Line::from(""),
            ]);
            let note_para = Paragraph::new(note_text).alignment(Alignment::Center);
            f.render_widget(note_para, chunks[2]);
        }

        let is_password_active = editor.cursor_line == 1;
        if is_password_active {
            editor.ensure_h_scroll(chunks[password_idx].width.saturating_sub(2) as usize);
        }
        let password_shown = hslice(
            editor.get_password().unwrap_or(""),
            editor.password_h_scroll,
        );

        let password_box = Block::default()
            .title(" Password ")
            .borders(Borders::ALL)
            .border_style(if is_password_active {
                Style::default().fg(primary)
            } else {
                Style::default().fg(secondary)
            });

        let password_para = Paragraph::new(password_shown).block(password_box);
        f.render_widget(password_para, chunks[password_idx]);

        // Password generation controls between the Password and Additional
        // Content fields. Not cursor-focusable: Ctrl+Up/Down adjust the
        // length and Tab cycles the charset while the Password field is
        // active, and Ctrl+g generates with these settings from anywhere in
        // the editor. Centered like the "Path locked" note, with no title
        // or bounding rules - a blank line above and below the two control
        // lines.
        //
        // Both lines are dimmed to DarkGray whenever the Password field is
        // not focused, matching how the locked Path box is greyed for an
        // existing entry: Length and Charset are only adjustable from the
        // Password field, so showing them at full strength while the cursor
        // is in Path or Additional Content implies an affordance that is
        // not there. Ctrl+g still generates from anywhere, so the values
        // stay legible rather than hidden.
        let gen_controls_active = editor.cursor_line == 1;
        let gen_value_style = if gen_controls_active {
            Style::default().fg(text).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(Color::DarkGray)
        };
        let gen_label_style = Style::default().fg(if gen_controls_active {
            primary
        } else {
            Color::DarkGray
        });
        let gen_hint_style = Style::default().fg(if gen_controls_active {
            secondary
        } else {
            Color::DarkGray
        });

        let length_label = chord_pair(
            keys::advertised(Action::JumpUp).unwrap_or("Ctrl+\u{2191}"),
            keys::advertised(Action::JumpDown).unwrap_or("Ctrl+\u{2193}"),
        );
        let charset_display = match editor.gen_charset.as_str() {
            "alphanumeric" => "alphanumeric",
            "letters" => "letters",
            "custom" => "custom",
            // "all" and anything unrecognized.
            _ => "all",
        };
        let gen_lines = vec![
            Line::from(""),
            Line::from(vec![
                Span::styled("Length: ", gen_label_style),
                Span::styled(editor.gen_length.to_string(), gen_value_style),
                Span::styled(format!("    {length_label}:+/-"), gen_hint_style),
            ]),
            Line::from(vec![
                Span::styled("Charset: ", gen_label_style),
                Span::styled(charset_display, gen_value_style),
                Span::styled("    Tab:cycle", gen_hint_style),
            ]),
            Line::from(""),
        ];
        let gen_para = Paragraph::new(Text::from(gen_lines)).alignment(Alignment::Center);
        f.render_widget(gen_para, chunks[gen_idx]);

        let content_active = editor.cursor_line >= 2;
        let content_box = Block::default()
            .title(" Additional Content ")
            .borders(Borders::ALL)
            .border_style(if content_active {
                Style::default().fg(primary)
            } else {
                Style::default().fg(secondary)
            });

        // Rows this box can show CONTENT in. See content_box_rows: the two
        // border rows are not the only overhead, because content_lines
        // always begins with a blank line (below), which takes one inner
        // row. Using height - 2 let the cursor sit one row below the last
        // drawn line, which made the final content line unreachable - the
        // scroll offset advanced, but the line the cursor was on was never
        // rendered, so the end of a long entry could not be seen.
        let content_height = content_box_rows(editor, area);
        // Record the measured height for the key handler, which has no
        // terminal size of its own and must refuse input this box cannot
        // draw. Written every frame, so a resize is picked up on the next
        // draw - the same arrangement as draw_help's help_body_height.
        app.editor_content_rows = Some(content_height);

        let cursor_content_line = editor.cursor_line.saturating_sub(2);
        if cursor_content_line >= editor.content_scroll_offset + content_height {
            editor.content_scroll_offset =
                cursor_content_line.saturating_sub(content_height.saturating_sub(1));
        } else if cursor_content_line < editor.content_scroll_offset {
            editor.content_scroll_offset = cursor_content_line;
        }

        let content_width = chunks[content_idx].width.saturating_sub(2) as usize;
        if content_active {
            editor.ensure_h_scroll(content_width);
        }

        let mut content_lines: Vec<Line> = vec![Line::from("")];
        let content_text: Vec<&str> = editor.content.lines().skip(1).collect();

        for (line_idx, line) in content_text
            .iter()
            .enumerate()
            .skip(editor.content_scroll_offset)
            .take(content_height)
        {
            let actual_line = line_idx + 2;

            if editor.has_selection {
                let mut spans = vec![];

                for (current_col, ch) in
                    (editor.content_h_scroll..).zip(line.chars().skip(editor.content_h_scroll))
                {
                    let in_selection = editor.is_in_selection(actual_line, current_col);
                    let style = if in_selection {
                        Style::default().bg(primary).fg(Color::Black)
                    } else {
                        Style::default().fg(text)
                    };
                    spans.push(Span::styled(ch.to_string(), style));
                }
                content_lines.push(Line::from(spans));
            } else {
                content_lines.push(Line::from(hslice(line, editor.content_h_scroll)));
            }
        }

        // "More below" marker, matching the Preview pane's: a right-aligned
        // title on the bottom border, so it costs no content row. Shown only
        // while content continues past the bottom edge, so a short entry
        // renders exactly as before and the marker's disappearance means
        // "this is the end".
        //
        // The editor needs this as much as the preview does: on a terminal
        // around 22 rows the box is only a few lines tall, so a long entry
        // hides most of itself with nothing to say so.
        let content_total = editor.content.lines().count().saturating_sub(1);
        let content_box = if editor.content_scroll_offset + content_height < content_total {
            content_box.title(
                Title::from(Line::from(format!(" {}More ", glyphs().more_below)))
                    .alignment(Alignment::Right)
                    .position(Position::Bottom),
            )
        } else {
            content_box
        };

        let content_para = Paragraph::new(Text::from(content_lines)).block(content_box);
        f.render_widget(content_para, chunks[content_idx]);

        if is_path_active && is_path_editable {
            let col = editor.cursor_col.saturating_sub(editor.path_h_scroll);
            let cursor_x = chunks[path_idx].x + 1 + col as u16;
            let cursor_y = chunks[path_idx].y + 1;
            f.set_cursor(
                cursor_x.min(chunks[path_idx].x + chunks[path_idx].width - 2),
                cursor_y,
            );
        } else if is_password_active {
            let col = editor.cursor_col.saturating_sub(editor.password_h_scroll);
            let cursor_x = chunks[password_idx].x + 1 + col as u16;
            let cursor_y = chunks[password_idx].y + 1;
            f.set_cursor(cursor_x, cursor_y);
        } else if content_active {
            let line_in_content = editor.cursor_line.saturating_sub(2);
            let vis_line = line_in_content.saturating_sub(editor.content_scroll_offset);
            let lines_in_box: Vec<&str> = editor.content.lines().skip(1).collect();
            let current_line_text = lines_in_box.get(line_in_content).unwrap_or(&"");
            let col = editor
                .cursor_col
                .min(current_line_text.len())
                .saturating_sub(editor.content_h_scroll);
            let cursor_x = chunks[content_idx].x + 1 + col as u16;
            let cursor_y = chunks[content_idx].y + 2 + vis_line as u16;
            let cursor_y = cursor_y.min(chunks[content_idx].y + chunks[content_idx].height - 2);
            f.set_cursor(cursor_x, cursor_y);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::EntryEditor;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    /// Render the editor into a TestBackend and return the buffer, so the
    /// greyed-out generation controls can be asserted on what the user
    /// actually sees rather than on the style-building code.
    fn render_editor(editor: EntryEditor) -> ratatui::buffer::Buffer {
        render_editor_sized(editor, 80, 30)
    }

    /// As render_editor, with an explicit frame size. The Additional
    /// Content box's height is driven by the terminal height, so tests that
    /// care about the box being cramped need to choose it.
    fn render_editor_sized(
        editor: EntryEditor,
        width: u16,
        height: u16,
    ) -> ratatui::buffer::Buffer {
        let mut app = crate::handlers::app_with_entries(&[]);
        app.editor = Some(editor);
        app.mode = crate::models::AppMode::Editor;

        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        terminal.backend().buffer().clone()
    }

    /// True when any cell on the row containing `needle` carries `color`.
    fn row_has_color(buf: &ratatui::buffer::Buffer, needle: &str, color: Color) -> bool {
        let width = buf.area().width as usize;
        let flat: String = buf
            .content()
            .iter()
            .map(|cell| cell.symbol.chars().next().unwrap_or(' '))
            .collect();

        for row_start in (0..flat.chars().count()).step_by(width) {
            let row: String = flat.chars().skip(row_start).take(width).collect();
            if row.contains(needle) {
                return buf
                    .content()
                    .iter()
                    .skip(row_start)
                    .take(width)
                    .any(|cell| cell.fg == color);
            }
        }
        false
    }

    fn editor_with_cursor_on(line: usize) -> EntryEditor {
        let mut editor = EntryEditor::from_decrypted("work/github", "hunter2\nusername: octocat");
        editor.cursor_line = line;
        editor.cursor_col = 0;
        editor
    }

    #[test]
    fn test_gen_controls_dim_when_password_not_focused() {
        // Cursor in Additional Content: Length/Charset are not adjustable,
        // so both control rows render entirely DarkGray.
        let buf = render_editor(editor_with_cursor_on(2));
        assert!(
            row_has_color(&buf, "Length:", Color::DarkGray),
            "Length row must be dimmed when the Password field is not focused"
        );
        assert!(
            row_has_color(&buf, "Charset:", Color::DarkGray),
            "Charset row must be dimmed when the Password field is not focused"
        );
    }

    #[test]
    fn test_gen_controls_highlighted_when_password_focused() {
        // Cursor on the Password field: the controls are live, so the
        // labels carry the accent colour and the rows are not dimmed.
        let buf = render_editor(editor_with_cursor_on(1));
        // Take the expected accent from the same path the renderer uses -
        // the default config's theme, through downgrade() - rather than
        // hard-coding a hex value or assuming a truecolor terminal.
        let config = crate::config::Config::default();
        let primary =
            crate::ui::glyphs::downgrade(config.parse_color(&config.effective_theme().accent));
        assert!(
            row_has_color(&buf, "Length:", primary),
            "Length label must use the accent colour while the Password field is focused"
        );
        assert!(
            !row_has_color(&buf, "Length:", Color::DarkGray),
            "Length row must not be dimmed while the Password field is focused"
        );
    }

    #[test]
    fn test_path_box_dimmed_for_existing_entry() {
        // Regression guard for the behaviour the generation controls now
        // mirror: a locked Path box is greyed out on an existing entry.
        let buf = render_editor(editor_with_cursor_on(1));
        assert!(row_has_color(&buf, "Path", Color::DarkGray));
    }

    /// Rows of the rendered frame, trailing blanks trimmed.
    fn frame_rows(buf: &ratatui::buffer::Buffer) -> Vec<String> {
        let width = buf.area().width as usize;
        let flat: String = buf
            .content()
            .iter()
            .map(|cell| cell.symbol.chars().next().unwrap_or(' '))
            .collect();
        (0..flat.chars().count())
            .step_by(width)
            .map(|start| {
                flat.chars()
                    .skip(start)
                    .take(width)
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .collect()
    }

    /// True when `text` appears as a whole content line inside the box.
    fn line_is_drawn(buf: &ratatui::buffer::Buffer, text: &str) -> bool {
        frame_rows(buf)
            .iter()
            .any(|row| row.contains(&format!("{text} ")) || row.trim_end().ends_with(text))
    }

    #[test]
    fn every_content_line_scrolls_into_view() {
        // A regression guard for an off-by-one in the scroll arithmetic: the
        // box counted height - 2 usable rows, but one inner row is taken by
        // the blank line the renderer always emits first. The cursor was
        // therefore allowed one row below the last drawn line, so the final
        // lines of a long entry could never be brought on screen - scrolling
        // appeared to stop short and the tail was unreachable.
        //
        // Walks the cursor down with the real Down binding, the way a user
        // reaches the end of the content, and asserts each line renders.
        let lines = 20;
        let mut content = "hunter2".to_string();
        for i in 0..lines {
            content.push_str(&format!("\nL{i:02}"));
        }

        let mut app = crate::handlers::app_with_entries(&[]);
        app.editor = Some(EntryEditor::from_decrypted("work/github", &content));
        app.mode = crate::models::AppMode::Editor;

        let backend = TestBackend::new(80, 30);
        let mut terminal = Terminal::new(backend).unwrap();

        // Enter Additional Content, then walk to the bottom line.
        for _ in 0..=lines {
            crate::handlers::handle_editor_mode(
                &mut app,
                crossterm::event::KeyEvent::new(
                    crossterm::event::KeyCode::Down,
                    crossterm::event::KeyModifiers::NONE,
                ),
            )
            .unwrap();

            let cursor_line = app.editor.as_ref().unwrap().cursor_line;
            let expected = format!("L{:02}", cursor_line - 2);
            terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
            let buf = terminal.backend().buffer().clone();
            assert!(
                line_is_drawn(&buf, &expected),
                "the line the cursor is on ({expected}, cursor_line {cursor_line}) must be visible"
            );
        }

        // And the very last line specifically: the case that used to fail.
        let last = format!("L{:02}", lines - 1);
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        let buf = terminal.backend().buffer().clone();
        assert!(
            line_is_drawn(&buf, &last),
            "the last content line ({last}) must be reachable"
        );
    }

    /// The Additional Content box's bottom border row, which is where the
    /// "more below" marker lives.
    fn content_bottom_border(buf: &ratatui::buffer::Buffer) -> String {
        let rows = frame_rows(buf);
        match rows.iter().position(|r| r.contains("Additional Content")) {
            Some(title) => rows[title..]
                .iter()
                .find(|r| r.contains('└'))
                .cloned()
                .unwrap_or_default(),
            None => String::new(),
        }
    }

    fn entry_with_fields(n: usize) -> EntryEditor {
        let mut content = "hunter2".to_string();
        for i in 0..n {
            content.push_str(&format!("\nfield{i:02}: v{i:02}"));
        }
        EntryEditor::from_decrypted("work/github", &content)
    }

    #[test]
    fn content_box_marks_more_below_only_when_it_overflows() {
        // The marker's whole job is to say the box is hiding something, so
        // it must not appear on an entry that fits - and it matters most in
        // the cramped case, where the box is only a few rows tall.
        let buf = render_editor_sized(entry_with_fields(2), 80, 30);
        assert!(
            !content_bottom_border(&buf).contains("More"),
            "a short entry fits, so nothing is hidden: {:?}",
            content_bottom_border(&buf)
        );

        let buf = render_editor_sized(entry_with_fields(40), 80, 24);
        assert!(
            content_bottom_border(&buf).contains("More"),
            "a long entry in a cramped box must say there is more: {:?}",
            content_bottom_border(&buf)
        );
    }

    #[test]
    fn content_box_marks_more_below_in_both_flows() {
        // Editor:Edit and Editor:New stack their chunks differently, so the
        // box's height differs between them by three rows. The marker must
        // track the real height in both rather than a hardcoded threshold.
        let content = entry_with_fields(40);
        let edit = render_editor_sized(content.clone(), 80, 24);
        assert!(
            content_bottom_border(&edit).contains("More"),
            "Editor:Edit must mark the overflow"
        );

        let mut new = EntryEditor::new("");
        new.path = "work/new".to_string();
        new.content = content.to_content();
        let new = render_editor_sized(new, 80, 22);
        assert!(
            content_bottom_border(&new).contains("More"),
            "Editor:New must mark the overflow at its own (lower) threshold"
        );
    }
}
