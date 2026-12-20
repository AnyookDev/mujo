use crate::app::App;
use crate::models::AppMode;
use crate::pass::PassCommand;
use crate::password::validate_entry_path;
use anyhow::Result;
use crossterm::event::KeyCode;
use std::time::Instant;

pub fn handle_confirm_delete(app: &mut App, code: KeyCode) -> Result<()> {
    // A pending pull reuses this y/n prompt (the same mechanism the delete
    // flow uses): y merges the already-fetched upstream (git_merge_upstream;
    // the fetch already ran when the prompt was raised), n/Esc leaves
    // everything untouched. Both return to pull_return_mode, the mode the
    // pull was asked from (the git pane or Normal mode).
    if app.pending_pull {
        match code {
            KeyCode::Char('y') | KeyCode::Char('Y') => {
                app.pending_pull = false;
                app.mode = app.pull_return_mode;
                if let Err(e) = app.git_merge_upstream() {
                    app.message = Some((format!("Error: {}", e), Instant::now()));
                }
            }
            KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Char('q') => {
                app.pending_pull = false;
                app.mode = app.pull_return_mode;
                app.message = Some(("Pull cancelled".to_string(), Instant::now()));
            }
            _ => {
                // Anything else is refused: pulse the prompt so the
                // user can see it is waiting for y/n.
                app.pulse_prompt();
            }
        }
        return Ok(());
    }
    match code {
        KeyCode::Char('y') | KeyCode::Char('Y') => {
            if let Some(idx) = app.entry_to_delete {
                let entry = &app.entries[app.filtered_entries[idx]];
                let rel_path = entry
                    .path
                    .strip_prefix(&app.store_path)
                    .unwrap_or(&entry.path)
                    .to_string_lossy()
                    .to_string();
                let rel_path = rel_path
                    .strip_suffix(".gpg")
                    .unwrap_or(&rel_path)
                    .to_string();
                // Only the removal argument is normalised: the tree node was
                // already identified above, and pass interpolates the path
                // it receives into its own commit message.
                let rel_path = normalize_remove_path(&rel_path).to_string();
                let is_dir = entry.is_dir;

                app.entry_to_delete = None;

                // Single files keep the pass rm path (its commit message
                // has no trailing slash); folders are removed directly
                // (see App::remove_folder), because pass's own rm commit
                // for a directory reads "Remove <path>/ from store." with
                // a trailing slash. remove_folder applies the alt-screen
                // repair itself: with_alt_repair's closure cannot capture
                // &mut app here.
                let result = if is_dir {
                    app.remove_folder(&rel_path)
                } else {
                    // pass rm invokes gpg, whose pinentry-curses leaves the
                    // terminal on the normal screen: repair the alt screen
                    // afterwards, like the other gpg paths.
                    app.with_alt_repair(true, || PassCommand::remove(&rel_path, is_dir))
                };
                if let Err(e) = result {
                    app.mode = AppMode::Normal;
                    app.message = Some((format!("{}: error - {}", rel_path, e), Instant::now()));
                } else {
                    app.mode = AppMode::Normal;
                    app.message = Some((format!("{} deleted", rel_path), Instant::now()));
                    let _ = app.reload_entries();
                }
            } else {
                app.entry_to_delete = None;
                app.mode = AppMode::Normal;
            }
        }
        KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Char('q') => {
            // Report the store-relative path (like the other operation
            // messages: "Saved <path>", "Moved <a> → <b>"), not just the
            // display name, so deletion feedback stays consistent.
            let not_deleted_msg = if let Some(idx) = app.entry_to_delete {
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
                        let rel_path = rel_path
                            .strip_suffix(".gpg")
                            .unwrap_or(&rel_path)
                            .to_string();
                        format!("{} not deleted", rel_path)
                    })
            } else {
                None
            };

            app.entry_to_delete = None;
            app.mode = AppMode::Normal;

            if let Some(msg) = not_deleted_msg {
                app.message = Some((msg, Instant::now()));
            } else {
                app.message = Some(("Delete cancelled".to_string(), Instant::now()));
            }
        }
        _ => {
            // Anything else is refused: pulse the prompt so the
            // user can see it is waiting for y/n.
            app.pulse_prompt();
        }
    }
    Ok(())
}

pub fn handle_add_folder_mode(app: &mut App, code: KeyCode) -> Result<()> {
    match code {
        KeyCode::Esc => {
            app.mode = AppMode::Normal;
            app.command_buffer.clear();
        }
        KeyCode::Enter => {
            if !app.command_buffer.is_empty() {
                let folder_name = app.command_buffer.clone();
                if let Err(e) = app.create_folder(&folder_name) {
                    app.message = Some((format!("Error creating folder: {}", e), Instant::now()));
                } else {
                    let _ = app.reload_entries();
                }
            }
            app.mode = AppMode::Normal;
            app.command_buffer.clear();
        }
        KeyCode::Char(c) => app.command_buffer.push(c),
        KeyCode::Backspace => {
            app.command_buffer.pop();
        }
        _ => {
            // Letters are input here, but arrows, Tab and the like do
            // nothing: pulse so the user can see the prompt is waiting for
            // text rather than being unresponsive.
            app.pulse_prompt();
        }
    }
    Ok(())
}

/// Strip a single trailing separator from a store-relative path for the
/// removal commit message: a folder's trailing "/" would read "Remove X/
/// from store.". Internal separators are kept, so nested paths stay
/// "Misc/Ebay". (Folders no longer go through pass rm - see
/// App::remove_folder - but the argument is normalised the same way for
/// both paths.)
fn normalize_remove_path(path: &str) -> &str {
    path.strip_suffix('/').unwrap_or(path)
}

/// Normalize a move destination to a store-relative path. Relative paths
/// pass through unchanged; an absolute path under `store_path` is trimmed
/// to its store-relative form. Returns `None` for an absolute path outside
/// the store, which the caller reports as an error.
fn normalize_dest(dest: &str, store_path: &std::path::Path) -> Option<String> {
    if dest.starts_with('/') {
        dest.strip_prefix(store_path.to_string_lossy().as_ref())
            .map(|rest| rest.trim_start_matches('/').to_string())
    } else {
        Some(dest.to_string())
    }
}

/// Validate the destination typed in Move mode and, when it is acceptable,
/// enter the ConfirmMove prompt with it held in `move_dest`. On any
/// rejection the message explains why and Move mode is left, matching the
/// previous immediate-failure behaviour.
///
/// Rejections stay in Move mode (not the prompt) on purpose: the status bar
/// only surfaces `app.message` outside the confirm modes, so a message
/// raised while a prompt is up would never be seen.
///
/// The destination is resolved and validated HERE, before the prompt, so
/// the sentence the user confirms names the exact string `y` will commit -
/// validation that could still change or reject it afterwards would make
/// the prompt a lie.
fn stage_move(app: &mut App, source: &str, dest_raw: &str) {
    let dest_raw = dest_raw.trim().trim_end_matches('/');

    if dest_raw.is_empty() {
        app.message = Some(("Destination cannot be empty".to_string(), Instant::now()));
        return;
    }

    if source == dest_raw {
        app.message = Some((
            "Source and destination are the same".to_string(),
            Instant::now(),
        ));
        leave_move(app);
        return;
    }

    if let Err(e) = validate_entry_path(dest_raw) {
        app.message = Some((format!("Error: {}", e), Instant::now()));
        leave_move(app);
        return;
    }

    // Normalize the destination before handing it to `pass mv`. pass builds
    // its destination as "$PREFIX/<dest>", so an absolute dest would be
    // recreated *inside* the store: moving an entry to "/home/me/nested1"
    // produced ~/.password-store/home/me/nested1. Strip a leading store
    // prefix (e.g. a pasted absolute path into the store) and reject any
    // other absolute path.
    let dest: String = match normalize_dest(dest_raw, &app.store_path) {
        Some(d) => d,
        None => {
            app.message = Some((
                format!(
                    "Destination must be inside the password store ({})",
                    app.store_path.to_string_lossy()
                ),
                Instant::now(),
            ));
            leave_move(app);
            return;
        }
    };

    if dest.is_empty() {
        app.message = Some((
            "Destination cannot be the store root".to_string(),
            Instant::now(),
        ));
        leave_move(app);
        return;
    }

    let store_path = &app.store_path;
    let dest_with_gpg = if dest.ends_with(".gpg") {
        store_path.join(&dest)
    } else {
        store_path.join(format!("{}.gpg", dest))
    };

    if dest_with_gpg.exists() {
        app.message = Some((format!("{} already exists", dest), Instant::now()));
        leave_move(app);
        return;
    }

    // The old immediate-move path announced a not-yet-existing parent
    // folder here. It cannot survive into the prompt (messages do not
    // render there), so the prompt sentence carries it instead - see
    // ui::status_bar's ConfirmMove arm - which is the better place for it
    // anyway: the user sees it at the moment they decide.

    // Hold the destination and ask. The source stays in move_source so the
    // prompt and the commit read the same pair.
    app.move_dest = Some(dest);
    app.mode = AppMode::ConfirmMove;
}

/// True when committing `dest` will create its parent folder first, so the
/// ConfirmMove prompt can say so before the move runs.
pub(crate) fn move_creates_parent(app: &App, dest: &str) -> bool {
    std::path::Path::new(dest)
        .parent()
        .map(|p| !app.store_path.join(p).exists())
        .unwrap_or(false)
}

/// Leave Move mode and drop the pending source/destination. Used by both
/// the cancel paths and the successful commit.
fn leave_move(app: &mut App) {
    app.mode = AppMode::Normal;
    app.command_buffer.clear();
    app.move_source = None;
    app.move_dest = None;
}

/// Run the `pass mv` the ConfirmMove prompt just confirmed, using the
/// destination staged in `move_dest`. The user already saw this exact
/// destination, so nothing is re-validated here; a failure at this point is
/// reported like any other move error.
fn commit_move(app: &mut App) {
    let source = app.move_source.clone().unwrap_or_default();
    let dest = app.move_dest.clone().unwrap_or_default();
    let store_path = app.store_path.clone();

    if source.is_empty() || dest.is_empty() {
        // Nothing to do: a prompt with no staged destination cannot commit.
        leave_move(app);
        return;
    }

    let dest_path = store_path.join(&dest);
    // Whether the destination is an existing directory, decided BEFORE the
    // move runs: `is_dest_dir` is what pass mv needs, and it is also what
    // tells us a folder (rather than a file) was moved afterwards.
    let is_dest_dir = dest_path.is_dir();

    if let Err(e) = PassCommand::mv(&source, &dest, is_dest_dir) {
        app.message = Some((format!("Move failed: {}", e), Instant::now()));
    } else {
        // A moved folder lands at dest/<name> when dest was an existing
        // directory, and at dest itself otherwise.
        let moved_path = if is_dest_dir {
            format!(
                "{}/{}",
                dest,
                std::path::Path::new(&source)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(&source)
            )
        } else {
            dest.clone()
        };

        // pass mv cannot commit a folder holding no tracked files (git
        // cannot track an empty directory), so the move would be invisible
        // in the git pane and absent from a push. Record it here. Only for
        // folders: a moved .gpg file is trackable, so pass already
        // committed it.
        if store_path.join(&moved_path).is_dir() {
            if let Err(e) = app.commit_folder_move_if_untracked(&source, &moved_path) {
                app.message = Some((format!("Git commit failed: {}", e), Instant::now()));
            }
        }

        app.message = Some((format!("Moved {} → {}", source, moved_path), Instant::now()));
        let _ = app.reload_entries();
    }

    leave_move(app);
}

pub fn handle_move_mode(app: &mut App, code: KeyCode) -> Result<()> {
    let source = app.move_source.clone().unwrap_or_default();

    match code {
        KeyCode::Esc => {
            leave_move(app);
        }
        KeyCode::Enter => {
            // Enter stages the destination and asks; it no longer renames
            // outright. See ConfirmMove.
            if !app.command_buffer.is_empty() {
                let dest_raw = app.command_buffer.clone();
                stage_move(app, &source, &dest_raw);
            }
        }
        KeyCode::Char(c) => app.command_buffer.push(c),
        KeyCode::Backspace => {
            app.command_buffer.pop();
        }
        _ => {
            // Letters are input here, but arrows, Tab and the like do
            // nothing: pulse so the user can see the prompt is waiting for
            // text rather than being unresponsive.
            app.pulse_prompt();
        }
    }
    Ok(())
}

/// The ConfirmMove prompt: y runs the staged move, n/Esc returns to Move
/// mode with the typed destination intact, so a typo is correctable rather
/// than a dead end.
pub fn handle_confirm_move(app: &mut App, code: KeyCode) -> Result<()> {
    match code {
        KeyCode::Char('y') | KeyCode::Char('Y') => {
            commit_move(app);
        }
        KeyCode::Char('n') | KeyCode::Char('N') => {
            // Back to Move mode to fix the destination. command_buffer
            // still holds exactly what the user typed - stage_move and
            // commit_move never touch it - so editing continues where it
            // left off, and a second Enter re-stages from the same text.
            // Only the staged (normalized) destination is dropped.
            app.move_dest = None;
            app.mode = AppMode::Move;
        }
        KeyCode::Esc => {
            // Esc abandons the move outright, as it does from Move mode.
            leave_move(app);
        }
        _ => {
            // Anything else is refused: pulse the prompt so the
            // user can see it is waiting for y/n.
            app.pulse_prompt();
        }
    }
    Ok(())
}

pub fn handle_confirm_save(app: &mut App, code: KeyCode) -> Result<()> {
    match code {
        KeyCode::Char('y') | KeyCode::Char('Y') => match app.save_entry(true) {
            Ok(true) => {
                app.editor = None;
                app.mode = AppMode::Normal;
            }
            Ok(false) => {
                app.mode = AppMode::Editor;
            }
            Err(e) => {
                app.message = Some((format!("Error: {}", e), Instant::now()));
                app.mode = AppMode::Editor;
            }
        },
        KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => {
            // 'n' reverts the editor to its original state instead of
            // keeping the edits: restore the snapshotted path/content,
            // clear any selection, and put the cursor at the start of the
            // Additional Content area (cursor_line 2, col 0) so the user
            // keeps editing from the original. Esc keeps the edits and
            // just returns to the editor.
            if code == KeyCode::Esc {
                app.mode = AppMode::Editor;
            } else if let Some(editor) = app.editor.as_mut() {
                editor.path = editor.original_path.clone();
                editor.content = editor.original_content.clone();
                editor.clear_selection();
                editor.cursor_line = 2;
                editor.cursor_col = 0;
                app.mode = AppMode::Editor;
            } else {
                // No editor open (should not happen in this mode): fall
                // back to Normal.
                app.mode = AppMode::Normal;
            }
            app.message = Some(("Save cancelled".to_string(), Instant::now()));
        }
        _ => {
            // Anything else is refused: pulse the prompt so the
            // user can see it is waiting for y/n.
            app.pulse_prompt();
        }
    }
    Ok(())
}

/// Esc from the editor with unsaved changes: y saves and exits, n discards
/// and exits, Esc returns to the editor. The editor stays open (in
/// app.editor) for the whole prompt so both "save" and "keep editing" can
/// still act on it.
pub fn handle_confirm_discard(app: &mut App, code: KeyCode) -> Result<()> {
    match code {
        KeyCode::Char('y') | KeyCode::Char('Y') => {
            match app.save_entry(true) {
                Ok(true) => {
                    app.editor = None;
                    app.mode = AppMode::Normal;
                }
                // Save refused (e.g. empty entry name): the message from
                // save_entry explains why; return to the editor to fix it.
                Ok(false) => {
                    app.mode = AppMode::Editor;
                }
                Err(e) => {
                    app.message = Some((format!("Error: {}", e), Instant::now()));
                    app.mode = AppMode::Editor;
                }
            }
        }
        KeyCode::Char('n') | KeyCode::Char('N') => {
            app.discard_editor_changes();
            app.mode = AppMode::Normal;
        }
        KeyCode::Esc => {
            // Keep editing: the editor is untouched, just leave the prompt.
            app.mode = AppMode::Editor;
        }
        _ => {
            // Anything else is refused: pulse the prompt so the
            // user can see it is waiting for y/n.
            app.pulse_prompt();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn test_normalize_absolute_dest() {
        let store = Path::new("/home/user/.password-store");
        assert_eq!(
            normalize_dest("/home/user/.password-store/work/github", store),
            Some("work/github".to_string())
        );
    }

    #[test]
    fn test_normalize_relative_dest() {
        let store = Path::new("/home/user/.password-store");
        assert_eq!(
            normalize_dest("work/github", store),
            Some("work/github".to_string())
        );
    }

    #[test]
    fn test_normalize_nested_dest() {
        let store = Path::new("/home/user/.password-store");
        assert_eq!(
            normalize_dest(
                "/home/user/.password-store/work/deep/nested/folder/entry",
                store
            ),
            Some("work/deep/nested/folder/entry".to_string())
        );
    }

    #[test]
    fn test_normalize_remove_path_strips_trailing_separator() {
        assert_eq!(normalize_remove_path("VerifyEmpty/"), "VerifyEmpty");
        assert_eq!(normalize_remove_path("Misc/Ebay/"), "Misc/Ebay");
        assert_eq!(normalize_remove_path("Misc/Ebay"), "Misc/Ebay");
    }

    #[test]
    fn test_move_rejects_traversal_dest() {
        // validate_entry_path is called on dest_raw before normalize_dest,
        // so a ".." segment must produce an error message, not reach pass mv.
        use crate::app::App;
        use crate::config::Config;
        use crate::models::{AppMode, GitPaneState, NewStoreStage, PassEntry};
        use std::path::PathBuf;
        use std::time::Instant;

        let root = PathBuf::from("/store");
        let entry = PassEntry {
            path: root.join("work.gpg"),
            name: "work".to_string(),
            display_name: "work".to_string(),
            is_dir: false,
            depth: 0,
            expanded: false,
        };
        let now = Instant::now();
        let mut app = App {
            store_path: root,
            entries: vec![entry],
            filtered_entries: vec![0],
            selected: 0,
            scroll_offset: 0,
            mode: AppMode::Move,
            command_buffer: "../evil".to_string(),
            command_cursor: 0,
            search_query: String::new(),
            show_password: false,
            show_qr: false,
            current_content: None,
            current_entry_path: None,
            message: None,
            should_quit: false,
            editor: None,
            git_output: String::new(),
            git_pane: GitPaneState::Uninitialized,
            git_branch: String::new(),
            git_ahead: 0,
            git_behind: 0,
            git_uncommitted: 0,
            git_has_upstream: false,
            git_has_remote: false,
            git_remote_name: "origin".to_string(),
            git_status_short: String::new(),
            needs_clear: false,
            tui_active: false,
            git_log: String::new(),
            git_scroll: 0,
            git_h_scroll: 0,
            help_scroll_offset: 0,
            help_body_height: 0,
            editor_content_rows: None,
            help_return_mode: AppMode::Normal,
            entry_to_delete: None,
            pending_pull: false,
            pull_return_mode: AppMode::Normal,
            last_reload: now,
            security_clear_at: None,
            clipboard_tool: None,
            osc52_clear_pending_refocus: false,
            last_click: None,
            context_menu: None,
            move_source: Some("work".to_string()),
            move_dest: None,
            config: Config::default(),
            preview_scroll_offset: 0,
            preview_h_scroll: 0,
            preview_selected_line: None,
            git_identity_name: String::new(),
            git_pending_count: 0,
            last_sync: None,
            git_last_remote_update: None,
            new_store_stage: NewStoreStage::Confirm,
            jump_buf: String::new(),
            jump_at: None,
            attention: None,
        };

        handle_move_mode(&mut app, KeyCode::Enter).unwrap();
        let msg = app.message.map(|(m, _)| m).unwrap_or_default();
        assert!(
            msg.starts_with("Error:"),
            "traversal dest must produce an Error message: {msg}"
        );
        assert_eq!(app.mode, AppMode::Normal);
    }
    /// A store-backed App in Move mode, so the confirm flow can be driven
    /// with real filesystem checks (destination existence, parent folder).
    fn move_app(dir: &std::path::Path, source: &str) -> App {
        let mut app = crate::handlers::app_with_entries(&["one", "two"]);
        app.store_path = dir.to_path_buf();
        app.move_source = Some(source.to_string());
        app.command_buffer = "newdest".to_string();
        app.mode = AppMode::Move;
        app
    }

    #[test]
    fn test_enter_in_move_mode_stages_instead_of_moving() {
        // The whole point of ConfirmMove: Enter must not rename anything.
        // Only the mode and the staged destination change.
        let dir = tempfile::tempdir().unwrap();
        let mut app = move_app(dir.path(), "one");

        handle_move_mode(&mut app, KeyCode::Enter).unwrap();

        assert_eq!(
            app.mode,
            AppMode::ConfirmMove,
            "Enter must ask before moving, not move"
        );
        assert_eq!(app.move_dest.as_deref(), Some("newdest"));
        assert_eq!(
            app.move_source.as_deref(),
            Some("one"),
            "the source must still be held for the commit"
        );
        assert!(
            !dir.path().join("newdest.gpg").exists(),
            "nothing may be written before the user confirms"
        );
    }

    #[test]
    fn test_confirm_move_y_commits_staged_destination() {
        // The commit path runs pass mv, which needs a real store: assert on
        // the state transition and that the staged pair is consumed.
        let dir = tempfile::tempdir().unwrap();
        let mut app = move_app(dir.path(), "one");
        handle_move_mode(&mut app, KeyCode::Enter).unwrap();
        assert_eq!(app.mode, AppMode::ConfirmMove);

        // y commits; pass mv is expected to fail here (no real store), and
        // a failure must still leave Move mode with nothing staged.
        handle_confirm_move(&mut app, KeyCode::Char('y')).unwrap();

        assert_eq!(app.mode, AppMode::Normal);
        assert!(app.move_source.is_none(), "source must be cleared");
        assert!(app.move_dest.is_none(), "destination must be cleared");
        assert!(app.command_buffer.is_empty());
    }

    #[test]
    fn test_confirm_move_n_returns_to_move_with_buffer_intact() {
        // A typo must be correctable, not a dead end: n returns to Move
        // mode with the typed destination still in the buffer.
        let dir = tempfile::tempdir().unwrap();
        let mut app = move_app(dir.path(), "one");
        handle_move_mode(&mut app, KeyCode::Enter).unwrap();

        handle_confirm_move(&mut app, KeyCode::Char('n')).unwrap();

        assert_eq!(app.mode, AppMode::Move, "n must return to editing the move");
        assert_eq!(app.command_buffer, "newdest", "the typed text must survive");
        assert_eq!(app.move_source.as_deref(), Some("one"));
        assert!(app.move_dest.is_none(), "the staged dest must be dropped");
    }

    #[test]
    fn test_confirm_move_esc_abandons_the_move() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = move_app(dir.path(), "one");
        handle_move_mode(&mut app, KeyCode::Enter).unwrap();

        handle_confirm_move(&mut app, KeyCode::Esc).unwrap();

        assert_eq!(app.mode, AppMode::Normal);
        assert!(app.move_source.is_none());
        assert!(app.move_dest.is_none());
        assert!(app.command_buffer.is_empty());
    }

    #[test]
    fn typed_prompts_pulse_on_unusable_keys_but_not_on_typing() {
        // In AddFolder/Move letters are INPUT, so typing must never pulse;
        // only keys that do nothing there (arrows, Tab, Delete) should.
        let dir = tempfile::tempdir().unwrap();

        for mode in [AppMode::AddFolder, AppMode::Move] {
            let mut app = move_app(dir.path(), "one");
            app.mode = mode;
            app.attention = None;

            // A letter is input: no pulse, and it lands in the buffer.
            handle_add_folder_mode(&mut app, KeyCode::Char('a')).unwrap();
            handle_move_mode(&mut app, KeyCode::Char('a')).unwrap();
            assert!(
                !app.attention_active(),
                "{mode:?} must not pulse while the user is typing a name"
            );
            assert!(
                app.command_buffer.ends_with('a'),
                "{mode:?} must accept text"
            );

            // A key that does nothing there is refused: pulse.
            handle_add_folder_mode(&mut app, KeyCode::Delete).unwrap();
            handle_move_mode(&mut app, KeyCode::Delete).unwrap();
            assert!(
                app.attention_active(),
                "{mode:?} must pulse on a key that does nothing"
            );
        }
    }

    #[test]
    fn refused_key_pulses_the_prompt() {
        // A key outside the prompt's keybindings must arm the attention
        // pulse: that is what makes the refusal visible instead of silent.
        let dir = tempfile::tempdir().unwrap();
        let mut app = move_app(dir.path(), "one");
        handle_move_mode(&mut app, KeyCode::Enter).unwrap();
        app.attention = None;

        handle_confirm_move(&mut app, KeyCode::Char('x')).unwrap();

        assert!(
            app.attention_active(),
            "a refused key must pulse the prompt"
        );
        assert_eq!(app.mode, AppMode::ConfirmMove, "and must not dismiss it");
    }

    #[test]
    fn accepted_key_does_not_pulse() {
        // y/n/Esc are answers, not refusals: they must not arm the pulse.
        let dir = tempfile::tempdir().unwrap();
        let mut app = move_app(dir.path(), "one");
        handle_move_mode(&mut app, KeyCode::Enter).unwrap();
        app.attention = None;

        handle_confirm_move(&mut app, KeyCode::Char('n')).unwrap();

        assert!(
            !app.attention_active(),
            "answering the prompt is not a refusal and must not pulse"
        );
    }

    #[test]
    fn confirm_move_ignores_other_keys() {
        // Only y/n/Esc may act: a stray keypress must not commit the move
        // or leave the prompt.
        let dir = tempfile::tempdir().unwrap();
        let mut app = move_app(dir.path(), "one");
        handle_move_mode(&mut app, KeyCode::Enter).unwrap();

        for code in [KeyCode::Char('x'), KeyCode::Enter, KeyCode::Backspace] {
            handle_confirm_move(&mut app, code).unwrap();
            assert_eq!(
                app.mode,
                AppMode::ConfirmMove,
                "{code:?} must not dismiss the prompt"
            );
            assert_eq!(app.move_dest.as_deref(), Some("newdest"));
        }
    }

    #[test]
    fn test_move_rejects_existing_destination_before_prompting() {
        // A destination that already exists is refused with a message and
        // no prompt: the message has to render, and it cannot in a confirm
        // mode (see message_slot_available).
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("taken.gpg"), "x").unwrap();
        let mut app = move_app(dir.path(), "one");
        app.command_buffer = "taken".to_string();

        handle_move_mode(&mut app, KeyCode::Enter).unwrap();

        assert_eq!(app.mode, AppMode::Normal, "a rejected move must not prompt");
        assert!(
            app.message.as_ref().unwrap().0.contains("already exists"),
            "the rejection must be explained: {:?}",
            app.message
        );
        assert!(app.move_dest.is_none());
    }

    #[test]
    fn test_move_creates_parent_reports_missing_folder() {
        let dir = tempfile::tempdir().unwrap();
        let app = move_app(dir.path(), "one");

        // "nested/deep" has no parent folder yet.
        assert!(move_creates_parent(&app, "nested/deep"));
        // A top-level destination has the store itself as parent.
        assert!(!move_creates_parent(&app, "flat"));
        // An existing folder is not "created".
        std::fs::create_dir_all(dir.path().join("here")).unwrap();
        assert!(!move_creates_parent(&app, "here/entry"));
    }

    #[test]
    fn test_confirm_move_n_then_edit_then_enter_restages() {
        // The full typo-recovery loop: Enter stages, n returns to editing,
        // the text is corrected, Enter stages the corrected destination.
        let dir = tempfile::tempdir().unwrap();
        let mut app = move_app(dir.path(), "one");
        handle_move_mode(&mut app, KeyCode::Enter).unwrap();
        assert_eq!(app.move_dest.as_deref(), Some("newdest"));

        handle_confirm_move(&mut app, KeyCode::Char('n')).unwrap();
        // Fix the typo the same way a user would: backspace then retype.
        handle_move_mode(&mut app, KeyCode::Backspace).unwrap();
        handle_move_mode(&mut app, KeyCode::Char('t')).unwrap();
        handle_move_mode(&mut app, KeyCode::Enter).unwrap();

        assert_eq!(app.mode, AppMode::ConfirmMove);
        assert_eq!(
            app.move_dest.as_deref(),
            Some("newdest"),
            "the corrected text must be what gets staged"
        );
    }

    #[test]
    fn test_confirm_move_prompt_survives_repeated_enter() {
        // Enter while the prompt is up must not re-stage or commit: only
        // y/n/Esc act on a ConfirmMove prompt.
        let dir = tempfile::tempdir().unwrap();
        let mut app = move_app(dir.path(), "one");
        handle_move_mode(&mut app, KeyCode::Enter).unwrap();

        handle_confirm_move(&mut app, KeyCode::Enter).unwrap();
        handle_confirm_move(&mut app, KeyCode::Enter).unwrap();

        assert_eq!(app.mode, AppMode::ConfirmMove);
        assert_eq!(app.move_dest.as_deref(), Some("newdest"));
    }

    #[test]
    fn test_move_prompt_shows_staged_destination() {
        // The sentence must name exactly what y commits: the staged
        // destination, not whatever the buffer happens to hold.
        let dir = tempfile::tempdir().unwrap();
        let mut app = move_app(dir.path(), "one");
        handle_move_mode(&mut app, KeyCode::Enter).unwrap();

        // Editing the buffer after staging must not change the prompt.
        app.command_buffer = "somethingelse".to_string();

        let units = crate::ui::status_bar::confirm_move_units(
            &app,
            ratatui::style::Color::Reset,
            ratatui::style::Style::default(),
            ratatui::style::Style::default(),
        );
        let rendered: String = units
            .iter()
            .flat_map(|u| u.iter())
            .map(|s| s.content.to_string())
            .collect();
        assert!(
            rendered.contains("newdest"),
            "the prompt must name the staged destination: {rendered}"
        );
        assert!(
            !rendered.contains("somethingelse"),
            "the prompt must not follow the buffer: {rendered}"
        );
    }
}
