mod config;
mod icons;
mod locale;
mod logind;
mod media;
mod wayland;

use icons::Rgb;
use ksni::menu::StandardItem;
use ksni::{Handle, Icon, MenuItem, ToolTip, Tray, TrayMethods};
use tokio::signal::unix::{signal, SignalKind};
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};
use tokio::time::{sleep, Duration};
use tray_common::Theme;

/// Итоговые настройки запуска: конфиг, поверх него флаги командной строки.
struct Options {
    auto: bool,
    start_on: bool,
    theme_recheck: bool,
    theme: Theme,
}

impl Options {
    fn color(&self) -> Rgb {
        self.theme.icon_color()
    }
}

/// `--help`/`--auto` поверх значений из файлов.
fn base_options() -> Options {
    let cfg = config::load();
    let theme = Theme::new(
        tray_common::Xdg::from_env(),
        cfg.color.mode.into(),
        cfg.color.fg.into(),
    )
    .with_name(cfg.color.theme.clone());
    Options {
        auto: cfg.auto,
        start_on: cfg.start_on,
        theme_recheck: cfg.theme_recheck,
        theme,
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
                let panel = opts.theme.panel_background().unwrap_or(Rgb::TEXT_ON_LIGHT);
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
                    panel.r,
                    panel.g,
                    panel.b,
                    locale::tr("контраст", "contrast"),
                    panel.contrast(color)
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
    /// Система проснулась после сна.
    Resume,
    /// logind перезапустился: старый инхибитор больше не действует.
    LogindRestarted,
    /// Wayland-соединение или композитор пропали.
    WaylandLost(String),
    /// Плановая попытка вернуть wayland-инхибитор.
    WaylandRetry,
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Backends {
    wayland: bool,
    logind: bool,
}

fn on_off(value: bool) -> &'static str {
    if value {
        locale::tr("вкл", "on")
    } else {
        locale::tr("выкл", "off")
    }
}

struct TrayApp {
    state: Inhibit,
    backends: Backends,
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

    fn backend_summary(&self) -> String {
        format!(
            "wayland: {}, logind: {}",
            on_off(self.backends.wayland),
            on_off(self.backends.logind)
        )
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
                "{}\n{}\n{}",
                self.label(),
                self.backend_summary(),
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
            MenuItem::Standard(StandardItem {
                label: self.backend_summary(),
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

/// Оба инхибитора вместе: wayland закрывает сессионный idle (экран, DPMS),
/// logind — системное `IdleAction`; это разные механизмы, не дубли. Отпускаем
/// синхронно.
struct Hold {
    wayland: Option<wayland::Inhibitor>,
    logind: Option<logind::LogindInhibitor>,
}

impl Hold {
    fn is_empty(&self) -> bool {
        self.wayland.is_none() && self.logind.is_none()
    }

    async fn refresh_logind(&mut self) {
        self.logind = acquire_logind().await;
    }

    fn clear_wayland(&mut self) {
        self.wayland = None;
    }

    async fn refresh_wayland(&mut self, tx: &UnboundedSender<Event>) {
        self.wayland = acquire_wayland(tx.clone());
    }
}

fn acquire_wayland(tx: UnboundedSender<Event>) -> Option<wayland::Inhibitor> {
    match wayland::Inhibitor::new(move || {
        let _ = tx.send(Event::WaylandLost("wayland connection closed".into()));
    }) {
        Ok(i) => Some(i),
        Err(e) => {
            eprintln!("tray-idle-inhibitor: wayland-инхибитор недоступен: {e}");
            None
        }
    }
}

async fn acquire_logind() -> Option<logind::LogindInhibitor> {
    match logind::LogindInhibitor::acquire(
        "tray-idle-inhibitor",
        locale::tr(
            "Инхибитор сна включён пользователем",
            "Sleep inhibitor enabled by the user",
        ),
    )
    .await
    {
        Ok(i) => Some(i),
        Err(e) => {
            eprintln!("tray-idle-inhibitor: logind-инхибитор недоступен: {e}");
            None
        }
    }
}

async fn acquire(tx: UnboundedSender<Event>) -> Option<Hold> {
    let wayland = acquire_wayland(tx);
    let logind = acquire_logind().await;
    if wayland.is_none() && logind.is_none() {
        return None;
    }
    Some(Hold { wayland, logind })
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

/// Следующая пауза переподключения Wayland: 1 → 2 → … → 60 с.
fn next_wayland_backoff(current: Duration) -> Duration {
    current.saturating_mul(2).min(Duration::from_secs(60))
}

/// Привести состояние к want: поднять оба инхибитора или снять.
async fn sync_holder(holder: &mut Option<Hold>, want: bool, tx: UnboundedSender<Event>) {
    match (want, holder.is_some()) {
        (true, false) => *holder = acquire(tx).await,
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
    tx: UnboundedSender<Event>,
    /// Пауза до следующей попытки переподключения wayland.
    wayland_backoff: Duration,
    /// Таймер WaylandRetry уже запущен.
    wayland_retry_scheduled: bool,
    /// В этой сессии wayland-инхибитор уже работал; без этого не долбимся
    /// в композитор без протокола (например, GNOME).
    wayland_ever_active: bool,
    /// Что уже объявлено: иконка и подпись строятся только из этих значений.
    announced_backends: Backends,
    /// Текущий цвет: читается при старте, по хуку темы и, если включён
    /// `theme_recheck`, перед объявлением состояния.
    color: Rgb,
    /// Что уже объявлено: иконка и подпись строятся только из этих значений.
    announced: Inhibit,
    announced_color: Rgb,
}

impl Core {
    fn new(start_on: bool, color: Rgb, tx: UnboundedSender<Event>) -> Self {
        Self {
            manual: start_on,
            audio_suppressed: false,
            holder: None,
            tx,
            wayland_backoff: Duration::from_secs(1),
            wayland_retry_scheduled: false,
            wayland_ever_active: false,
            announced_backends: Backends::default(),
            color,
            announced: Inhibit::Idle,
            announced_color: color,
        }
    }

    fn active(&self) -> bool {
        self.holder.is_some()
    }

    fn backends(&self) -> Backends {
        self.holder
            .as_ref()
            .map_or(Backends::default(), |holder| Backends {
                wayland: holder.wayland.is_some(),
                logind: holder.logind.is_some(),
            })
    }

    /// Исполнить решение: поднять оба инхибитора или отпустить.
    async fn apply(&mut self, playing: bool) {
        // `playing` — агрегат «играет ли хоть один плеер», а не статус
        // отдельного плеера: пауза одного из нескольких не снимает подавление.
        if !playing {
            self.audio_suppressed = false;
        }
        let want = want_inhibit(self.manual, playing, self.audio_suppressed);
        sync_holder(&mut self.holder, want, self.tx.clone()).await;
        if self.backends().wayland {
            self.wayland_ever_active = true;
        }
        if want {
            self.schedule_wayland_retry();
        }
    }

    /// Запланировать одну попытку вернуть wayland-инхибитор, если он уже
    /// работал в этой сессии и сейчас отсутствует.
    fn schedule_wayland_retry(&mut self) {
        if self.wayland_retry_scheduled || !self.wayland_ever_active {
            return;
        }
        let Some(holder) = self.holder.as_ref() else {
            return;
        };
        if holder.wayland.is_some() {
            return;
        }
        let delay = self.wayland_backoff;
        self.wayland_retry_scheduled = true;
        let tx = self.tx.clone();
        tokio::spawn(async move {
            sleep(delay).await;
            let _ = tx.send(Event::WaylandRetry);
        });
        self.wayland_backoff = next_wayland_backoff(delay);
    }

    /// Снять заведомо мёртвый wayland-инхибитор после обрыва и попробовать
    /// подключиться заново. Очистка обязательна до `retry_wayland`: иначе
    /// guard «wayland уже есть» примет stale-объект за здоровый.
    async fn wayland_lost(&mut self) {
        if let Some(holder) = self.holder.as_mut() {
            holder.clear_wayland();
        }
        self.retry_wayland().await;
    }

    /// Попробовать вернуть wayland-инхибитор после обрыва, сохранив
    /// logind-инхибитор. При неудаче планируется следующая попытка с
    /// нарастающей паузой — композитор может подняться не сразу.
    async fn retry_wayland(&mut self) {
        let Some(holder) = self.holder.as_mut() else {
            self.wayland_backoff = Duration::from_secs(1);
            return;
        };
        if holder.wayland.is_some() {
            self.wayland_ever_active = true;
            self.wayland_backoff = Duration::from_secs(1);
            return;
        }
        // Соединение с композитором могло оборваться при его перезапуске:
        // пересоздаём wayland-инхибитор, logind-инхибитор не трогаем.
        holder.refresh_wayland(&self.tx).await;
        if holder.wayland.is_some() {
            self.wayland_ever_active = true;
            self.wayland_backoff = Duration::from_secs(1);
            return;
        }
        if holder.is_empty() {
            self.holder = None;
            return;
        }
        self.schedule_wayland_retry();
    }

    /// Пересоздать logind-инхибитор после пробуждения/перезапуска logind,
    /// сохранив wayland-инхибитор, если он ещё жив.
    async fn refresh_logind(&mut self) {
        let Some(holder) = self.holder.as_mut() else {
            return;
        };
        holder.refresh_logind().await;
        if holder.is_empty() {
            self.holder = None;
        }
    }

    /// Объявить фактическое состояние. Тема перечитывается здесь — перед
    /// объявлением, а не по таймеру. Если ничего не изменилось, объявления нет.
    async fn declare(&mut self, handle: &Handle<TrayApp>) {
        let state = Inhibit::from_active(self.active());
        let backends = self.backends();
        if state == self.announced
            && self.color == self.announced_color
            && backends == self.announced_backends
        {
            return;
        }
        self.announced = state;
        self.announced_color = self.color;
        self.announced_backends = backends;
        let color = self.color;
        handle
            .update(move |t: &mut TrayApp| {
                t.state = state;
                t.backends = backends;
                t.color = color;
            })
            .await;
    }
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

    let lock_path = tray_common::lock_path("tray-idle-inhibitor");
    let _lock = match tray_common::acquire(&lock_path) {
        Ok(Some(lock)) => Some(lock),
        Ok(None) => {
            let pid = tray_common::owner(&lock_path)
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
    let mut core = Core::new(opts.start_on, color, tx.clone());
    core.apply(playing).await;

    let tray = TrayApp {
        state: Inhibit::from_active(core.active()),
        backends: core.backends(),
        color,
        tx: tx.clone(),
    };
    let handle = tray.spawn().await?;
    core.announced = Inhibit::from_active(core.active());
    core.announced_backends = core.backends();

    // Медиа: подписка на MPRIS, а не опрос. Изменение приходит сигналом.
    if opts.auto {
        let tx = tx.clone();
        tokio::spawn(async move {
            media::watch(move |playing| tx.send(Event::Media(playing)).is_ok()).await;
        });
    }

    // Питание: PrepareForSleep и перезапуск logind. После сна медиа могло
    // измениться, а после рестарта logind старый fd уже не держит инхибитор.
    {
        let tx = tx.clone();
        tokio::spawn(async move {
            logind::watch(move |event| {
                let event = match event {
                    logind::PowerEvent::Resume => Event::Resume,
                    logind::PowerEvent::Restarted => Event::LogindRestarted,
                };
                tx.send(event).is_ok()
            })
            .await;
        });
    }

    // Оформление: правка файлов темы — событие inotify, а не таймер.
    let _theme_watcher = {
        let tx = tx.clone();
        let watch_theme = opts.theme.clone();
        match tray_common::watch::spawn_with_health(
            move || watch_theme.watch_dirs(),
            move || {
                let _ = tx.send(Event::Theme);
            },
            |error| eprintln!("tray-idle-inhibitor: наблюдение за темой: {error}"),
        ) {
            Ok(watcher) => Some(watcher),
            Err(e) => {
                eprintln!(
                    "tray-idle-inhibitor: наблюдение за темой не запущено: {e}; \
                     SIGHUP перечитывает тему вручную"
                );
                None
            }
        }
    };

    fn request_media_snapshot(tx: &UnboundedSender<Event>, auto: bool) {
        if !auto {
            return;
        }
        let tx = tx.clone();
        tokio::spawn(async move {
            let playing = media::any_playing().await;
            let _ = tx.send(Event::Media(playing));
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
                request_media_snapshot(&tx, opts.auto);
                core.retry_wayland().await;
                core.apply(playing).await;
            }
            Event::Resume => {
                core.color = opts.color();
                // Существующий logind-fd переживает suspend; пересоздаём его
                // только по NameOwnerChanged, когда logind действительно
                // перезапустился.
                request_media_snapshot(&tx, opts.auto);
                core.apply(playing).await;
            }
            Event::LogindRestarted => {
                core.refresh_logind().await;
                core.apply(playing).await;
            }
            Event::WaylandLost(reason) => {
                eprintln!("tray-idle-inhibitor: wayland-соединение потеряно: {reason}");
                core.wayland_lost().await;
                core.apply(playing).await;
            }
            Event::WaylandRetry => {
                core.wayland_retry_scheduled = false;
                core.retry_wayland().await;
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

    fn options() -> Options {
        Options {
            auto: true,
            start_on: false,
            theme_recheck: false,
            theme: Theme::new(
                tray_common::Xdg::empty(),
                config::ColorMode::Theme.into(),
                Rgb::TEXT_ON_DARK,
            ),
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
    fn wayland_backoff_doubles_up_to_cap() {
        assert_eq!(
            next_wayland_backoff(Duration::from_secs(1)),
            Duration::from_secs(2)
        );
        assert_eq!(
            next_wayland_backoff(Duration::from_secs(30)),
            Duration::from_secs(60)
        );
        assert_eq!(
            next_wayland_backoff(Duration::from_secs(60)),
            Duration::from_secs(60)
        );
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
}
