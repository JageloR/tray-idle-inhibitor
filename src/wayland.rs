//! Инхибитор idle для wlroots (labwc, sway): своя wayland-поверхность с буфером
//! и `zwp_idle_inhibit_manager_v1.create_inhibitor`.
//!
//! Почему именно так: композитор учитывает инхибитор только для поверхности,
//! у которой привязан буфер и которая закоммичена; пустую поверхность без
//! буфера wlroots пропускает. Waybar вешает инхибитор на поверхность бара
//! (она видимая), нам нужна собственная невидимая: 1×1 прозрачный буфер.

use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::thread::JoinHandle;
use wayland_client::protocol::wl_buffer::WlBuffer;
use wayland_client::protocol::wl_compositor::WlCompositor;
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::protocol::wl_shm::WlShm;
use wayland_client::protocol::wl_shm_pool::WlShmPool;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, QueueHandle};
use wayland_protocols::wp::idle_inhibit::zv1::client::{
    zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1, zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1,
};

#[derive(Default)]
struct State {
    shm: Option<WlShm>,
    compositor: Option<WlCompositor>,
    inhibit_manager: Option<ZwpIdleInhibitManagerV1>,
}

macro_rules! noop_dispatch {
    ($($t:ty),* $(,)?) => {$(
        impl Dispatch<$t, ()> for State {
            fn event(
                _: &mut Self,
                _: &$t,
                _: <$t as wayland_client::Proxy>::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {}
        }
    )*};
}

noop_dispatch!(
    WlShm,
    WlShmPool,
    WlBuffer,
    WlCompositor,
    WlSurface,
    ZwpIdleInhibitManagerV1,
    ZwpIdleInhibitorV1
);

impl Dispatch<WlRegistry, ()> for State {
    fn event(
        state: &mut Self,
        registry: &WlRegistry,
        event: <WlRegistry as wayland_client::Proxy>::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        use wayland_client::protocol::wl_registry::Event;
        let Event::Global {
            name,
            interface,
            version,
        } = event
        else {
            return;
        };
        match interface.as_str() {
            "wl_shm" => {
                // wl_shm требует версию >= 1; 1 достаточно для create_pool/ARGB8888.
                state.shm = Some(registry.bind::<WlShm, _, _>(name, version.clamp(1, 1), qh, ()))
            }
            "wl_compositor" => {
                state.compositor =
                    Some(registry.bind::<WlCompositor, _, _>(name, version.min(4), qh, ()))
            }
            "zwp_idle_inhibit_manager_v1" => {
                state.inhibit_manager = Some(registry.bind::<ZwpIdleInhibitManagerV1, _, _>(
                    name,
                    version.min(1),
                    qh,
                    (),
                ))
            }
            _ => {}
        }
    }
}

/// Держит соединение и невидимую поверхность. Пока объект жив, инхибитор активен.
pub struct Inhibitor {
    conn: Connection,
    _queue: wayland_client::EventQueue<State>,
    _watch: Watch,
    // Держим поверхность и буфер живыми: без них инхибитор потеряет силу.
    _surface: WlSurface,
    _buffer: WlBuffer,
    _inhibitor: ZwpIdleInhibitorV1,
}

struct Watch {
    shutdown: OwnedFd,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        let byte = 1u8;
        unsafe {
            libc::write(self.shutdown.as_raw_fd(), (&byte as *const u8).cast(), 1);
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Inhibitor {
    /// Создать инхибитор. Ошибкой будет отсутствие wayland или протокола.
    /// `on_lost` вызывается из отдельного потока, когда сокет композитора
    /// закрывается (рестарт или падение композитора).
    pub fn new(on_lost: impl FnOnce() + Send + 'static) -> Result<Self, String> {
        let conn = Connection::connect_to_env().map_err(|e| format!("wayland: {e}"))?;
        let mut queue = conn.new_event_queue();
        let qh = queue.handle();
        let mut state = State::default();

        // roundtrip() на Display диспатчит только очередь по умолчанию.
        // Реестр живёт в нашей очереди, поэтому диспатчим её явно.
        let _registry = conn.display().get_registry(&qh, ());
        conn.roundtrip()
            .map_err(|e| format!("wayland roundtrip: {e}"))?;
        conn.flush().map_err(|e| format!("wayland flush: {e}"))?;
        queue
            .roundtrip(&mut state)
            .map_err(|e| format!("wayland dispatch: {e}"))?;

        let shm = state.shm.take().ok_or("композитор не даёт wl_shm")?;
        let compositor = state
            .compositor
            .take()
            .ok_or("композитор не даёт wl_compositor")?;
        let manager = state
            .inhibit_manager
            .take()
            .ok_or("композитор не даёт zwp_idle_inhibit_manager_v1")?;

        let surface = compositor.create_surface(&qh, ());
        let buffer = transparent_1x1(&shm, &qh)?;
        surface.attach(Some(&buffer), 0, 0);
        surface.commit();

        let inhibitor = manager.create_inhibitor(&surface, &qh, ());
        manager.destroy();
        conn.flush().map_err(|e| e.to_string())?;
        // Без roundtrip композитор не увидит привязанный буфер и проигнорирует инхибитор.
        queue
            .roundtrip(&mut state)
            .map_err(|e| format!("wayland dispatch: {e}"))?;

        let (shutdown_read, shutdown_write) = shutdown_pipe().map_err(|e| e.to_string())?;
        let watch_conn = conn.clone();
        let thread = std::thread::Builder::new()
            .name("wayland-watch".into())
            .spawn(move || watch_connection(watch_conn, shutdown_read, on_lost))
            .map_err(|e| format!("wayland watcher: {e}"))?;

        Ok(Self {
            conn,
            _queue: queue,
            _watch: Watch {
                shutdown: shutdown_write,
                thread: Some(thread),
            },
            _surface: surface,
            _buffer: buffer,
            _inhibitor: inhibitor,
        })
    }
}

fn shutdown_pipe() -> std::io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0i32; 2];
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    let read = unsafe { OwnedFd::from_raw_fd(fds[0]) };
    let write = unsafe { OwnedFd::from_raw_fd(fds[1]) };
    Ok((read, write))
}

fn watch_connection(conn: Connection, shutdown: OwnedFd, on_lost: impl FnOnce()) {
    let conn_fd = conn.as_fd().as_raw_fd();
    let shutdown_fd = shutdown.as_raw_fd();
    loop {
        let mut fds = [
            libc::pollfd {
                fd: conn_fd,
                events: libc::POLLRDHUP,
                revents: 0,
            },
            libc::pollfd {
                fd: shutdown_fd,
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        let ret = unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) };
        if ret < 0 {
            if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            on_lost();
            return;
        }
        if fds[1].revents != 0 {
            return;
        }
        if fds[0].revents & (libc::POLLRDHUP | libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0
            || conn.backend().last_error().is_some()
        {
            on_lost();
            return;
        }
    }
}

impl Drop for Inhibitor {
    fn drop(&mut self) {
        self.conn.flush().ok();
    }
}

fn transparent_1x1(shm: &WlShm, qh: &QueueHandle<State>) -> Result<WlBuffer, String> {
    const SIZE: i64 = 4;
    let fd = unsafe { libc::memfd_create(c"tray-idle-inhibitor".as_ptr(), libc::MFD_CLOEXEC) };
    if fd < 0 {
        return Err("memfd_create: не удалось".into());
    }
    if unsafe { libc::ftruncate(fd, SIZE) } != 0 {
        unsafe { libc::close(fd) };
        return Err("ftruncate: не удалось".into());
    }
    let file = unsafe { std::fs::File::from_raw_fd(fd) };
    let pool = shm.create_pool(AsFd::as_fd(&file), SIZE as i32, qh, ());
    // Пиксель уже нулевой: ARGB8888 1×1, stride 4, полностью прозрачный.
    let buffer = pool.create_buffer(
        0,
        1,
        1,
        4,
        wayland_client::protocol::wl_shm::Format::Argb8888,
        qh,
        (),
    );
    pool.destroy();
    Ok(buffer)
}
