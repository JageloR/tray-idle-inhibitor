//! Локализация справки и подписей трея: русский текст только при русской
//! локали, все остальные видят английский.
//!
//! Локаль выбирается по стандартному приоритету `LC_ALL` → `LC_MESSAGES` →
//! `LANG`. Пустая переменная пропускается, значение `C`/`POSIX` считается
//! нерусским.

pub const USAGE_EN: &str = "\
tray-idle-inhibitor — idle inhibitor (swayidle) in the system tray

Usage:
  tray-idle-inhibitor [OPTIONS]

Options (override config values):
      --auto             keep the inhibitor on while media is playing (MPRIS)
      --start-on         start with the inhibitor already on
  -i, --interval <SEC>   how often to poll media and panel colour (default 5)
      --dump-icons       save the icons into the current directory and exit
  -h, --help             show this help
  -V, --version          show the program version

Config (optional, read at startup):
  /etc/xdg/tray-idle-inhibitor/config.toml     — system (or the first from XDG_CONFIG_DIRS)
  ~/.config/tray-idle-inhibitor/config.toml    — user, overrides the system file
  Keys: auto, start_on, interval_secs, [color] mode = theme|auto|fixed, theme, fg.

A second instance does not start: the program holds a lock on
  $XDG_RUNTIME_DIR/tray-idle-inhibitor.lock and exits at once if it is taken.

Controls:
  Left click on the icon — toggle the inhibitor
  Right click — menu (status, toggle, quit)

The inhibitor is held in two places at once:
  * wayland — an own surface with a transparent buffer (wlroots only counts those);
  * logind  — Inhibit idle, visible in systemd-inhibit --list.
";

pub const USAGE_RU: &str = "\
tray-idle-inhibitor — инхибитор idle (swayidle) в системном трее

Использование:
  tray-idle-inhibitor [ОПЦИИ]

Опции (сильнее значений из конфига):
      --auto             включать инхибитор при воспроизведении медиа (MPRIS)
      --start-on         классическая чашка включённого инхибитора при старте
  -i, --interval <СЕК>   как часто проверять медиа и цвет панели (по умолчанию 5)
      --dump-icons       сохранить иконки в текущий каталог и выйти
  -h, --help             показать эту справку
  -V, --version          показать версию программы

Конфиг (необязательный, читается при запуске):
  /etc/xdg/tray-idle-inhibitor/config.toml     — системный (или первый из XDG_CONFIG_DIRS)
  ~/.config/tray-idle-inhibitor/config.toml    — пользовательский, перекрывает системный
  Ключи: auto, start_on, interval_secs, [color] mode = theme|auto|fixed, theme, fg.

Второй экземпляр не запускается: программа держит блокировку
  $XDG_RUNTIME_DIR/tray-idle-inhibitor.lock и при занятости сразу выходит.

Управление:
  ЛКМ по иконке — включить/выключить инхибитор
  ПКМ — меню (статус, переключить, выход)

Инхибитор держится сразу в двух местах:
  * wayland — своя поверхность с прозрачным буфером (wlroots учитывает только такие);
  * logind  — Inhibit idle, виден в systemd-inhibit --list.
";

/// Русская ли локаль у значения вида `ru_RU.UTF-8`, `ru-RU`, `ru`.
pub fn is_russian_locale(value: Option<&str>) -> bool {
    let Some(value) = value else { return false };
    let value = value.trim().to_ascii_lowercase();
    value == "ru" || value.starts_with("ru_") || value.starts_with("ru-")
}

/// Локаль процесса по приоритету `LC_ALL` → `LC_MESSAGES` → `LANG`.
pub fn russian() -> bool {
    for var in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(value) = std::env::var(var) {
            if !value.trim().is_empty() {
                return is_russian_locale(Some(&value));
            }
        }
    }
    false
}

fn usage_for(ru: bool) -> &'static str {
    if ru {
        USAGE_RU
    } else {
        USAGE_EN
    }
}

pub fn usage() -> &'static str {
    usage_for(russian())
}

fn unknown_for(ru: bool, flag: &str) -> String {
    if ru {
        format!("неизвестная опция «{flag}»\n\n{}", USAGE_RU)
    } else {
        format!("unknown option '{flag}'\n\n{}", USAGE_EN)
    }
}

pub fn unknown_option(flag: &str) -> String {
    unknown_for(russian(), flag)
}

pub fn missing_value(name: &str) -> String {
    if russian() {
        format!("{name}: нет значения")
    } else {
        format!("{name}: missing value")
    }
}

pub fn seconds_expected(flag: &str) -> String {
    if russian() {
        format!("{flag}: нужно число секунд")
    } else {
        format!("{flag}: expected a number of seconds")
    }
}

pub fn minimum_one(flag: &str) -> String {
    if russian() {
        format!("{flag}: минимум 1")
    } else {
        format!("{flag}: minimum is 1")
    }
}

fn tr_for(ru: bool, ru_text: &'static str, en_text: &'static str) -> &'static str {
    if ru {
        ru_text
    } else {
        en_text
    }
}

/// Строка интерфейса по текущей локали.
pub fn tr(ru_text: &'static str, en_text: &'static str) -> &'static str {
    tr_for(russian(), ru_text, en_text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn russian_locales_are_detected() {
        for value in ["ru", "ru_RU", "ru_RU.UTF-8", "ru-RU", "RU_ru"] {
            assert!(is_russian_locale(Some(value)), "{value}");
        }
    }

    #[test]
    fn other_locales_are_not_russian() {
        for value in [
            None,
            Some(""),
            Some("en_US.UTF-8"),
            Some("C"),
            Some("POSIX"),
            Some("de_DE"),
            Some("rux"),
        ] {
            assert!(!is_russian_locale(value), "{value:?}");
        }
    }

    #[test]
    fn usage_follows_language() {
        assert!(usage_for(true).contains("Использование"));
        assert!(usage_for(false).contains("Usage"));
        assert!(!usage_for(false).contains("Использование"));
        assert!(!usage_for(true).contains("Options (override"));
    }

    #[test]
    fn unknown_option_follows_language() {
        assert!(unknown_for(true, "--bogus").starts_with("неизвестная опция"));
        assert!(unknown_for(false, "--bogus").starts_with("unknown option"));
    }

    #[test]
    fn interface_strings_follow_language() {
        assert_eq!(tr_for(true, "Выход", "Quit"), "Выход");
        assert_eq!(tr_for(false, "Выход", "Quit"), "Quit");
    }
}
