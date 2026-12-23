# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/).

Русская версия: [CHANGELOG.ru.md](CHANGELOG.ru.md).

## [Unreleased]

## [0.1.12] - 2026-12-23

### Fixed

- `WaylandLost` now clears the stale wayland inhibitor before retrying;
  without that the retry guard treated a dead object as alive and never
  reconnected.
- Autostart uses the standard `NotShowIn=GNOME;` key instead of the
  nonexistent `X-GNOME-Only-Show-In`.

## [0.1.11] - 2026-12-22

### Added

- Retry the Wayland inhibitor with a 1→60 s backoff after a lost connection
  while the logind inhibitor stays active. Retries only run if Wayland worked
  earlier in the session, so compositors without the protocol do not cause
  periodic retries; SIGHUP/Resync also attempts an immediate reconnect.
- `X-GNOME-Only-Show-In=LXQt;` in the autostart file prevents a degraded
  GNOME autostart without restricting bare labwc sessions.
- CI verifies the declared MSRV (1.87) along with stable.

### Changed

- Removed the redundant `unsafe impl Send` and the no-op `Drop` from
  `LogindInhibitor` (`OwnedFd` is `Send` and closes on drop by itself).

## [0.1.10] - 2026-12-21

### Added

- Detect a lost Wayland connection: if the compositor socket closes or errors,
  the wayland inhibitor is recreated without touching the logind inhibitor.
- Show per-backend status (`wayland: on/off, logind: on/off`) in the tooltip
  and in a disabled menu item.
- Theme watch health errors are reported to stderr via
  `tray_common::watch::spawn_with_health`.

### Changed

- `tray-common 0.1.3` from crates.io.
- The logind inhibitor's reason string follows the interface locale
  (`locale::tr`).

## [0.1.9] - 2026-12-20

### Changed

- `tray-common 0.1.2` from crates.io: safer lock-file opening, current-user
  panel detection with swaybar preference, and text colour chosen by the
  greater WCAG contrast.
- `docs/DESIGN.md` describes the contrast-based colour fallback.

## [0.1.8] - 2026-12-20

### Added

- Watch `PrepareForSleep` and logind's `NameOwnerChanged`: after resume the
  MPRIS snapshot is re-read; after a logind restart only the logind inhibitor
  is recreated.
- `docs/DESIGN.md`: threat matrix for the wayland and logind inhibitors, and
  the documented `swayidle` 1.9.x `BlockInhibited` regression.

### Changed

- Installing from source copies `config.toml` as `config.toml.example`, matching
  the AUR package.
- README: locale, `swayidle`, and installation notes corrected.

## [0.1.7] - 2026-12-10

### Changed

- `tray-common 0.1.1` from crates.io. The release fixes the package contents
  of the shared crate; there are no functional changes in the inhibitor.

## [0.1.6] - 2026-12-09

### Changed

- `src/theme.rs`, `src/theme_watch.rs`, the lock helpers and the locale
  selection are replaced by the shared `tray-common` crate. The application
  keeps its config schema, icon drawing, Wayland/logind code and MPRIS watcher.
- `tray-common 0.1.0` became a versioned dependency from crates.io; `Cargo.lock`
  records its source and checksum. No separate system package is needed.
- Locale selection now checks `LANGUAGE` before `LC_ALL`/`LC_MESSAGES`/`LANG`,
  so `LANGUAGE=en:ru` is English. XDG data lookup now includes the default
  `~/.local/share` and `/usr/local/share`; a user-installed LXQt theme can
  become visible.
- The colour, inotify and lock tests moved to `tray-common`; the application
  test suite keeps the app-specific rules and is now 22 tests.

## [0.1.5] - 2026-12-02

Event-driven state announcements, media auto mode on by default, `theme_recheck`.

### Changed

- The inhibitor state is announced in the tray on events, not on a timer: a
  decision (media, click, `--start-on`) is applied at once, and the icon and
  label change in the same action. There is no periodic self-polling any more,
  so the icon and the real state cannot diverge.
- `--auto` listens to MPRIS signals (`PropertiesChanged`, `NameOwnerChanged`)
  on the session bus instead of polling `playerctl`; `playerctl` is no longer
  required.
- The automatic media mode is on by default. Opt out with `noauto = true` in
  the config or `--no-auto` on the command line.
- The theme is no longer re-read before every state announcement: the colour
  is read at startup and updated by the hook (inotify and `SIGHUP`). Enable
  `theme_recheck = true` or `--theme-recheck` to check it before announcing.

### Added

- A theme-change hook: inotify on theme files (LXQt, Waybar, swaybar) and
  `SIGHUP` for a manual re-read.
- `theme_recheck` (off by default) — re-read the theme before every state
  announcement.
- The MPRIS watcher reconnects after a bus failure (pause 1→60 s); unreadable
  player status and inotify setup failures are reported on stderr.

### Fixed

- `PropertiesChanged` with `PlaybackStatus` invalidation now re-reads the
  status; the new name owner is taken from the signal without an extra
  `GetNameOwner`.

### Removed

- The `-i, --interval` option and the `interval_secs` key: there is no polling.
  An old config containing `interval_secs` is not rejected — the key is silently
  ignored.

## [0.1.4] - 2026-11-28

The example config speaks English; its comments were trimmed to the essentials.

### Changed

- `config.toml` (shipped as `config.toml.example`) now has English comments and
  a header pointing to `README.md` and `README.ru.md`; the full key table stays
  in both READMEs, so the file no longer duplicates it.
- The example is now covered by a test: its values must equal the built-in
  defaults, otherwise the documentation would lie about them (22 tests).

## [0.1.3] - 2026-11-28

English documentation became primary; the help text follows the locale.

### Added

- English `README.md` and `CHANGELOG.md` are now the primary documents; the
  Russian ones are kept as `README.ru.md` and `CHANGELOG.ru.md`.
- `--help` follows the locale: Russian under `ru_*` locales, English otherwise.
  Tray labels and config diagnostics are translated the same way. The help text
  moved into `src/locale.rs` and is covered by tests.
- The package installs both README/CHANGELOG languages and `DESIGN.md` under
  `/usr/share/doc/tray-idle-inhibitor/`.

### Fixed

- `--help` and `--version` no longer load the config: before, a notice about an
  applied system config was printed above the help text.

## [0.1.2] - 2026-11-26

Package upgrades no longer fail because a config file already exists.

### Added

- `docs/DESIGN.md` — how the program works and why the decisions were made: two
  inhibitors, the 1×1 surface, colour from the panel theme, config layers, the
  "manual beats media" rule.
- A system config that differs from the defaults is now named on stderr at
  startup: before, such a file was applied silently, which was
  indistinguishable from "the config was not picked up".

### Changed

- The package no longer installs `/etc/xdg/tray-idle-inhibitor/config.toml` but
  ships the same file as `config.toml.example`. Built-in values match the
  example, so behaviour is identical without the file, and a config created by
  hand (or left over from an earlier install) no longer conflicts with the
  package on upgrade. If the file exists, the program reads it and prints to
  stderr which keys differ from the defaults.
- `packaging/arch` (`pkgrel=2`): the install script preserves an existing system
  `config.toml` when upgrading from 0.1.1, since pacman removes files that were
  dropped from the package.
- `tray-idle-inhibitor.desktop`: `Exec=tray-idle-inhibitor --auto` without an
  absolute path.

## [0.1.1] - 2026-11-26

Package build: the launch path in `.desktop` and the autostart location were
fixed, and a PKGBUILD for AUR was added.

### Added

- `packaging/arch/`: `PKGBUILD`, `.SRCINFO`, `tray-idle-inhibitor.install`
  (source — tag 0.1.1). Installs `/usr/bin/tray-idle-inhibitor`,
  `/etc/xdg/tray-idle-inhibitor/config.toml`,
  `/etc/xdg/autostart/tray-idle-inhibitor.desktop`, plus licence and docs under
  `/usr/share`. `playerctl` is an optdepends entry.

### Changed

- `tray-idle-inhibitor.desktop`: `Exec=tray-idle-inhibitor --auto`.
- README: `.desktop` is installed into `/etc/xdg/autostart/`; new "Related
  projects" section linking Waybar and GNOME Caffeine.
- CI does not run on tags: building happens only on push to `main` and on pull
  requests, so a tag does not duplicate the run.

## [0.1.0] - 2026-11-26

### Added

- A system tray applet (StatusNotifierItem, `ksni`) for labwc / LXQt on Wayland:
  the idle inhibitor is on (cup) or sleep is allowed (moon).
- The inhibitor is held in wayland (`zwp_idle_inhibitor_v1` on an own surface
  with a transparent 1×1 buffer — the only form wlroots accepts) and in logind
  (`Inhibit("idle", …, "block")`, visible in `systemd-inhibit --list`).
- Automatic switching on media (MPRIS via `playerctl`) — `--auto`.
- A manual "off" in `--auto` mode holds the auto-switching back until media
  stops; after a pause or the end of playback the suppression is cleared, and
  the next time media starts the inhibitor rises by itself.
- Icon colour from the active LXQt theme (qss `Plugin > QToolButton` →
  `LXQtPanel` → `#BackgroundWidget` → `window_text_color` palette), otherwise
  by contrast to the panel background (LXQt, Waybar, swaybar).
- Tray menu: status, toggle, quit. `--dump-icons` to check the colour.
- Configuration file `config.toml`: system
  `/etc/xdg/tray-idle-inhibitor/config.toml` (first existing from
  `XDG_CONFIG_DIRS`) and user `~/.config/tray-idle-inhibitor/config.toml`
  (`XDG_CONFIG_HOME`). The user file overrides only the keys it contains; the
  `[color]` section is merged key by key. An unknown key or a wrong type
  rejects the whole file with a message on stderr.
- Keys `auto` (same as `--auto`), `start_on` (same as `--start-on`),
  `interval_secs` (same as `-i`). Command-line flags override the config.
- `[color]` section: `mode = "theme" | "auto" | "fixed"`, `theme` — LXQt theme
  name to take the colour from instead of the active one from `lxqt.conf`,
  `fg` — colour for `fixed`.
- An example configuration `config.toml` in the repository.
- No second instance: `flock` on `$XDG_RUNTIME_DIR/tray-idle-inhibitor.lock`
  (fallback — `/tmp/tray-idle-inhibitor-<uid>.lock`). When taken, stderr gets
  `already running (pid N)` and the process exits with status 0. The kernel
  releases the lock when the process ends.
- `--version` / `-V` prints the name and version from `Cargo.toml`.
- A one-time stderr warning when `playerctl` is missing or fails to start:
  before, `--auto` silently did nothing.
- `tray-idle-inhibitor.desktop` for the application menu and autostart.
- CI (GitHub Actions): `cargo fmt --check`, `cargo clippy -D warnings`,
  `cargo test`, `cargo build --release`.
- README: "Screenshot", "Requirements", "Building", "Installing", "Running"
  and "Built with AI assistance" sections; icons moved to `docs/`.

### Fixed

- `start_on` is no longer ignored together with `auto`: before, with
  `--start-on --auto` the inhibitor was not raised at start
  (`manual_start = opts.start_on && !opts.auto`). Both flags are compatible now.
- Duplicate protection no longer confuses "taken" with "file unavailable": an
  error opening the lock file (`XDG_RUNTIME_DIR` missing, directory not
  writable) no longer looks like a running instance — the reason is printed and
  startup continues.
- The fallback lock path in `/tmp` uses the same uid-based file for `flock` and
  for reading the pid (before, the uid name was built only for reading).
- The system config lookup is limited to `XDG_CONFIG_DIRS` (`/etc/xdg`) without
  the non-standard `/usr/local/etc/xdg`; the user path is built with
  `Path::join`, not by string concatenation.
- A manual "off" while `auto` held the inhibitor did nothing: the click was
  computed from the `manual` flag instead of the actual state. Fixed via
  `toggle_state`, covered by tests.

### Changed

- `theme::icon_color` takes the colour mode and the `fixed` colour; the theme
  for colour computation can be set by the config (`theme::set_theme`) instead
  of the active panel theme.
- `--help` shows the config paths and the key list.
- Dependencies: `serde` (derive) and `toml` (`parse`, `serde` features).
- `cargo test` — 16 tests (config merging and value checks, single-instance
  lock, the "manual beats auto" rule).

### Verified

- Theme `system`: `--dump-icons` gives `#181818` on a `#efefef` background,
  contrast 15.4:1. The theme qss has no colour rules for plugins and there is no
  `lxqt/palettes/system` palette, so the fallback "panel background → black or
  white" is used.
- File priority: system `theme = "system"` plus user `mode = "fixed",
  fg = "#ff0000"` gives `#ff0000`; the user file overrides only its own keys.
- Without `XDG_RUNTIME_DIR` the lock goes to
  `/tmp/tray-idle-inhibitor-<uid>.lock` and a duplicate is rejected; with
  `XDG_RUNTIME_DIR=/nonexistent` the reason is printed and the program runs
  without protection.
- Duplicate: a second start while the first runs prints
  `already running (pid 143328)` and exits with status 0; after the first stops
  the program starts again.
- Broken TOML does not prevent startup: the reason goes to stderr and the
  program continues on the system file and defaults.
- `--version` prints `tray-idle-inhibitor 0.1.0` and exits with status 0.
- `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` — clean.
