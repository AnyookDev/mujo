use super::App;
use crate::models::{DecryptedContent, PassEntry};
use crate::pass::PassCommand;
use anyhow::Result;
use std::path::{Path, PathBuf};
use std::time::Instant;
use walkdir::WalkDir;

impl App {
    pub fn create_folder(&mut self, name: &str) -> Result<()> {
        let normalized = name
            .trim_start_matches('/')
            .trim_end_matches('/')
            .replace("//", "/");

        if normalized.is_empty() {
            return Err(anyhow::anyhow!("Folder name cannot be empty"));
        }

        if normalized.starts_with("..")
            || normalized.contains("/../")
            || normalized.ends_with("/..")
        {
            return Err(anyhow::anyhow!("Invalid path"));
        }

        let folder_path = self.store_path.join(&normalized);

        if !folder_path.starts_with(&self.store_path) {
            return Err(anyhow::anyhow!("Path escapes password store"));
        }

        std::fs::create_dir_all(&folder_path)?;

        // Git cannot track an empty directory: seed the folder with a
        // .gitkeep (invisible to the UI, which skips dotfiles) so it
        // survives a clone.
        let _ = std::fs::write(folder_path.join(".gitkeep"), "");

        if self.store_path.join(".git").exists() {
            // Stage through the shared git_cmd path (git -C <store>), then
            // commit: a push sends only commits and the ahead count is
            // derived from commits, so staging alone would leave the pane
            // reporting "0 ahead" while the folder sits uncommitted.
            let _ = self.git_cmd(&["add", &normalized]);
            let marker = format!("{}/.gitkeep", normalized);
            let pending = self
                .git_cmd(&["status", "--porcelain", "--", &marker])
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false);
            if pending {
                // On failure keep the staged state (nothing is reset here)
                // and surface the error like other git failures.
                if let Err(e) = self.commit_staged(&format!("Add folder {} to store.", normalized))
                {
                    self.message = Some((format!("Git commit failed: {}", e), Instant::now()));
                }
            }
        }

        self.message = Some((format!("{} created", normalized), Instant::now()));

        Ok(())
    }

    /// Remove a folder from the store directly instead of via `pass rm`.
    /// pass's rm for a directory commits "Remove $path/ from store." with
    /// a trailing slash - the slash is added by pass itself, so normalising
    /// the argument cannot remove it - which reads inconsistently next to
    /// the folder-add message ("Add folder <name> to store."). Removing
    /// the directory here and committing through the shared git_cmd path
    /// yields "Remove <path> from store.", with nested paths keeping
    /// their internal separators.
    ///
    /// The alt-screen repair wrapper is applied here rather than at the
    /// call site: with_alt_repair's closure cannot capture &mut self, so
    /// the handler cannot wrap this &mut self method in it. No gpg child
    /// runs on this path (unlike pass rm), so the repair is for symmetry
    /// with the other removal flows only.
    pub fn remove_folder(&mut self, rel_path: &str) -> Result<()> {
        let dir = self.store_path.join(rel_path);
        self.with_alt_repair(true, || {
            if dir.is_dir() {
                std::fs::remove_dir_all(&dir)?;
            }
            Ok(())
        })?;

        // Stage the deletion and commit, only in a git-tracked store. The
        // directory is already gone from the working tree, so `git rm -r`
        // stages the tracked deletions beneath it; -f --ignore-unmatch
        // keeps a folder holding modified or never-committed files (e.g.
        // a fresh .gitkeep) from failing the whole removal.
        if self.git_is_initialized() {
            let _ = self.git_cmd(&["rm", "-r", "-f", "--ignore-unmatch", rel_path]);
            // Commit only when the removal actually staged something for
            // this path, like create_folder commits only when its
            // .gitkeep is pending: an empty commit would fail with
            // "nothing to commit".
            let pending = self
                .git_cmd(&["status", "--porcelain", "--", rel_path])
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false);
            if pending {
                if let Err(e) = self.commit_staged(&format!("Remove {} from store.", rel_path)) {
                    self.message = Some((format!("Git commit failed: {}", e), Instant::now()));
                }
            }
        }

        Ok(())
    }

    /// Commit a folder move that `pass mv` left uncommitted.
    ///
    /// `pass mv` commits through git_add_file, which stages the path it
    /// moved and then commits - but git cannot track a directory, empty or
    /// otherwise, without a file inside it. Moving a folder that is empty
    /// therefore renames it on disk and stages nothing, so no commit is made
    /// and the move never reaches the git pane or a push. Only the empty
    /// case is affected: a moved .gpg file is itself trackable, so pass
    /// commits that even when its parent folder is untracked.
    ///
    /// Called only after a successful folder move in a git store. Seeds the
    /// destination with the same .gitkeep create_folder uses (git cannot
    /// track an empty directory, so there is no other way to record it),
    /// stages it, and commits. A folder that already has tracked content is
    /// left alone - that move was already committed by pass mv - so the
    /// common case is a no-op and no empty commit is ever attempted.
    ///
    /// Returns an error only when staging or committing actually fails; the
    /// caller reports it without failing the move, which already succeeded.
    pub fn commit_folder_move_if_untracked(&mut self, source: &str, dest: &str) -> Result<()> {
        if !self.git_is_initialized() {
            return Ok(());
        }

        // Already committed by pass mv: the destination has tracked content.
        // Checking tracked files (not `status --porcelain`) is what
        // distinguishes "git knows about this folder" from "nothing to
        // stage": an empty folder reads as clean either way, and only
        // ls-files tells them apart.
        let tracked = self.git_cmd(&["ls-files", "--", dest])?;
        if !tracked.trim().is_empty() {
            return Ok(());
        }

        // The folder exists but git has nothing under it - git cannot track
        // a directory with no files, so seed the marker create_folder uses.
        // Without this, `git add <dir>` stages nothing and the commit would
        // have nothing to record.
        let dest_dir = self.store_path.join(dest);
        if !dest_dir.is_dir() {
            return Ok(());
        }
        let _ = std::fs::write(dest_dir.join(".gitkeep"), "");

        let _ = self.git_cmd(&["add", "--", dest]);
        let pending = self
            .git_cmd(&["status", "--porcelain", "--", dest])
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);
        if pending {
            self.commit_staged(&format!("Rename {} to {}.", source, dest))?;
        }

        Ok(())
    }

    pub fn load_entries(&mut self) -> Result<()> {
        self.entries.clear();

        for entry in WalkDir::new(&self.store_path)
            .sort_by(|a, b| {
                let a_parent = a.path().parent();
                let b_parent = b.path().parent();

                if a_parent == b_parent {
                    let a_is_dir = a.file_type().is_dir();
                    let b_is_dir = b.file_type().is_dir();

                    match (a_is_dir, b_is_dir) {
                        (true, false) => std::cmp::Ordering::Less,
                        (false, true) => std::cmp::Ordering::Greater,
                        _ => {
                            let a_name = a.file_name().to_string_lossy().to_lowercase();
                            let b_name = b.file_name().to_string_lossy().to_lowercase();
                            a_name.cmp(&b_name)
                        }
                    }
                } else {
                    std::cmp::Ordering::Equal
                }
            })
            .into_iter()
            .filter_map(|e| e.ok())
        {
            let path = entry.path();
            let depth = path.strip_prefix(&self.store_path)?.components().count();

            if path == self.store_path {
                continue;
            }

            // Hidden entries are skipped by store-relative COMPONENT, not
            // just by the yielded file name: WalkDir still descends into a
            // hidden directory that was skipped, and its children (whose
            // own names are not dot-prefixed) would otherwise leak into
            // the listing. Checking the stripped path also keeps the store
            // root's own prefix from matching. This covers .git as well as
            // any other dot directory (e.g. a config dir created under a
            // HOME that doubles as the store in tests).
            if path.strip_prefix(&self.store_path)?.components().any(|c| {
                c.as_os_str()
                    .to_str()
                    .map(|s| s.starts_with('.'))
                    .unwrap_or(false)
            }) {
                continue;
            }

            let is_dir = path.is_dir();
            let is_gpg = path.extension().map(|e| e == "gpg").unwrap_or(false);

            if is_dir || is_gpg {
                let entry = PassEntry::new(
                    path.to_path_buf(),
                    &self.store_path,
                    depth.saturating_sub(1),
                );
                self.entries.push(entry);
            }
        }

        Ok(())
    }

    pub fn get_selected_rel_path(&self) -> Option<String> {
        self.filtered_entries.get(self.selected).map(|idx| {
            let entry = &self.entries[*idx];
            let path = entry
                .path
                .strip_prefix(&self.store_path)
                .unwrap_or(&entry.path)
                .to_string_lossy()
                .to_string();
            path.strip_suffix(".gpg").unwrap_or(&path).to_string()
        })
    }

    /// Decrypt the selected entry. `interactive` is true when the user
    /// asked for this decrypt (Enter, reveal, edit load): pass show
    /// invokes gpg, whose pinentry-curses leaves the terminal on the
    /// normal screen, so the TUI repairs the alt screen afterwards (see
    /// with_alt_repair). The preview refresh calls this on every cursor
    /// move with false - a background show must never touch the terminal.
    pub fn decrypt_current_entry(&mut self, interactive: bool) -> Result<()> {
        if let Some(rel_path) = self.get_selected_rel_path() {
            let entry = &self.entries[*self.filtered_entries.get(self.selected).unwrap()];

            if entry.is_dir {
                return Ok(());
            }

            let content = if self.store_path.exists() {
                self.with_alt_repair(interactive, || PassCommand::show(&rel_path))?
            } else {
                "SuperSecretP@ssw0rd123!\nusername: johndoe\nurl: https://example.com/\nemail: john@example.com".to_string()
            };

            self.current_content = Some(DecryptedContent::parse(&content));
            self.current_entry_path = Some(rel_path);
            self.show_password = false;
            self.show_qr = false;
            self.preview_scroll_offset = 0;
            self.preview_h_scroll = 0;
            self.preview_selected_line = None;
        }

        Ok(())
    }

    pub fn clear_preview(&mut self) {
        self.current_content = None;
        self.current_entry_path = None;
        self.show_password = false;
        self.show_qr = false;
        self.preview_scroll_offset = 0;
        self.preview_h_scroll = 0;
        self.preview_selected_line = None;
    }

    /// Drop the preview when its entry is no longer in the store. The
    /// preview is tied to a specific entry, so once that entry is gone -
    /// deleted, moved away, or removed outside mujo - keeping its decrypted
    /// contents on screen (and the mode pill reading "Preview") is a lie.
    /// Enforced after every entry reload rather than at each removal site,
    /// so a path that removes entries without remembering the preview still
    /// cannot leave it stale.
    fn reconcile_preview_with_entries(&mut self) {
        let Some(previewed) = self.current_entry_path.clone() else {
            return;
        };
        let still_present = self.entries.iter().any(|e| {
            !e.is_dir
                && e.path
                    .strip_prefix(&self.store_path)
                    .unwrap_or(&e.path)
                    .to_string_lossy()
                    .strip_suffix(".gpg")
                    .map(|rel| rel == previewed)
                    .unwrap_or(false)
        });
        if !still_present {
            self.clear_preview();
        }
    }

    fn normalize_gpg(path: &Path) -> String {
        let s = path.to_string_lossy();
        s.strip_suffix(".gpg").unwrap_or(&s).to_string()
    }

    /// Select the entry whose path matches `path` in the current
    /// filtered_entries list, falling back to the first entry when it is
    /// not present (e.g. it was deleted while filtered). Adjusts
    /// scroll_offset so the selection is not above the viewport; the
    /// bottom edge is clamped by the render-time scrolling.
    pub fn select_entry_by_path(&mut self, path: &Path) {
        // Match on entry.path (the full store path), never display_name.
        // 1. Exact equality first.
        let mut matched = self
            .filtered_entries
            .iter()
            .position(|&idx| self.entries[idx].path == path);

        // 2. Normalized comparison: ignores a trailing ".gpg" suffix, which
        //    differs between captured paths and entry paths.
        if matched.is_none() {
            let norm = Self::normalize_gpg(path);
            matched = self
                .filtered_entries
                .iter()
                .position(|&idx| Self::normalize_gpg(&self.entries[idx].path) == norm);
        }

        // 3. Canonicalized comparison: handles symlinked store paths or
        //    differing prefixes (e.g. /home/me vs /home/me/).
        if matched.is_none() {
            if let Ok(canon) = std::fs::canonicalize(path) {
                matched = self.filtered_entries.iter().position(|&idx| {
                    std::fs::canonicalize(&self.entries[idx].path)
                        .map(|c| c == canon)
                        .unwrap_or(false)
                });
            }
        }

        // 4. Last resort: match on the file name alone.
        if matched.is_none() {
            if let Some(name) = path.file_name() {
                matched = self
                    .filtered_entries
                    .iter()
                    .position(|&idx| self.entries[idx].path.file_name() == Some(name));
            }
        }

        self.selected = matched.unwrap_or(0);
        // Keep the restored selection on-screen: never above the viewport
        // top (the bottom edge is clamped by the render-time scrolling).
        if self.selected < self.scroll_offset {
            self.scroll_offset = self.selected;
        }
    }

    pub fn reload_entries(&mut self) -> Result<()> {
        let expanded_states: std::collections::HashMap<PathBuf, bool> = self
            .entries
            .iter()
            .filter(|e| e.is_dir)
            .map(|e| (e.path.clone(), e.expanded))
            .collect();

        self.load_entries()?;

        for entry in &mut self.entries {
            if entry.is_dir {
                if let Some(&expanded) = expanded_states.get(&entry.path) {
                    entry.expanded = expanded;
                }
            }
        }

        self.rebuild_filtered();
        // The reload may have dropped the previewed entry (removed here or
        // outside mujo); drop the preview rather than show a ghost.
        self.reconcile_preview_with_entries();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testenv::EnvGuard;
    use std::process::Command;

    fn temp_app(tui_active: bool) -> App {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let home = dir.path().to_str().unwrap().to_string();
        let _env = EnvGuard::set(&[
            ("PASSWORD_STORE_DIR", Some(home.as_str())),
            ("HOME", Some(home.as_str())),
            ("XDG_CONFIG_HOME", None),
        ]);
        let mut app = App::new().expect("app");
        app.tui_active = tui_active;
        app
    }

    /// A store in a real git repo with a committed baseline. Holds the
    /// TempDir and the EnvGuard so both outlive the test body: dropping the
    /// guard early would release the env lock mid-test, and dropping the
    /// dir would delete the store out from under the assertions.
    struct GitStore {
        app: App,
        _env: EnvGuard,
        _dir: tempfile::TempDir,
    }

    fn git_store_app() -> GitStore {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let home = dir.path().to_str().unwrap().to_string();
        let env = EnvGuard::set(&[
            ("PASSWORD_STORE_DIR", Some(home.as_str())),
            ("HOME", Some(home.as_str())),
            ("XDG_CONFIG_HOME", None),
        ]);
        let mut app = App::new().expect("app");
        app.tui_active = false;
        let store = app.store_path.clone();
        let run = |args: &[&str]| {
            let out = Command::new("git")
                .args(args)
                .current_dir(&store)
                .output()
                .expect("git");
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
        };
        run(&["init"]);
        run(&["config", "user.name", "Test"]);
        run(&["config", "user.email", "test@example.com"]);
        run(&["commit", "--allow-empty", "-m", "Initial commit"]);
        GitStore {
            app,
            _env: env,
            _dir: dir,
        }
    }

    fn commit_count(app: &App) -> usize {
        let out = Command::new("git")
            .args(["rev-list", "--count", "HEAD"])
            .current_dir(&app.store_path)
            .output()
            .expect("git");
        String::from_utf8_lossy(&out.stdout).trim().parse().unwrap()
    }

    fn tracked_files(app: &App) -> String {
        let out = Command::new("git")
            .args(["ls-files"])
            .current_dir(&app.store_path)
            .output()
            .expect("git");
        String::from_utf8_lossy(&out.stdout).to_string()
    }

    #[test]
    fn folder_move_of_empty_folder_gets_committed() {
        // The bug this guards: an empty folder has no trackable content, so
        // pass mv renames it on disk and commits nothing - the move was
        // invisible in the git pane and absent from a push.
        let mut store = git_store_app();
        std::fs::create_dir_all(store.app.store_path.join("emptyfolder")).unwrap();
        // Untracked and empty, as a folder left behind by removing its last
        // entry (or created before the store was a repo) would be.
        let before = commit_count(&store.app);

        // pass mv has already renamed the directory by the time the helper
        // runs, so simulate that rename before calling it.
        std::fs::rename(
            store.app.store_path.join("emptyfolder"),
            store.app.store_path.join("renamedfolder"),
        )
        .unwrap();

        store
            .app
            .commit_folder_move_if_untracked("emptyfolder", "renamedfolder")
            .expect("commit");

        assert_eq!(
            commit_count(&store.app),
            before + 1,
            "the folder move must be recorded as a commit"
        );
        assert!(
            tracked_files(&store.app).contains("renamedfolder/.gitkeep"),
            "the empty folder needs a .gitkeep to be trackable: {}",
            tracked_files(&store.app)
        );
    }

    #[test]
    fn folder_move_with_tracked_content_is_not_recommitted() {
        // pass mv already commits a folder holding tracked files; the
        // helper must not add a second commit on top.
        let mut store = git_store_app();
        std::fs::create_dir_all(store.app.store_path.join("fullfolder")).unwrap();
        std::fs::write(store.app.store_path.join("fullfolder/entry.gpg"), "x").unwrap();
        let out = Command::new("git")
            .args(["add", "-A"])
            .current_dir(&store.app.store_path)
            .output()
            .expect("git");
        assert!(out.status.success());
        let out = Command::new("git")
            .args(["commit", "-m", "baseline"])
            .current_dir(&store.app.store_path)
            .output()
            .expect("git");
        assert!(out.status.success());
        let before = commit_count(&store.app);

        store
            .app
            .commit_folder_move_if_untracked("fullfolder", "fullfolder")
            .expect("commit");

        assert_eq!(
            commit_count(&store.app),
            before,
            "an already-committed folder must not get a second commit"
        );
    }

    #[test]
    fn folder_move_commit_is_skipped_without_git() {
        // No repo: the helper must be a silent no-op, not an error.
        let mut app = temp_app(false);
        std::fs::create_dir_all(app.store_path.join("plain")).unwrap();

        app.commit_folder_move_if_untracked("plain", "plain")
            .expect("no-op without git");
    }

    #[test]
    fn folder_move_commit_ignores_a_missing_destination() {
        // A path that is not a directory (or does not exist) must not be
        // seeded with a .gitkeep.
        let mut store = git_store_app();
        let before = commit_count(&store.app);

        store
            .app
            .commit_folder_move_if_untracked("gone", "gone")
            .expect("no-op for a missing dir");

        assert_eq!(commit_count(&store.app), before);
        assert!(!store.app.store_path.join("gone/.gitkeep").exists());
    }

    #[test]
    fn create_folder_seeds_gitkeep() {
        let mut app = temp_app(false);
        app.create_folder("work").expect("create folder");
        assert!(app.store_path.join("work").join(".gitkeep").is_file());
    }

    /// Creating a folder in a git-tracked store must COMMIT, not just
    /// stage: a push sends only commits and the ahead count is derived
    /// from commits. Uses a real repo with a bare remote as upstream so
    /// the ahead count is observable.
    #[test]
    fn create_folder_commits_and_increments_ahead() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let home = dir.path().to_str().unwrap().to_string();
        let _env = EnvGuard::set(&[
            ("PASSWORD_STORE_DIR", Some(home.as_str())),
            ("HOME", Some(home.as_str())),
            ("XDG_CONFIG_HOME", None),
        ]);
        let mut app = App::new().expect("app");
        app.tui_active = false;

        let run = |args: &[&str]| {
            let out = Command::new("git")
                .args(args)
                .current_dir(&app.store_path)
                .output()
                .expect("git");
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
        };

        // Repo with an identity and a bare remote as tracked upstream.
        run(&["init"]);
        run(&["config", "user.name", "Test"]);
        run(&["config", "user.email", "test@example.com"]);
        run(&["commit", "--allow-empty", "-m", "Initial commit"]);
        let bare = tempfile::TempDir::new().expect("bare tempdir");
        let bare_path = bare.path().to_str().unwrap().to_string();
        run(&["init", "--bare", &bare_path]);
        run(&["remote", "add", "origin", &bare_path]);
        run(&["push", "-u", "origin", "HEAD"]);

        app.refresh_git_info();
        assert_eq!(app.git_ahead, 0, "upstream must start in sync");

        app.create_folder("work").expect("create folder");

        let subject = Command::new("git")
            .args(["log", "-1", "--format=%s"])
            .current_dir(&app.store_path)
            .output()
            .expect("git log");
        assert_eq!(
            String::from_utf8_lossy(&subject.stdout).trim(),
            "Add folder work to store."
        );

        app.refresh_git_info();
        assert_eq!(app.git_ahead, 1, "folder commit must count as ahead");
    }

    /// Deleting the previewed entry must drop the preview: otherwise the
    /// pane keeps rendering decrypted contents for an entry that no longer
    /// exists, and the mode pill keeps reading "Preview". Enforced by the
    /// reload, so it also covers an entry removed outside mujo (the 5s
    /// poll), and deleting the folder that contained the previewed entry.
    #[test]
    fn reload_drops_the_preview_of_a_removed_entry() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let home = dir.path().to_str().unwrap().to_string();
        let _env = EnvGuard::set(&[
            ("PASSWORD_STORE_DIR", Some(home.as_str())),
            ("HOME", Some(home.as_str())),
            ("XDG_CONFIG_HOME", None),
        ]);
        let mut app = App::new().expect("app");

        let write_entry = |app: &App, rel: &str| {
            let path = app.store_path.join(format!("{}.gpg", rel));
            std::fs::create_dir_all(path.parent().unwrap()).expect("entry dir");
            std::fs::write(path, "not a real gpg file").expect("write entry");
        };

        write_entry(&app, "work/github");
        write_entry(&app, "personal/bank");
        app.load_entries().expect("load entries");
        app.rebuild_filtered();

        // Previewing one entry, then removing a DIFFERENT one, keeps it.
        app.current_content = Some(DecryptedContent::parse("secret\nuser: a"));
        app.current_entry_path = Some("work/github".to_string());
        std::fs::remove_file(app.store_path.join("personal/bank.gpg")).expect("remove other");
        app.reload_entries().expect("reload");
        assert!(
            app.current_content.is_some(),
            "removing an unrelated entry must not clear the preview"
        );

        // Removing the previewed entry itself drops the preview - here the
        // removal happens outside mujo, exactly as the 5s poll sees it.
        std::fs::remove_file(app.store_path.join("work/github.gpg")).expect("remove previewed");
        app.reload_entries().expect("reload");
        assert!(
            app.current_content.is_none(),
            "the previewed entry being gone must clear the preview"
        );
        assert!(app.current_entry_path.is_none());

        // Deleting the folder that contained the previewed entry clears it.
        write_entry(&app, "work/nested/github");
        app.load_entries().expect("load entries");
        app.rebuild_filtered();
        app.current_content = Some(DecryptedContent::parse("secret\nuser: a"));
        app.current_entry_path = Some("work/nested/github".to_string());
        std::fs::remove_dir_all(app.store_path.join("work")).expect("remove folder");
        app.reload_entries().expect("reload");
        assert!(
            app.current_content.is_none(),
            "deleting the containing folder must clear the preview"
        );
    }

    /// A user-initiated decrypt (Enter/reveal/edit load) hands the
    /// terminal over for pass show's gpg/pinentry child; the preview
    /// refresh (interactive=false) must not. The store points at a temp
    /// directory, so the spawned `pass show` fails fast on the bogus
    /// file without ever reaching a real entry.
    #[test]
    fn interactive_show_sets_handover_flag_but_preview_does_not() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let home = dir.path().to_str().unwrap().to_string();
        let _env = EnvGuard::set(&[
            ("PASSWORD_STORE_DIR", Some(home.as_str())),
            ("HOME", Some(home.as_str())),
            ("XDG_CONFIG_HOME", None),
        ]);
        let mut app = App::new().expect("app");
        app.tui_active = true;
        std::fs::write(app.store_path.join("a.gpg"), "not a real gpg file").expect("write entry");
        app.load_entries().expect("load entries");
        app.rebuild_filtered();

        let _ = app.decrypt_current_entry(true);
        assert!(app.needs_clear);

        app.needs_clear = false;
        let _ = app.decrypt_current_entry(false);
        assert!(!app.needs_clear);
    }
}
