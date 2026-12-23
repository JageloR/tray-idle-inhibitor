# tray-idle-inhibitor

A StatusNotifierItem tray applet for labwc / LXQt on Wayland: keeps the system
from going to sleep, like Waybar's `idle_inhibitor` module but without the bar.

Русская версия: [README.ru.md](README.ru.md).

| State | Icon |
|---|---|
| inhibitor on | a cup of something bracing |
| sleep allowed | a moon with "z" |
| enabled automatically (media) | the same cup |

Left click on the icon — toggle. Right click — menu (status, toggle, quit).

Why the program is built this way and what to know before changing it —
[docs/DESIGN.md](docs/DESIGN.md).

`--help`, the tray tooltip and the menu follow the locale: Russian under a
Russian locale, English otherwise.

## Screenshot

<p>
  <img src="docs/sleep.png" width="22" alt="sleep allowed">
  <img src="docs/inhibit.png" width="22" alt="inhibitor on">
</p>

Left — "sleep allowed" (moon), right — "inhibitor on" (cup). These are the exact
22×22 icons the program gives to the tray; the colour comes from the active panel
theme, and `--dump-icons` saves the same files for checking.

## How the inhibitor is held

In two places at once, so that both the compositor and logind see it:

1. **wayland** — an own surface with a transparent 1×1 buffer (`memfd`) and
   `zwp_idle_inhibit_manager_v1.create_inhibitor`.
   wlroots takes an inhibitor into account only for a surface with an attached
   buffer: an empty surface without a buffer is skipped.
2. **logind** — `org.freedesktop.login1.Manager.Inhibit("idle", …, "block")`.
   The lock lives as long as the file descriptor returned over D-Bus is open.
   This is the inhibitor that shows up in `systemd-inhibit --list` and in
   logind's `BlockInhibited` property.

The two paths cover different threats and are not substitutes:

| Mechanism | Protects against | Does not protect against |
|---|---|---|
| wayland | session idle: screen lock, DPMS, `swayidle` timeouts (wlroots) | system `IdleAction` |
| logind | logind/system idle action (`IdleAction`, visible in `systemd-inhibit`) | `swayidle` timeouts; upstream considers that use of the API a bug |

Both are raised and released in one operation (`Hold` in `src/main.rs`), so the
icon and the real state never disagree. The tooltip and a disabled menu item
show each backend separately (`wayland: on/off, logind: on/off`). The program
watches `PrepareForSleep` and `NameOwnerChanged` for
`org.freedesktop.login1`: after resume it re-reads the MPRIS snapshot, and if
logind is restarted it recreates only the logind inhibitor (the wayland
inhibitor stays alive). Conversely, when the compositor socket closes or
errors, only the wayland inhibitor is recreated and logind stays active; if the
compositor is still down, retries continue with a 1→60 s backoff (only if
Wayland had worked earlier in this session) and `SIGHUP` also attempts an
immediate reconnect. While disconnected the tooltip shows `wayland: off`.

## Media (like GNOME Caffeine)

`--auto` (on by default) listens to MPRIS on the session bus and keeps the
inhibitor on while something is playing:
`want = manual || (auto && playing && !suppressed)`.
Turn the automatic mode off with `noauto = true` in the config or `--no-auto`
on the command line. `noauto` wins over `auto` in the same layer; `noauto = false`
does not turn the mode on — use `auto = true` or `--auto` for that. Nothing is polled: `PropertiesChanged` reports a `PlaybackStatus` change and
`NameOwnerChanged` reports a player appearing or leaving. If the bus is
unavailable, the reason is printed to stderr. When the bus drops, the watcher
reconnects with a growing pause; `SIGHUP` makes a one-off snapshot.

Manual switching works independently of media. A manual "off" holds `auto` back
until playback stops: on pause or at the end of playback the suppression is
cleared, and when media starts again the inhibitor rises by itself.

## Updates without polling

The inhibitor state is announced in the tray only when it really changes: a
decision was made (media, click, `--start-on`), the inhibitor was raised or
released, and the icon and label change in the same action. There is no
periodic self-polling, so "what is on the icon" and "what is in reality"
cannot diverge.

Event sources:

* MPRIS — `PropertiesChanged` and `NameOwnerChanged` on the session bus;
* theme files — inotify on `~/.config/lxqt`, `~/.config/waybar`,
  `~/.config/sway` and the active LXQt theme directory; the colour is re-read
  on that event;
* `theme_recheck = true` (or `--theme-recheck`) — additionally re-read the
  theme before every state announcement; off by default;
* `SIGHUP` — a manual hook: re-read the theme (and media when the automatic
  mode is on), then announce again (`pkill -HUP tray-idle-inhibitor`).

## Options

```
    --auto             keep the inhibitor on while media is playing (default)
    --no-auto          disable the automatic media mode (noauto = true)
    --start-on         start with the inhibitor already on
    --theme-recheck    re-read the panel theme before every announcement
    --no-theme-recheck do not re-read it (default: the theme hook updates it)
    --dump-icons       save the icons into the current directory and exit
-h, --help             show help (Russian only under a Russian locale)
-V, --version          show the program version
```

`--help` follows the locale: with `LANG`/`LC_ALL` set to `ru_*` the help is
Russian, every other locale gets English.

A second instance does not start. The program takes a `flock` on
`$XDG_RUNTIME_DIR/tray-idle-inhibitor.lock` (without `XDG_RUNTIME_DIR` —
`/tmp/tray-idle-inhibitor-<uid>.lock`); if the lock is taken, it prints
`already running (pid N)` and exits with status 0. The kernel releases the lock
when the process ends, so a stale lock file never blocks the next start. The
check does not depend on where the binary was launched from. If the lock file is
unavailable (directory missing or not writable), the program warns on stderr and
runs without duplicate protection — silently refusing to start would be worse.

Command-line flags override the config: `--auto`/`--no-auto` and `--start-on`
switch the corresponding setting. `start_on` and `auto`
are compatible: with both, the inhibitor is held from start and media only keeps
it from being released while something plays.

## Configuration

Two TOML files, both optional:

1. `/etc/xdg/tray-idle-inhibitor/config.toml` — system-wide defaults (more
   precisely: the first existing file from `XDG_CONFIG_DIRS`, not the first
   directory of the variable);
2. `~/.config/tray-idle-inhibitor/config.toml` — user settings
   (`XDG_CONFIG_HOME` if set). Only changed keys are needed: the rest is
   inherited from the system file, and the nested `[color]` section is merged
   key by key.

`/etc/tray-idle-inhibitor/config` is not used: per the XDG Base Directory spec,
application configs live in `$XDG_CONFIG_DIRS/<application>/`, otherwise package
managers and `~/.config` stop being predictable.

The package ships only an example next to it, `config.toml.example`: the system
file is created by hand when settings shared by all users are needed.

Keys:

| Key | Default | Meaning |
|-----|---------|---------|
| `auto` | `true` | Same as `--auto`: keep the inhibitor on while media plays. |
| `noauto` | `false` | Disables the automatic mode (wins over `auto`); same as `--no-auto`. |
| `start_on` | `false` | Same as `--start-on`: hold the inhibitor from start. |
| `theme_recheck` | `false` | Re-read the theme before every announcement; by default the hook updates the colour. |
| `color.mode` | `"theme"` | `theme` — panel theme text colour (otherwise contrast), `auto` — contrast to the panel background only, `fixed` — use `fg`. |
| `color.theme` | — | Name of the LXQt theme to take the colour from instead of the active one from `lxqt.conf`. Lets the icon be independent of the panel theme and `lxqt-panel`. |
| `color.fg` | `"#ffffff"` | Icon colour for `mode = "fixed"`, `#rrggbb`. |

An annotated example is `config.toml` in the repository (comments in English;
the Russian reference is [README.ru.md](README.ru.md)). An unknown key or a
wrong type rejects the whole file (the reason goes to stderr) and the program
continues on the remaining layers and defaults. A bad value of a single key
(`mode = "rainbow"`, `fg = "white"`) does not reject the file: the key is
ignored with a warning.

The `interval_secs` key is no longer used: there is no polling. An old config
containing it is not rejected — the key is silently ignored.

The config is read once at start — restart the program after editing it.

## Icon colour

The indicator is drawn in the **text colour of the active LXQt theme** — the
panel draws its own labels with it, so it reads well on the panel background.
Source priority:

1. `color` in the `Plugin > QToolButton` rule (text colour of plugin buttons —
   the tray);
2. `color` in `LXQtPanel { … }`;
3. `color` in `LXQtPanel #BackgroundWidget { … }`;
4. the theme palette, `window_text_color`;
5. if no text colour is found — dark or light text with the greater WCAG
   contrast;
6. no background — white.

`palette(...)` tokens in qss are resolved from the palette of the same theme.
The theme comes from `~/.config/lxqt/lxqt.conf` (`[General] theme=`) or from
`[color] theme` in the config, the palette — from
`<XDG_DATA_DIRS>/lxqt/palettes/<Name>` (case-insensitive).

`[color] mode` changes the behaviour: `theme` — the chain above, `auto` — only
black or white by the panel background (the theme is not read), `fixed` —
exactly `color.fg`. The last two modes remove the dependency on the panel theme
entirely.

### Theme `system` — why the colour is right

The `system` theme (`/usr/share/lxqt/themes/system/lxqt-panel.qss`) has no
`Plugin > QToolButton` rule, no `LXQtPanel` rule and no `color` on
`#BackgroundWidget`, and there is no `lxqt/palettes/system` palette on the
system at all. So the "theme text colour" chain finds nothing, and the colour
falls back: the `palette(window)` background from `~/.config/lxqt/lxqt.conf`
(`#efefef`) → a dark indicator `#181818`, contrast 15.4:1. Verified by running
with a substituted `XDG_CONFIG_HOME` (`theme=system`), icons — `--dump-icons`.

A consequence for other themes: the colour is correct as long as either the
theme text colour or the panel background is determined correctly. If a theme
sets a light text colour for dark buttons (`Plugin > QToolButton { color: … }`),
that colour is used — the contrast to the panel background is not recomputed
then. If the panel paints its buttons through a qt5ct/KDE scheme bypassing
`lxqt.conf`, our sources stay the same: this is a known limitation, fixed with
`[color] mode = "fixed"` or `auto`.

The panel background is taken from the **actually running** panel (`lxqt-panel`
or Waybar; `XDG_CURRENT_DESKTOP` may describe the session, not the panel):

* LXQt: theme qss `#BackgroundWidget` → `background-color` from `panel.conf` →
  `window_color` palette;
* Waybar: `style.css` (`window#waybar`, `window.background`, `*`);
* swaybar: `background` from `~/.config/sway/bar`.

The colour is read at startup and updated by inotify events on theme files;
`SIGHUP` re-reads it on demand. By default it is not re-read before every
announcement — enable `theme_recheck` for that. No restart is needed.

```bash
./target/release/tray-idle-inhibitor --dump-icons
# inhibit.png / sleep.png — colour #313639 on panel #f0f0f0, contrast 10.7:1
```

Before the migration, the 0.1.5 colour logic was checked on 12 LXQt themes
(light, dark, graphite, Clearlooks, system, silver, Valendas, Arch-Colors,
ambiance, frost, kvantum, Leech) — contrast from 9.8:1 to 19.0:1. The 0.1.6
migration was compared byte-for-byte with 0.1.5 on default, fixed, auto,
theme and theme-override scenarios.

## Requirements

- Rust 1.87+ (`rust-version` in `Cargo.toml`); for building, only the toolchain
  is needed.
- A Wayland session with the `zwp_idle_inhibit_manager_v1` protocol (wlroots:
  labwc, sway, Hyprland, etc.).
- A StatusNotifier host in the panel: `lxqt-panel`, `waybar` or another tray.
- logind on the system D-Bus (`org.freedesktop.login1`) so the inhibitor is
  visible in `systemd-inhibit --list`; `swayidle`'s logind check is buggy in
  1.9.x and is not a stable API (see Limitations).
- MPRIS on the D-Bus session bus — only for `--auto`; without the bus the
  program works but ignores media (the reason is printed to stderr once).

If the inhibitor cannot be raised by at least one of the ways, the program
prints the reason to stderr and keeps running: one working path is already
useful.

## Building

```bash
cargo build --release
```

## Installing

```bash
sudo install -Dm755 target/release/tray-idle-inhibitor /usr/local/bin/tray-idle-inhibitor
sudo install -Dm644 config.toml /etc/xdg/tray-idle-inhibitor/config.toml.example
sudo install -Dm644 tray-idle-inhibitor.desktop /etc/xdg/autostart/
```

Without installing, the program can be run straight from `target/release/`.

## AUR package

```bash
yay -S tray-idle-inhibitor
```

The package installs the binary to `/usr/bin`, autostart to
`/etc/xdg/autostart/tray-idle-inhibitor.desktop` and the config example to
`/etc/xdg/tray-idle-inhibitor/config.toml.example`. The package does not create
`config.toml` itself: the built-in values match the example, and an existing
system config is not overwritten on upgrade. If the file exists, the program
prints to stderr which keys differ from the defaults. Upgrading from 0.1.1
keeps the system `config.toml`: the install script copies it before the upgrade
and restores it afterwards.

## Running

```bash
tray-idle-inhibitor --auto
tray-idle-inhibitor --version
```

Autostart — `~/.config/autostart/tray-idle-inhibitor.desktop`. Copy the file
from the repository or create your own:

```ini
[Desktop Entry]
Type=Application
Name=Tray Idle Inhibitor
Comment=Idle inhibitor in the system tray
Exec=tray-idle-inhibitor --auto
Icon=coffee
Terminal=false
X-LXQt-Need-Tray=true
```

The packaged autostart file also sets `NotShowIn=GNOME;` so GNOME does not
start the inhibitor in its degraded logind-only mode; bare labwc and sway keep
autostarting it according to the standard XDG desktop-entry rules.

## Code layout

* `src/wayland.rs` — surface + buffer + `zwp_idle_inhibitor_v1`, plus a socket
  monitor that reports a compositor disconnect; `main.rs` retries with backoff.
* `src/logind.rs` — `Inhibit("idle")` on the system D-Bus, holds the fd.
* `src/main.rs` — the `ksni` tray, the decision and state announcement, `Hold`.
* `src/config.rs` — reading and merging `config.toml` (XDG), value checks.
* `src/icons.rs` — 22×22 ARGB32 icons and a PNG encoder.
* `src/media.rs` — event-driven MPRIS: `PropertiesChanged` and `NameOwnerChanged`.
* `tray-common` — theme/QSS/palette colour, the inotify hook, XDG paths, the
  single-instance lock and locale detection. It is fetched from crates.io as
  `tray-common 0.1.3`.

## What has been verified

* `cargo test` — 23 tests (config merging, icon pixels, the "manual beats auto"
  rule, the default automatic mode and `noauto`, the `theme_recheck` option and
  flag parsing, MPRIS aggregation, help selection by locale, reconnect
  backoff). The colour, inotify and lock tests live in `tray-common`.
* Creating the wayland inhibitor: under `WAYLAND_DEBUG=1` the requests go in
  the right order — `create_surface → create_pool(4) → create_buffer(1×1,
  Argb8888) → attach → commit → create_inhibitor`.
* The logind inhibitor: while it is on, `systemd-inhibit --list` shows the line
  `tray-idle-inhibitor … idle … block`, after turning it off — it does not.

## Related projects

- [Waybar](https://github.com/Alexays/Waybar) — the `idle_inhibitor` module and
  the idea of "an inhibitor in the tray without a separate bar".
- [GNOME Caffeine](https://github.com/eonpatapon/gnome-shell-extension-caffeine) —
  the behaviour "hold the inhibitor while media plays".

## Built with AI assistance

The code and project structure were created with the help of **DeepSeek V4.1
Flash**, the documentation and the release plan — with the help of **GigaChat
3.5 MoA**. All generated code was verified by running it, is covered by tests
(`cargo test`), formatted (`cargo fmt`) and maintained by hand.

## Limitations found in practice

* `swayidle` 1.9.x cannot read the `BlockInhibited` property
  (`Failed to parse get BlockInhibited property: Invalid argument`). This is an
  upstream regression (swayidle PR #188), not a property of a particular
  machine: the logind bus is connected only when `before-sleep`/`after-resume`/
  `idlehint` is configured, while `enable_timeouts()` calls
  `get_logind_idle_inhibit()` unconditionally. Adding `before-sleep 'true'` to
  the `swayidle` arguments is a workaround for testing.
* Upstream also considers using logind idle inhibitors to suppress `swayidle`
  timeouts a misuse of the API and may remove that integration: the idle
  inhibitor is meant to block the system idle action, while `swayidle` handles
  session idle (screen lock, DPMS). Do not build expectations on the logind
  path suppressing `swayidle`; the wayland path is the supported one for
  session idle, logind is for the system idle action.
* To measure `swayidle` timeouts, run `swayidle -w timeout 5 'touch /tmp/fired'`
  and do not touch input for 10 seconds, with and without the inhibitor. A
  baseline run with input activity is invalid: any input resets the idle timer.
