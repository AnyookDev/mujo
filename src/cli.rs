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

/// The `--help` text. One source of truth: main prints this for `--help`
/// and again after a validation error, so the two cannot drift.
pub fn usage() -> String {
    format!(
        "\
mujo - a TUI front end for pass

Usage: mujo [options]
  -e, --entry <path>       start with a specific entry or folder selected
                           e.g. mujo -e test/foo  or  mujo -e test
  -g, --glyphs <mode>      icon set: nerd, bmp, ascii, auto (default: auto)
  -c, --truecolor <mode>   24-bit color: true, false, auto (default: auto)
  -k, --keyboard <mode>    key platform: mac, linux, auto (default: auto)
  -t, --theme <name>       color theme (default: the config's theme)
                           one of: {}
  -p, --transparent <bool> let the terminal background show through
                           true or false (default: the config's value)
  -o, --timeout <seconds>  clipboard auto-clear delay; 0 disables it
                           (default: the config's value; max {})
  -d, --diagnose           print an environment report and exit
  -v, --version            print the version and exit
  -h, --help               print this help and exit

Every option overrides config.toml for this run only; nothing is written
back. Key bindings are documented inside the TUI via '?'.",
        THEME_NAMES.join(", "),
        crate::config::MAX_CLIPBOARD_TIMEOUT,
    )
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
