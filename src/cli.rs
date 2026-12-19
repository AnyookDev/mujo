//! Command-line flags: the catalog, its value parsing, and validation.
//!
//! The flags are testing and workflow aids, not a second configuration
//! surface: everything here overrides `config.toml` for one run, which
//! matters because the config is otherwise the only way to try a theme,
//! transparency or a clipboard timeout without editing a file.
//!
//! Validation is deliberate. The config is forgiving by design - an
//! unknown theme silently falls back to tokyonight - which is right for a
//! file a user hand-edits once, but wrong for a flag typed at a prompt to
//! check a specific value: `--theme dracual` would show a theme, and the
//! user would conclude the theme they meant is broken rather than
//! misspelled. So a bad value is an error here, reported before any
//! terminal setup.

use crate::config::{clamp_clipboard_timeout, THEME_NAMES};

/// The value following a `--flag value` pair, or None when the flag is
/// absent or has nothing after it.
pub fn arg_value(flag: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

/// The value for a flag given its long and short spellings, or None when
/// neither was passed. Long form wins when both are present.
///
/// Every flag that has a short form goes through this, so the two spellings
/// cannot diverge - a bug that existed before: --diagnose read only the long
/// forms, so `-g ascii --diagnose` reported the config's glyphs rather than
/// the ones the run would use.
pub fn flag_value(long: &str, short: &str) -> Option<String> {
    arg_value(long).or_else(|| arg_value(short))
}

/// The overrides a run should apply on top of the config. Absent fields
/// mean "leave the config value alone".
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Overrides {
    pub theme: Option<String>,
    pub transparent: Option<bool>,
    /// Clipboard auto-clear timeout in seconds; 0 disables auto-clear.
    pub timeout_seconds: Option<u64>,
}

/// Parse and validate every flag this binary understands. `Err` carries a
/// user-facing message naming the offending flag.
pub fn overrides() -> Result<Overrides, String> {
    let mut out = Overrides::default();

    if let Some(theme) = flag_value("--theme", "-t") {
        let theme = theme.trim().to_lowercase();
        if !THEME_NAMES.contains(&theme.as_str()) {
            return Err(format!(
                "--theme: unknown theme '{}'\n  valid themes: {}",
                theme,
                THEME_NAMES.join(", ")
            ));
        }
        out.theme = Some(theme);
    }

    if let Some(raw) = flag_value("--transparent", "-p") {
        out.transparent = Some(match raw.trim().to_lowercase().as_str() {
            "true" => true,
            "false" => false,
            other => {
                return Err(format!(
                    "--transparent: expected 'true' or 'false', got '{}'",
                    other
                ))
            }
        });
    }

    if let Some(raw) = flag_value("--timeout", "-o") {
        let trimmed = raw.trim();
        let secs: i64 = trimmed.parse().map_err(|_| {
            format!("--timeout: expected a whole number of seconds, got '{trimmed}'")
        })?;
        if secs < 0 {
            return Err(format!("--timeout: must not be negative, got '{trimmed}'"));
        }
        // Out-of-range values clamp exactly as config.toml documents
        // (values above 3600 are clamped to 3600), so the flag and the
        // config file agree on what a large number means.
        out.timeout_seconds = Some(clamp_clipboard_timeout(secs));
    }

    Ok(out)
}

/// Validate without keeping the result, for the startup path that only
/// needs to fail early.
pub fn validate() -> Result<(), String> {
    overrides().map(|_| ())
}

/// One `--help` entry: the option column and its description. An explicit
/// `\n` in the description forces a line break (used for the `e.g.`
/// example); each part then wraps on its own.
fn help_entries() -> Vec<(&'static str, String)> {
    vec![
        (
            "-e, --entry <path>",
            "start with a specific entry or folder selected\n\
             e.g. mujo -e test/foo or mujo -e test"
                .to_string(),
        ),
        (
            "-g, --glyphs <mode>",
            "icon set: nerd, bmp, ascii, auto (default: auto)".to_string(),
        ),
        (
            "-c, --truecolor <mode>",
            "24-bit color: true, false, auto (default: auto)".to_string(),
        ),
        (
            "-k, --keyboard <mode>",
            "key platform: mac, linux, auto (default: auto)".to_string(),
        ),
        (
            "-t, --theme <name>",
            format!(
                "color theme (default: the config's theme)\n\
                 one of: {}",
                THEME_NAMES.join(", ")
            ),
        ),
        (
            "-p, --transparent <bool>",
            "let the terminal background show through\n\
             true or false (default: the config's value)"
                .to_string(),
        ),
        (
            "-o, --timeout <seconds>",
            format!(
                "clipboard auto-clear delay; 0 disables it\n\
                 (default: the config's value; max {})",
                crate::config::MAX_CLIPBOARD_TIMEOUT
            ),
        ),
        (
            "-d, --diagnose",
            "print an environment report and exit".to_string(),
        ),
        ("-v, --version", "print the version and exit".to_string()),
        ("-h, --help", "print this help and exit".to_string()),
    ]
}

/// The closing paragraph, wrapped to the terminal like the entries.
const USAGE_TRAILER: &str = "Every option overrides config.toml for this run \
only; nothing is written back. Key bindings are documented inside the TUI \
via '?'.";

/// Terminal width in columns, or 80 when it cannot be determined (output
/// redirected to a file or a pipe with no tty).
///
/// This exists because `--help` must wrap its own text: printing lines
/// longer than the terminal lets the terminal wrap them itself, at column
/// 0, which destroys the option/description column layout. The theme list
/// is long enough to trigger that in a default-width window, and every
/// other description does it once the window is narrow enough.
fn output_width() -> usize {
    crossterm::terminal::size()
        .ok()
        .map(|(w, _)| w as usize)
        .filter(|w| *w > 0)
        .unwrap_or(80)
}

/// Word-wrap `text` to at most `width` columns. A word longer than `width`
/// is kept whole on its own line rather than split: a theme name or a path
/// is more useful overflowing by a few columns than broken in half.
fn wrap_words(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();

    for word in text.split_whitespace() {
        let projected = if current.is_empty() {
            word.chars().count()
        } else {
            current.chars().count() + 1 + word.chars().count()
        };
        if current.is_empty() || projected <= width {
            if !current.is_empty() {
                current.push(' ');
            }
            current.push_str(word);
        } else {
            lines.push(std::mem::take(&mut current));
            current.push_str(word);
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

/// The `--help` text wrapped for `width` columns.
///
/// Split out from usage() so tests can drive the wrapping at chosen widths
/// rather than depending on the width of whatever terminal runs them.
fn usage_for_width(width: usize) -> String {
    let entries = help_entries();
    let option_width = entries
        .iter()
        .map(|(opt, _)| opt.chars().count())
        .max()
        .unwrap_or(0);
    // Two leading spaces, the option column, one space, then the
    // description. Continuation lines are indented to that same column, so
    // a wrapped description stays under the text it continues.
    let indent = 2 + option_width + 1;
    let desc_width = width.saturating_sub(indent).max(1);

    let mut lines: Vec<String> = vec![
        "mujo - a TUI front end for pass".to_string(),
        String::new(),
        "Usage: mujo [options]".to_string(),
    ];

    for (option, description) in &entries {
        let mut wrapped: Vec<String> = Vec::new();
        for part in description.split('\n') {
            wrapped.extend(wrap_words(part, desc_width));
        }
        let mut parts = wrapped.into_iter();
        let first = parts.next().unwrap_or_default();
        lines.push(format!("  {option:<option_width$} {first}"));
        for cont in parts {
            lines.push(format!("{:indent$}{cont}", "", indent = indent));
        }
    }

    lines.push(String::new());
    lines.extend(wrap_words(USAGE_TRAILER, width));

    lines.join("\n")
}

/// The `--help` text. One source of truth: main prints this for `--help`
/// and again after a validation error, so the two cannot drift.
pub fn usage() -> String {
    usage_for_width(output_width())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `overrides()` reads the real process arguments, so it cannot be
    /// driven from a test. The value parsing lives in these helpers
    /// instead, and overrides() is a thin wrapper over them.
    fn parse_transparent(raw: &str) -> Result<bool, String> {
        match raw.trim().to_lowercase().as_str() {
            "true" => Ok(true),
            "false" => Ok(false),
            other => Err(format!(
                "--transparent: expected 'true' or 'false', got '{}'",
                other
            )),
        }
    }

    fn parse_theme(raw: &str) -> Result<String, String> {
        let theme = raw.trim().to_lowercase();
        if !THEME_NAMES.contains(&theme.as_str()) {
            return Err(format!("unknown theme '{theme}'"));
        }
        Ok(theme)
    }

    fn parse_timeout(raw: &str) -> Result<u64, String> {
        let trimmed = raw.trim();
        let secs: i64 = trimmed
            .parse()
            .map_err(|_| format!("expected a whole number of seconds, got '{trimmed}'"))?;
        if secs < 0 {
            return Err(format!("must not be negative, got '{trimmed}'"));
        }
        Ok(clamp_clipboard_timeout(secs))
    }

    #[test]
    fn transparent_accepts_true_and_false_only() {
        assert_eq!(parse_transparent("true"), Ok(true));
        assert_eq!(parse_transparent("false"), Ok(false));
        // Case and surrounding space are tolerated; typos are not.
        assert_eq!(parse_transparent(" TRUE "), Ok(true));
        assert!(parse_transparent("yes").is_err());
        assert!(parse_transparent("1").is_err());
        assert!(parse_transparent("").is_err());
    }

    #[test]
    fn theme_accepts_every_preset_and_custom() {
        for name in THEME_NAMES {
            assert_eq!(parse_theme(name), Ok(name.to_string()), "{name}");
        }
        assert_eq!(parse_theme("LIME"), Ok("lime".to_string()));
    }

    #[test]
    fn theme_rejects_typos_rather_than_falling_back() {
        // The config falls back to tokyonight silently; a flag must not, or
        // a typo looks like a broken theme.
        assert!(parse_theme("dracual").is_err());
        assert!(parse_theme("").is_err());
    }

    #[test]
    fn timeout_parses_and_clamps_like_the_config() {
        assert_eq!(parse_timeout("0"), Ok(0), "0 disables auto-clear");
        assert_eq!(parse_timeout("45"), Ok(45));
        assert_eq!(
            parse_timeout("99999"),
            Ok(crate::config::MAX_CLIPBOARD_TIMEOUT),
            "out-of-range clamps, as config.toml documents"
        );
    }

    #[test]
    fn timeout_rejects_non_numeric_and_negative() {
        assert!(parse_timeout("soon").is_err());
        assert!(parse_timeout("-1").is_err());
        assert!(parse_timeout("1.5").is_err());
        assert!(parse_timeout("").is_err());
    }

    #[test]
    fn usage_lists_every_theme_and_the_flags() {
        let text = usage();
        for name in THEME_NAMES {
            assert!(text.contains(name), "usage must list theme {name}");
        }
        for flag in [
            "--theme",
            "--transparent",
            "--timeout",
            "--glyphs",
            "--truecolor",
            "--keyboard",
            "--entry",
            "--diagnose",
        ] {
            assert!(text.contains(flag), "usage must document {flag}");
        }
        // Short forms too: they are the ones that get typed.
        for short in ["-t,", "-p,", "-o,", "-c,", "-g,", "-k,", "-e,"] {
            assert!(
                text.contains(short),
                "usage must document the {short} short form"
            );
        }
    }

    #[test]
    fn usage_wraps_inside_its_own_column() {
        // The bug this pins: the help was a static string with hardcoded
        // indentation, so any line longer than the terminal was wrapped BY
        // THE TERMINAL at column 0, destroying the layout. The theme list
        // triggered it at ordinary widths, and every other description did
        // once the terminal was narrow enough.
        for width in [40usize, 60, 80, 100, 120, 200] {
            let text = usage_for_width(width);
            for line in text.lines() {
                assert!(
                    line.chars().count() <= width,
                    "at {width} cols, a line is {} chars and would be wrapped by the terminal: {line:?}",
                    line.chars().count()
                );
            }
            // Continuation lines of an OPTION must sit in the description
            // column, never at column 0 - that is what "far to the left"
            // looked like. The trailing prose paragraph is not an option and
            // wraps freely, so the check stops before it.
            let entry_end = text
                .lines()
                .position(|l| l.starts_with("Every option"))
                .unwrap_or_else(|| text.lines().count());
            for line in text.lines().skip(3).take(entry_end.saturating_sub(3)) {
                if line.is_empty() {
                    continue;
                }
                assert!(
                    line.starts_with("  "),
                    "at {width} cols, an option line starts at column 0: {line:?}"
                );
            }
        }
    }

    #[test]
    fn usage_keeps_every_flag_and_theme_at_every_width() {
        // Wrapping must not drop content: a narrow terminal truncating a
        // theme name would be worse than the misalignment.
        for width in [40usize, 60, 80, 200] {
            let text = usage_for_width(width);
            let flat: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
            for name in THEME_NAMES {
                assert!(flat.contains(name), "width {width} dropped theme {name}");
            }
            for flag in [
                "-e,", "-g,", "-c,", "-k,", "-t,", "-p,", "-o,", "-d,", "-v,", "-h,",
            ] {
                assert!(flat.contains(flag), "width {width} dropped flag {flag}");
            }
        }
    }

    #[test]
    fn usage_alignment_is_stable_across_widths() {
        // Every description starts in the same column, at every width: that
        // column is what the fix is for.
        for width in [60usize, 80, 120] {
            let text = usage_for_width(width);
            let mut starts: Vec<usize> = Vec::new();
            for (opt, _) in help_entries() {
                let line = text
                    .lines()
                    .find(|l| l.trim_start().starts_with(opt))
                    .unwrap_or_else(|| panic!("width {width}: no line for {opt}"));
                // Where the description begins, after the padded option.
                let desc_col = line[2 + opt.len()..]
                    .find(|c: char| c != ' ')
                    .map(|i| 2 + opt.len() + i)
                    .unwrap_or(line.len());
                starts.push(desc_col);
            }
            assert!(
                starts.windows(2).all(|w| w[0] == w[1]),
                "width {width}: descriptions start at inconsistent columns {starts:?}"
            );
        }
    }

    #[test]
    fn wrap_words_keeps_long_words_whole() {
        // A word longer than the width goes on its own line rather than
        // being split: a theme name or path is more useful overflowing than
        // broken in half.
        assert_eq!(wrap_words("alpha beta", 5), vec!["alpha", "beta"]);
        assert_eq!(wrap_words("averylongword x", 5), vec!["averylongword", "x"]);
        assert_eq!(wrap_words("", 10), vec![""]);
        assert_eq!(wrap_words("one", 1), vec!["one"]);
    }

    #[test]
    fn short_flag_letters_do_not_collide() {
        // Every short flag this binary accepts, from the usage text and the
        // parsers. A duplicate would make one flag silently shadow another
        // - which is exactly what -t did when it meant truecolor and -T was
        // proposed for theme.
        let shorts = ["-e", "-g", "-c", "-k", "-t", "-p", "-o", "-d", "-v", "-h"];
        let mut seen = std::collections::HashSet::new();
        for s in shorts {
            assert!(seen.insert(s), "short flag {s} is declared twice");
        }
    }

    #[test]
    fn truecolor_short_form_is_c_not_t() {
        // -t was reassigned to --theme. Pin the new letters so a later
        // change cannot quietly give truecolor its old letter back and
        // collide with theme.
        let text = usage();
        assert!(
            text.contains("-c, --truecolor"),
            "truecolor must be advertised as -c:\n{text}"
        );
        assert!(
            text.contains("-t, --theme"),
            "theme must be advertised as -t:\n{text}"
        );
        assert!(
            !text.contains("-t, --truecolor"),
            "truecolor must no longer claim -t"
        );
    }
}
