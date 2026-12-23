# mujo

![mujo](assets/screenshot.png)

A terminal UI for `pass`. Password tree navigation, entry preview, decrypted
editing, quick copy-paste of passwords, usernames and TOTP codes, password QR
code generation, and git for backup and versioning of your password store.

## Quick start

mujo is a front end for `pass`, so it needs `pass`, GPG and a store to work with.

**1. Prerequisites**

    # Debian / Ubuntu
    sudo apt install pass gnupg

    # macOS
    brew install pass gnupg pinentry

Other distributions: see [Requirements](#requirements).

**2. A GPG key**

    gpg --full-generate-key                       # skip if you already have one
    gpg --list-secret-keys --keyid-format long    # note the key id

**3. mujo itself** — download the release binary for your platform:

    # Linux (x86_64)
    mkdir -p ~/.local/bin
    curl -fL -o mujo \
      https://github.com/AnyookDev/mujo/releases/latest/download/mujo-linux-x86_64
    install -m755 mujo ~/.local/bin/

    # macOS (universal: Intel + Apple silicon)
    mkdir -p ~/.local/bin
    curl -fL -o mujo \
      https://github.com/AnyookDev/mujo/releases/latest/download/mujo-macos-universal
    install -m755 mujo ~/.local/bin/

On Linux `~/.local/bin` is normally on `PATH` already. macOS does not put it
there, so add it once:

    # ~/.zshrc (or ~/.bash_profile if you use bash)
    export PATH="$HOME/.local/bin:$PATH"

    # ~/.config/fish/config.fish
    fish_add_path ~/.local/bin

To build from source instead, see [Build](#build).

**4. Run it**

    mujo

If you already have a store at `~/.password-store` (or `$PASSWORD_STORE_DIR` if
your shell sets it), mujo opens it. Otherwise, mujo offers to create the store,
prompts you for your key id from step 2 above, and then runs `pass init` to
initialize the store for you.

## Requirements

`pass` and `gpg`, plus a **pinentry** so gpg can prompt for your passphrase. You
also need a GPG key and an initialized store (`pass init <key-id>`), and `git` if
you want the git features.

| Platform | Install |
| --- | --- |
| Debian / Ubuntu | `sudo apt install pass gnupg` |
| Fedora / RHEL | `sudo dnf install pass gnupg2` |
| Arch | `sudo pacman -S pass gnupg` |
| macOS | `brew install pass gnupg pinentry` |

`mujo --diagnose` prints what it can see about all of the above.

**On a desktop** this is all you need. The pinentry your distribution installs
is fine — a graphical one opens a window for your passphrase.

**Over SSH, or on any headless machine**, you need a terminal-based pinentry.
A graphical one opens its window on the remote machine's own screen, where you
can't see it, and on Debian/Ubuntu the `pinentry` default is exactly that.

    sudo apt install pinentry-curses
    printf 'pinentry-program /usr/bin/pinentry-curses\n' >> ~/.gnupg/gpg-agent.conf
    gpgconf --kill gpg-agent

It draws its own box on the terminal, so you will see the interface replaced
while it prompts, and a brief flash of your shell as it exits.

If no pinentry is configured at all, gpg hangs with no prompt anywhere.

mujo uses whatever pinentry gpg-agent is configured with. A terminal one
(curses/tty) draws inside the terminal — mujo sets `GPG_TTY` for gpg-invoking
children when the environment has none, so it works even without `GPG_TTY`
exported in the shell. A graphical one opens a window; on macOS `pinentry-mac`
needs a GUI session, so over ssh the window appears on the remote desktop.
`mujo --diagnose` reports which pinentry is effective.

**Copying over SSH** sends the text as an OSC 52 escape, so it lands on the
clipboard of the machine you're sitting at. Most terminals accept this by
default. Inside tmux, two settings are needed in `~/.tmux.conf`:

    set -g set-clipboard on
    set -g focus-events on

`set-clipboard on` tells tmux to forward clipboard writes from panes to your
terminal; the default `external` does not. `focus-events on` lets mujo detect
when you switch back to it and re-send any clipboard clear that fired while you
were away (without it, the auto-clear only works while mujo is focused).
Reload with `tmux source-file ~/.tmux.conf` and then detach and reattach for
`focus-events` to take effect.

**Clipboard auto-clear over SSH is best effort, and depends on your terminal.**
When the timeout fires, mujo sends an OSC 52 overwrite (a single space) to your
terminal. mujo cannot confirm that the terminal applied it. Results were the same
with a Linux and a macOS mujo host, and with and without tmux (`set-clipboard on`
and `focus-events on`):

| Terminal | Copy works | Unfocused, past timeout | After refocusing mujo |
| --- | --- | --- | --- |
| alacritty | yes | copy still pasteable | becomes a space |
| cosmic-term | yes | copy still pasteable | becomes a space |
| foot | yes | copy still pasteable | becomes a space |
| iterm2 | yes, once enabled | copy cleared | becomes a space |
| kitty | yes | copy cleared | becomes a space |
| gnome-terminal (Linux host only) | no | clipboard unchanged | clipboard unchanged |
| konsole | no | clipboard unchanged | clipboard unchanged |
| Terminal.app | no | clipboard unchanged | clipboard unchanged |
| xterm | no | clipboard unchanged | clipboard unchanged |

iTerm2 ignores the escape until *Settings → General → Selection → Applications
in terminal may access clipboard* is enabled, and fails silently until then.

Where copy does not work, the terminal ignores OSC 52 clipboard writes. mujo has
no way to detect this, so it still reports "sent to terminal clipboard". Use
alacritty, cosmic-term, foot, iTerm2 or kitty for SSH sessions that need copy.

If mujo is unfocused when the timer fires, it re-sends the overwrite when you
return. To limit exposure, copy only when you are about to paste, and do not rely
on the auto-clear while mujo is in the background.

Also export a tty for gpg. mujo does this for its own children, so mujo works
without it — it matters for `pass` and `gpg` run straight from the shell, where
stdin is often a pipe and a terminal pinentry then has no tty to draw on.

    # ~/.config/fish/config.fish
    set -x GPG_TTY (tty)

    # ~/.bashrc or ~/.zshrc
    export GPG_TTY=$(tty)

### Fonts

mujo's markers are plain Unicode by default — half blocks and box drawing —
which every terminal renders with no setup. If you would rather have rounded
icons for folders, mode indicators, and the selector field, install a Nerd Font
and select it in your terminal's own settings:

    # macOS
    brew install --cask font-jetbrains-mono-nerd-font

    # Arch
    sudo pacman -S ttf-jetbrains-mono-nerd

    # Debian / Ubuntu / Fedora — download from https://www.nerdfonts.com,
    # unpack into ~/.local/share/fonts, then
    fc-cache -f

That is usually all of it. The default `glyphs = "auto"` scans the installed
fonts and switches to the icon set when it finds one — `mujo --diagnose` prints
that scan as `nerd fonts`, so you can see what it saw. To pin the choice instead,
uncomment the `glyphs` line in `config.toml` and set it to `nerd`:

    glyphs = "nerd"

The tiers are `nerd` (icons), `bmp` (half blocks, the fallback) and `ascii`
(literal `[`/`]`, for CJK locales). `auto` resolves to `ascii` on a CJK locale
and to `bmp` over SSH — where the font scan looks at the remote machine's fonts,
not your laptop's. If your local terminal is the one with the font, set
`glyphs = "nerd"` on the remote.

Installing the font without selecting it in the terminal gives you tofu boxes
where the icons should be.

**With a smartcard or YubiKey**, nothing extra is needed on the machine holding
the card. If you work over SSH from elsewhere, forward the agent's extra socket
and the remote needs no pinentry and no `scdaemon`:

    # ~/.ssh/config
    Host remotebox
      RemoteForward /run/user/1000/gnupg/S.gpg-agent /run/user/1000/gnupg/S.gpg-agent.extra
      StreamLocalBindUnlink yes

Match the uid in both paths, and keep `StreamLocalBindUnlink yes` — without it
sshd will not bind over the remote's own agent socket.

## Install

### Release binaries

A universal macOS binary and a Linux x86_64 binary are attached to each
[release](https://github.com/AnyookDev/mujo/releases). Both are static with
respect to Rust, so they need nothing beyond the runtime requirements above.

Download yours — `-f` makes curl fail on an HTTP error instead of saving the
error page, so a renamed or mistyped asset stops here rather than installing a
text file:

    # Linux
    curl -fL -O \
      https://github.com/AnyookDev/mujo/releases/latest/download/mujo-linux-x86_64

    # macOS
    curl -fL -O \
      https://github.com/AnyookDev/mujo/releases/latest/download/mujo-macos-universal

Verify before installing — the `.sha256` files are published alongside:

    curl -fLO \
      https://github.com/AnyookDev/mujo/releases/latest/download/mujo-linux-x86_64.sha256
    sha256sum -c mujo-linux-x86_64.sha256        # Linux

    curl -fLO \
      https://github.com/AnyookDev/mujo/releases/latest/download/mujo-macos-universal.sha256
    shasum -a 256 -c mujo-macos-universal.sha256 # macOS

These are checksums, not signatures — they catch a truncated download, not a
tampered release.

Then install it — both platforms use `~/.local/bin`, so neither needs `sudo`:

    # Linux
    mkdir -p ~/.local/bin
    install -m755 mujo-linux-x86_64 ~/.local/bin/mujo

    # macOS
    mkdir -p ~/.local/bin
    install -m755 mujo-macos-universal ~/.local/bin/mujo

`install` does not create the destination directory, hence the `mkdir -p`.

On Linux `~/.local/bin` is on `PATH` by default on most distributions; if it
isn't, add it. **On macOS it is not on `PATH` at all** — `/etc/paths`, which
`path_helper` reads at login, ships `/usr/local/bin`, `/usr/bin`, `/bin`,
`/usr/sbin` and `/sbin`, and nothing adds `~/.local/bin`. So add it yourself:

    # ~/.zshrc (or ~/.bash_profile if you use bash)
    export PATH="$HOME/.local/bin:$PATH"

    # ~/.config/fish/config.fish
    fish_add_path ~/.local/bin

Then open a new shell. `/usr/local/bin` also works on macOS and is on `PATH`
already, but it is root-owned, so installing there needs `sudo` — the reason
this guide does not use it.

### From source

    git clone https://github.com/AnyookDev/mujo.git
    cd mujo
    cargo build --release --locked
    mkdir -p ~/.local/bin
    install -m755 target/release/mujo ~/.local/bin/

See [Build](#build) for toolchain prerequisites.

## Command line

`mujo --help` prints this list. Every option overrides `config.toml` for that
run only — nothing is written back, so a flag is a way to try a setting without
editing the file.

| Option | |
| --- | --- |
| `-e, --entry <path>` | start with an entry or folder selected, e.g. `mujo -e work/github` |
| `-g, --glyphs <mode>` | icon set: `nerd`, `bmp`, `ascii`, `auto` |
| `-c, --truecolor <mode>` | 24-bit color: `true`, `false`, `auto` |
| `-k, --keyboard <mode>` | chord advertising: `mac`, `linux`, `auto` |
| `-t, --theme <name>` | color theme: `dracula`, `solarized`, `gruvbox`, `nord`, `catppuccin`, `onedark`, `tokyonight`, `rosepine`, `monokai`, `nightowl`, `lime`, `custom` |
| `-p, --transparent <bool>` | let the terminal background show through: `true`, `false` |
| `-o, --timeout <seconds>` | clipboard auto-clear delay; `0` disables it (max 3600) |
| `-d, --diagnose` | print an environment report and exit |
| `-v, --version` | print the version and exit |
| `-h, --help` | print this help and exit |

Values are validated: an unknown theme or a malformed boolean prints the valid
choices and exits rather than silently falling back to a default, so a typo is
reported rather than showing you the wrong thing.

Three of these have environment equivalents that take precedence over the
config and are overridden by the flag: `MUJO_GLYPHS`, `MUJO_TRUECOLOR` and
`MUJO_KEYBOARD`. Each also accepts an `LC_`-prefixed alias
(`LC_MUJO_GLYPHS`, ...), which matters over ssh — `sshd` forwards `LANG LC_*`
by default, so the alias reaches the remote with no server-side configuration.

`--theme`, `--transparent` and `--timeout` have no environment equivalent: they
exist for trying a value against the config, and the env vars exist for
carrying a *terminal* capability across a connection.

## Build

Requires a Rust toolchain (`rustup` is the easy route) plus:

| Platform | Extra |
| --- | --- |
| Debian / Ubuntu | `sudo apt install build-essential pkg-config` |
| Fedora / RHEL | `sudo dnf install gcc make` |
| Arch | `sudo pacman -S base-devel` |
| macOS | `xcode-select --install` (linker and SDK) |

Then:

    cargo build --release --locked
    ./target/release/mujo

The binary is `target/release/mujo`. `--locked` uses the committed `Cargo.lock`.

**macOS universal binary** (Intel + Apple silicon) — needs both targets, which
`rustup` can add:

    rustup target add x86_64-apple-darwin aarch64-apple-darwin
    sh scripts/build-macos-universal.sh

It writes `dist/mujo-macos-universal` plus a `.sha256`, runs
`lipo -info` and `--version` as smoke tests, and ad-hoc signs the result, which
arm64 requires.

## Configuration

`~/.config/mujo/config.toml` is written on first run with every option already
present but commented out — theme colors, glyphs, truecolor, keyboard layout.
Uncomment the lines you want and edit them in place.

Press `r` in mujo to reload. Changes take effect immediately, which is the easy
way to tune colors — you can watch them land without restarting.

`git.remote_url` is authoritative over the store's git remote URL: mujo rewrites
the git remote from config on refresh, so an external `git remote set-url` is
reverted on the next refresh. To change the push target, edit config.toml or use
the git pane's setup.

## Entry formatting

The first line of an entry is the password. Optional keys below it drive extra
shortcuts, matched case-insensitively:

- `username:`, `user:` or `login:` — the value is copied by `u`
- `totp:` — a base32 secret whose current code is copied by `t`

    hunter2
    username: octocat
    totp: JBSWY3DPEHPK3PXP
    url: https://github.com

`c` copies the password itself. All three honour the clipboard timeout. An
entry without the matching key reports that, and copies nothing.

## macOS notes

**Terminal.app** binds ⇧↑/⇧↓ to view scrolling and sends no escape sequence for
them, so line selection in the editor and scrolling in the preview don't
respond. Add these two rows in *Settings → Profiles → [profile] → Keyboard*
(Key = the arrow with Shift, Action = `Send Text`):

| Key | Send Text |
| --- | --- |
| ⇧↑ | `\033[1;2A` |
| ⇧↓ | `\033[1;2B` |

The final byte must be uppercase — `\033[1;2a` is a different sequence that
isn't parsed. Terminal.app already ships correct mappings for ⇧←/⇧→; use those
as the template.

Terminal.app also synthesizes bold for block glyphs, so any half block drawn in
bold smears vertically. Not an issue in iTerm2, kitty or cosmic-terminal.

**QR codes** need roughly one terminal row per module. A long password or a
short window uses a denser render that still scans but looks coarser —
noticeably speckled on Terminal.app.

**Keyboard layout.** A Mac keyboard advertises `Ctrl+u/d` where a PC keyboard
advertises `Ctrl+↑/↓`, because macOS captures Ctrl+arrows. The layout is
detected from the target, but over SSH the detection sees the remote, so
uncomment the `keyboard` line in `config.toml` and set it to `mac` if you are
connecting from a Mac:

    keyboard = "mac"

## Keys

Press `?` or `Ctrl+/` in the app for the full list, grouped by mode.

## Troubleshooting

| Symptom | Cause | Fix |
| --- | --- | --- |
| `e` hangs over SSH, no prompt anywhere | agent has no `DISPLAY` and the pinentry is graphical, with no fallback | run `mujo --diagnose`, set `pinentry-program` to `pinentry-curses`, then `gpgconf --kill gpg-agent` |
| prompt appears on the remote machine's screen | agent has a display, so the graphical pinentry draws there | same |
| `gpg: Inappropriate ioctl for device` | `GPG_TTY` unset or not exported | add it to your shell rc |
| `gpg: error getting version from 'scdaemon'` | `scdaemon` not installed; only matters with a card | `apt install scdaemon` |
| `pass` prompts but mujo doesn't | different terminal | run mujo in the terminal you tested `pass` in |
| folders are missing after cloning the store | git does not track empty directories; mujo writes a `.gitkeep` when it creates a folder, moves an empty one, or runs `pass git init`, so folders survive a clone | the source store predates that — commit `.gitkeep` files there, push, and re-clone |
| `mujo` not found after `install` | on macOS `~/.local/bin` is never on the default `PATH`; elsewhere the directory may be missing from it, or the `install` itself failed (it does not create `~/.local/bin`) | run `mkdir -p ~/.local/bin` first, then add `export PATH="$HOME/.local/bin:$PATH"` to your shell rc |
| `c`, `t` or `u` says copied over SSH, but nothing pastes | inside tmux, `set-clipboard` is `external` (the default), so tmux drops the copy; or the terminal doesn't accept OSC 52 | in `~/.tmux.conf`, `set -g set-clipboard on` and `set -g focus-events on`, then reload tmux and detach/reattach |
| icons show as empty boxes | `glyphs` is set to `nerd` but the terminal isn't using a Nerd Font — or you are over SSH and the remote has none | see [Fonts](#fonts); check `mujo --diagnose` |
| creating `Otp` says it already exists when `otp` does | macOS and other case-insensitive filesystems treat the two names as one file | rename the existing entry, or pick a name differing by more than case |

## License

MIT
