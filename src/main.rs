mod config;
mod icons;
mod locale;
mod logind;
mod media;
mod theme;
mod theme_watch;
mod wayland;

use icons::Rgb;
use ksni::menu::StandardItem;
use ksni::{Handle, Icon, MenuItem, ToolTip, Tray, TrayMethods};
use std::path::{Path, PathBuf};
use tokio::signal::unix::{signal, SignalKind};
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};

/// Итоговые настройки запуска: конфиг, поверх него флаги командной строки.
struct Options {
    auto: bool,
    start_on: bool,
    theme_recheck: bool,
    color: config::Color,
}

impl Options {
    fn color(&self) -> Rgb {
        theme::icon_color(self.color.mode, self.color.fg)
    }
}

/// `--help`/`--auto` поверх значений из файлов.
fn base_options() -> Options {
    let cfg = config::load();
    theme::set_theme(cfg.color.theme.clone());
    Options {
        auto: cfg.auto,
        start_on: cfg.start_on,
        theme_recheck: cfg.theme_recheck,
        color: cfg.color,
    }
}

/// Флаги, которые только меняют поведение; `true` — флаг распознан.
fn apply_flag(opts: &mut Options, arg: &str) -> bool {
    match arg {
        "--auto" => opts.auto = true,
        "--no-auto" | "--noauto" => opts.auto = false,
        "--start-on" => opts.start_on = true,
        "--theme-recheck" => opts.theme_recheck = true,
        "--no-theme-recheck" => opts.theme_recheck = false,
        _ => return false,
    }
    true
}

fn parse_args() -> Result<Option<Options>, String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Справка и версия не должны зависеть от конфига: иначе над `--help`
    // появляется предупреждение о применённом системном файле.
    if args.iter().any(|a| a == "-h" || a == "--help") {
        print!("{}", locale::usage());
        return Ok(None);
    }
    if args.iter().any(|a| a == "-V" || a == "--version") {
        println!("{} {}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
        return Ok(None);
    }
    let mut opts = base_options();
    for arg in &args {
        if apply_flag(&mut opts, arg) {
            continue;
        }
        match arg.as_str() {
            "--dump-icons" => {
                let color = opts.color();
                std::fs::write("inhibit.png", icons::png(&icons::coffee(color)))
                    .map_err(|e| e.to_string())?;
                std::fs::write("sleep.png", icons::png(&icons::moon(color)))
                    .map_err(|e| e.to_string())?;
                println!(
                    "inhibit.png / sleep.png — {} #{:02x}{:02x}{:02x} {} #{:02x}{:02x}{:02x}, {} {:.1}:1",
                    locale::tr("цвет", "colour"),
                    color.r,
                    color.g,
                    color.b,
                    locale::tr("на панели", "on panel"),
                    theme::panel_bg().r,
                    theme::panel_bg().g,
                    theme::panel_bg().b,
                    locale::tr("контраст", "contrast"),
                    theme::panel_bg().contrast(color)
                );
                return Ok(None);
            }
            "-h" | "--help" => {
                print!("{}", locale::usage());
                return Ok(None);
            }
            "-V" | "--version" => {
                println!("{} {}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
                return Ok(None);
            }
            other => return Err(locale::unknown_option(other)),
        }
    }
    Ok(Some(opts))
}

enum Event {
    Toggle,
    /// Медиа-наблюдатель: играет ли сейчас хоть один плеер.
    Media(bool),
    /// Изменились файлы темы: перечитать цвет и объявить.
    Theme,
    /// SIGHUP: перечитать тему и (при авторежиме) медиа.
    Resync,
    Quit,
}

/// Состояние инхибитора — единственный источник правды для иконки и подписи.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Inhibit {
    Idle,
    Active,
}

impl Inhibit {
    fn from_active(active: bool) -> Self {
        if active {
            Self::Active
        } else {
            Self::Idle
        }
    }
}

struct TrayApp {
    state: Inhibit,
    color: Rgb,
    tx: UnboundedSender<Event>,
}

impl TrayApp {
    fn icon(&self) -> Icon {
        match self.state {
            Inhibit::Active => icons::coffee(self.color),
            Inhibit::Idle => icons::moon(self.color),
        }
    }

    fn label(&self) -> &'static str {
        match self.state {
            Inhibit::Active => locale::tr("Инхибитор включён", "Inhibitor on"),
            Inhibit::Idle => locale::tr("Сон разрешён", "Sleep allowed"),
        }
    }
}

impl Tray for TrayApp {
    fn id(&self) -> String {
        "tray-idle-inhibitor".into()
    }

    fn title(&self) -> String {
        "Idle Inhibitor".into()
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        vec![self.icon()]
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            icon_name: String::new(),
            icon_pixmap: vec![self.icon()],
            title: "Idle Inhibitor".into(),
            description: format!(
                "{}\n{}",
                self.label(),
                locale::tr("ЛКМ — переключить", "Left click to toggle")
            ),
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        let _ = self.tx.send(Event::Toggle);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        vec![
            MenuItem::Standard(StandardItem {
                label: format!("{}: {}", locale::tr("Статус", "Status"), self.label()),
                enabled: false,
                ..Default::default()
            }),
            MenuItem::Separator,
            MenuItem::Standard(StandardItem {
                label: match self.state {
                    Inhibit::Active => locale::tr("Разрешить сон", "Allow sleep"),
                    Inhibit::Idle => locale::tr("Не давать уснуть", "Keep awake"),
                }
                .into(),
                activate: Box::new(|t: &mut Self| {
                    let _ = t.tx.send(Event::Toggle);
                }),
                ..Default::default()
            }),
            MenuItem::Separator,
            MenuItem::Standard(StandardItem {
                label: locale::tr("Выход", "Quit").into(),
                activate: Box::new(|t: &mut Self| {
                    let _ = t.tx.send(Event::Quit);
                }),
                ..Default::default()
            }),
        ]
    }
}

/// Оба инхибитора вместе: wayland — для композитора, logind — для swayidle
/// и systemd (они смотрят `BlockInhibited`). Отпускаем синхронно.
struct Hold {
    _wayland: Option<wayland::Inhibitor>,
    _logind: Option<logind::LogindInhibitor>,
}

async fn acquire() -> Option<Hold> {
    let wayland = match wayland::Inhibitor::new() {
        Ok(i) => Some(i),
        Err(e) => {
            eprintln!("tray-idle-inhibitor: wayland-инхибитор недоступен: {e}");
            None
        }
    };
    let logind = match logind::LogindInhibitor::acquire(
        "tray-idle-inhibitor",
        "Инхибитор сна включён пользователем",
    )
    .await
    {
        Ok(i) => Some(i),
        Err(e) => {
            eprintln!("tray-idle-inhibitor: logind-инхибитор недоступен: {e}");
            None
        }
    };
    if wayland.is_none() && logind.is_none() {
        return None;
    }
    Some(Hold {
        _wayland: wayland,
        _logind: logind,
    })
}

/// Итоговое желание держать инхибитор: ручной режим сильнее медиа,
/// а ручное выключение подавляет auto, пока медиа не остановится.
fn want_inhibit(manual: bool, playing: bool, audio_suppressed: bool) -> bool {
    manual || (playing && !audio_suppressed)
}

/// Что означает клик по иконке. Решение принимается по фактическому
/// состоянию, а не по флагу manual: при активном auto manual может быть
/// false, и `!manual` включал бы инхибитор вместо выключения.
/// Возвращает (manual, audio_suppressed).
fn toggle_state(active: bool, playing: bool) -> (bool, bool) {
    if active {
        (false, playing)
    } else {
        (true, false)
    }
}

/// Привести состояние к want: поднять оба инхибитора или снять.
async fn sync_holder(holder: &mut Option<Hold>, want: bool) {
    match (want, holder.is_some()) {
        (true, false) => *holder = acquire().await,
        (false, true) => *holder = None,
        _ => {}
    }
}

/// Решение и его исполнение. Состояние меняется только здесь — по событию,
/// а не по таймеру; объявление в трее следует за фактическим результатом.
struct Core {
    /// Пользователь включил инхибитор вручную, независимо от медиа.
    manual: bool,
    /// Ручное выключение подавляет auto, пока медиа не остановится.
    audio_suppressed: bool,
    holder: Option<Hold>,
    /// Текущий цвет: читается при старте, по хуку темы и, если включён
    /// `theme_recheck`, перед объявлением состояния.
    color: Rgb,
    /// Что уже объявлено: иконка и подпись строятся только из этих значений.
    announced: Inhibit,
    announced_color: Rgb,
}

impl Core {
    fn new(start_on: bool, color: Rgb) -> Self {
        Self {
            manual: start_on,
            audio_suppressed: false,
            holder: None,
            color,
            announced: Inhibit::Idle,
            announced_color: color,
        }
    }

    fn active(&self) -> bool {
        self.holder.is_some()
    }

    /// Исполнить решение: поднять оба инхибитора или отпустить.
    async fn apply(&mut self, playing: bool) {
        if !playing {
            self.audio_suppressed = false;
        }
        let want = want_inhibit(self.manual, playing, self.audio_suppressed);
        sync_holder(&mut self.holder, want).await;
    }

    /// Объявить фактическое состояние. Тема перечитывается здесь — перед
    /// объявлением, а не по таймеру. Если ничего не изменилось, объявления нет.
    async fn declare(&mut self, handle: &Handle<TrayApp>) {
        let state = Inhibit::from_active(self.active());
        if state == self.announced && self.color == self.announced_color {
            return;
        }
        self.announced = state;
        self.announced_color = self.color;
        let color = self.color;
        handle
            .update(move |t: &mut TrayApp| {
                t.state = state;
                t.color = color;
            })
            .await;
    }
}

/// Единственный экземпляр: `flock` на `$XDG_RUNTIME_DIR/tray-idle-inhibitor.lock`.
/// Блокировку снимает ядро при завершении процесса, поэтому протухших файлов
/// не бывает, а путь не зависит от того, откуда запущен бинарник.
struct InstanceLock {
    /// Файл держим открытым: закрытие снимает блокировку.
    _file: std::fs::File,
}

fn lock_path() -> PathBuf {
    match std::env::var("XDG_RUNTIME_DIR")
        .ok()
        .filter(|d| !d.trim().is_empty())
    {
        Some(dir) => Path::new(&dir).join("tray-idle-inhibitor.lock"),
        // Общий /tmp: имя с uid, иначе пользователи блокировали бы друг друга.
        None => std::env::temp_dir().join(format!("tray-idle-inhibitor-{}.lock", unsafe {
            libc::geteuid()
        })),
    }
}

/// `Ok(Some)` — блокировка наша, `Ok(None)` — занято другим экземпляром,
/// `Err` — файл недоступен, тогда работаем без защиты от дублей.
fn acquire_lock(path: &Path) -> std::io::Result<Option<InstanceLock>> {
    use std::io::Write;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;

    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(path)?;
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        let err = std::io::Error::last_os_error();
        return match err.kind() {
            std::io::ErrorKind::WouldBlock => Ok(None),
            _ => Err(err),
        };
    }
    let _ = file.set_len(0);
    let _ = writeln!(file, "{}", std::process::id());
    Ok(Some(InstanceLock { _file: file }))
}

/// pid из lock-файла — только для сообщения о дубле.
fn lock_owner(path: &Path) -> Option<String> {
    let pid = std::fs::read_to_string(path).ok()?;
    let pid = pid.trim().to_string();
    (!pid.is_empty()).then_some(pid)
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let Some(opts) = parse_args().map_err(|e| {
        eprintln!("tray-idle-inhibitor: {e}");
        std::process::exit(2);
    })?
    else {
        return Ok(());
    };

    let lock_path = lock_path();
    let _lock = match acquire_lock(&lock_path) {
        Ok(Some(lock)) => Some(lock),
        Ok(None) => {
            let pid = lock_owner(&lock_path)
                .map(|pid| format!(" (pid {pid})"))
                .unwrap_or_default();
            eprintln!("tray-idle-inhibitor: уже запущен{pid}, второй экземпляр не нужен");
            return Ok(());
        }
        Err(e) => {
            eprintln!(
                "tray-idle-inhibitor: {}: {e}; работаю без защиты от дублей",
                lock_path.display()
            );
            None
        }
    };

    let (tx, mut rx) = unbounded_channel();

    // Исходное состояние мира читается один раз — до первого объявления,
    // чтобы иконка с первого кадра совпадала с реальностью.
    let mut playing = opts.auto && media::any_playing().await;
    let color = opts.color();
    let mut core = Core::new(opts.start_on, color);
    core.apply(playing).await;

    let tray = TrayApp {
        state: Inhibit::from_active(core.active()),
        color,
        tx: tx.clone(),
    };
    let handle = tray.spawn().await?;
    core.announced = Inhibit::from_active(core.active());

    // Медиа: подписка на MPRIS, а не опрос. Изменение приходит сигналом.
    if opts.auto {
        let tx = tx.clone();
        tokio::spawn(async move {
            media::watch(move |playing| tx.send(Event::Media(playing)).is_ok()).await;
        });
    }

    // Оформление: правка файлов темы — событие inotify, а не таймер.
    {
        let tx = tx.clone();
        theme_watch::spawn(theme::watch_dirs(opts.color.mode), move || {
            let _ = tx.send(Event::Theme);
        });
    }

    // SIGHUP — ручной хук: перечитать тему и медиа, объявить заново.
    if let Ok(mut hup) = signal(SignalKind::hangup()) {
        let tx = tx.clone();
        tokio::spawn(async move {
            while hup.recv().await.is_some() {
                if tx.send(Event::Resync).is_err() {
                    break;
                }
            }
        });
    }

    loop {
        let Some(ev) = rx.recv().await else { break };
        match ev {
            Event::Toggle => {
                let (manual, suppressed) = toggle_state(core.active(), playing);
                core.manual = manual;
                core.audio_suppressed = suppressed;
                if opts.theme_recheck {
                    core.color = opts.color();
                }
                core.apply(playing).await;
                // Если инхибитор не удалось поднять, ручное состояние не должно врать.
                core.manual = core.active();
            }
            Event::Media(now) => {
                playing = now;
                if opts.theme_recheck {
                    core.color = opts.color();
                }
                core.apply(playing).await;
            }
            Event::Theme => {
                core.color = opts.color();
            }
            Event::Resync => {
                core.color = opts.color();
                // Перечитывание медиа — в отдельной задаче: зависший плеер
                // не должен задерживать клики и объявление темы.
                if opts.auto {
                    let tx = tx.clone();
                    tokio::spawn(async move {
                        let playing = media::any_playing().await;
                        let _ = tx.send(Event::Media(playing));
                    });
                }
                core.apply(playing).await;
            }
            Event::Quit => break,
        }
        core.declare(&handle).await;
    }

    drop(core);
    handle.shutdown().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_lock(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tii-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("tray-idle-inhibitor.lock")
    }

    fn options() -> Options {
        Options {
            auto: true,
            start_on: false,
            theme_recheck: false,
            color: config::Color {
                mode: config::ColorMode::Theme,
                theme: None,
                fg: (255, 255, 255),
            },
        }
    }

    #[test]
    fn media_flags_follow_command_line_order() {
        let mut o = options();
        assert!(apply_flag(&mut o, "--no-auto"));
        assert!(!o.auto);
        assert!(apply_flag(&mut o, "--auto"));
        assert!(o.auto);
        // `--noauto` — тот же отказ под другим именем.
        assert!(apply_flag(&mut o, "--noauto"));
        assert!(!o.auto);
    }

    #[test]
    fn theme_recheck_flag_toggles() {
        let mut o = options();
        assert!(!o.theme_recheck);
        assert!(apply_flag(&mut o, "--theme-recheck"));
        assert!(o.theme_recheck);
        assert!(apply_flag(&mut o, "--no-theme-recheck"));
        assert!(!o.theme_recheck);
        assert!(!apply_flag(&mut o, "--bogus"));
    }

    #[test]
    fn manual_on_always_holds() {
        assert!(want_inhibit(true, false, false));
        assert!(want_inhibit(true, false, true));
        assert!(want_inhibit(true, true, true));
    }

    #[test]
    fn auto_holds_only_while_playing() {
        assert!(want_inhibit(false, true, false));
        assert!(!want_inhibit(false, false, false));
    }

    #[test]
    fn manual_off_suppresses_auto_until_playback_stops() {
        assert!(!want_inhibit(false, true, true));
        assert!(want_inhibit(false, true, false));
    }

    #[test]
    fn toggle_uses_actual_state_not_manual_flag() {
        // Инхибитор держит auto: клик должен выключить и приостановить auto.
        assert_eq!(toggle_state(true, true), (false, true));
        assert_eq!(toggle_state(true, false), (false, false));
        // Инхибитор выключен: клик включает ручной режим.
        assert_eq!(toggle_state(false, true), (true, false));
        assert_eq!(toggle_state(false, false), (true, false));
    }

    #[test]
    fn second_instance_is_rejected() {
        let path = temp_lock("lock");
        let first = acquire_lock(&path)
            .expect("открытие lock-файла")
            .expect("первый экземпляр берёт блокировку");
        assert!(
            matches!(acquire_lock(&path), Ok(None)),
            "второй экземпляр не должен её взять"
        );
        let pid = std::process::id().to_string();
        assert_eq!(lock_owner(&path).as_deref(), Some(pid.as_str()));
        drop(first);
        assert!(
            matches!(acquire_lock(&path), Ok(Some(_))),
            "после завершения блокировка свободна"
        );
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn missing_directory_is_an_error_not_busy() {
        let dir = std::env::temp_dir().join(format!("tii-gone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            acquire_lock(&dir.join("tray-idle-inhibitor.lock")).is_err(),
            "нет каталога — это ошибка, а не «занято»"
        );
    }
}
