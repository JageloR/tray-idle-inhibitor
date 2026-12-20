//! Инхибитор idle через logind: `org.freedesktop.login1.Manager.Inhibit("idle", …)`.
//!
//! Зачем в дополнение к wayland-инхибитору: `systemd-inhibit --list` и
//! системное idle-действие logind ориентируются на `BlockInhibited`, а не на
//! wayland-поверхность. Инхибитор живёт, пока открыт файловый дескриптор,
//! который вернул D-Bus; закрыли fd — инхибитор снят.
//!
//! Наблюдатель за `PrepareForSleep` и перезапуском logind нужен, чтобы после
//! пробуждения или `systemctl restart systemd-logind` пересоздать инхибитор:
//! старый fd переживает suspend, но не перезапуск менеджера.

use futures_util::StreamExt;
use std::os::fd::{AsRawFd, OwnedFd};
use std::time::{Duration, Instant};
use zbus::message::Type;
use zbus::zvariant::OwnedFd as ZOwnedFd;
use zbus::{Connection, MatchRule, Message, MessageStream};

/// Держит logind-инхибитор. Пока объект жив, `BlockInhibited` содержит `idle`.
pub struct LogindInhibitor {
    /// fd держим только ради удержания блокировки.
    fd: OwnedFd,
}

// OwnedFd — Send; соединение не храним, оно нужно только на время вызова.
unsafe impl Send for LogindInhibitor {}

impl LogindInhibitor {
    pub async fn acquire(who: &str, why: &str) -> Result<Self, String> {
        let conn = zbus::Connection::system()
            .await
            .map_err(|e| format!("system bus: {e}"))?;

        let reply = conn
            .call_method(
                Some("org.freedesktop.login1"),
                "/org/freedesktop/login1",
                Some("org.freedesktop.login1.Manager"),
                "Inhibit",
                &("idle", who, why, "block"),
            )
            .await
            .map_err(|e| format!("Inhibit: {e}"))?;

        let fd: ZOwnedFd = reply
            .body()
            .deserialize()
            .map_err(|e| format!("Inhibit fd: {e}"))?;
        let owned: OwnedFd = fd.into();
        // sanity: дескриптор должен быть валиден, иначе блокировка не держится
        if unsafe { libc::fcntl(owned.as_raw_fd(), libc::F_GETFD) } < 0 {
            return Err("Inhibit вернул невалидный fd".into());
        }
        Ok(Self { fd: owned })
    }
}

impl Drop for LogindInhibitor {
    fn drop(&mut self) {
        // Закрытие fd и есть снятие блокировки; флаг лишь для читаемости намерения.
        let _ = self.fd.as_raw_fd();
    }
}

/// События питания, на которые приложению стоит отреагировать.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerEvent {
    /// Система проснулась (`PrepareForSleep(false)`).
    Resume,
    /// logind появился на системной шине заново (`NameOwnerChanged`).
    Restarted,
}

/// Следить за `PrepareForSleep` и перезапуском logind.
///
/// `notify` возвращает `false`, когда получатель больше не нужен. При обрыве
/// системной шины наблюдатель переподключается с паузой.
pub async fn watch(notify: impl Fn(PowerEvent) -> bool + Send + Sync) {
    let mut backoff = Duration::from_secs(1);
    loop {
        let started = Instant::now();
        match watch_once(&notify).await {
            Ok(()) => return,
            Err(e) => {
                if started.elapsed() > Duration::from_secs(30) {
                    backoff = Duration::from_secs(1);
                }
                eprintln!(
                    "tray-idle-inhibitor: logind: {e}; переподключение через {} с",
                    backoff.as_secs()
                );
            }
        }
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(Duration::from_secs(60));
    }
}

async fn watch_once<F>(notify: &F) -> Result<(), String>
where
    F: Fn(PowerEvent) -> bool + Send + Sync,
{
    let conn = Connection::system()
        .await
        .map_err(|e| format!("системная шина: {e}"))?;

    let sleep_rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .interface("org.freedesktop.login1.Manager")
        .map_err(|e| e.to_string())?
        .member("PrepareForSleep")
        .map_err(|e| e.to_string())?
        .path("/org/freedesktop/login1")
        .map_err(|e| e.to_string())?
        .build();
    let owner_rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .interface("org.freedesktop.DBus")
        .map_err(|e| e.to_string())?
        .member("NameOwnerChanged")
        .map_err(|e| e.to_string())?
        .arg(0, "org.freedesktop.login1")
        .map_err(|e| e.to_string())?
        .build();

    let mut sleep = MessageStream::for_match_rule(sleep_rule, &conn, Some(16))
        .await
        .map_err(|e| format!("подписка PrepareForSleep: {e}"))?;
    let mut owners = MessageStream::for_match_rule(owner_rule, &conn, Some(16))
        .await
        .map_err(|e| format!("подписка NameOwnerChanged: {e}"))?;

    loop {
        tokio::select! {
            msg = sleep.next() => match msg {
                Some(Ok(msg)) => {
                    if !handle_sleep(&msg, notify)? {
                        return Ok(());
                    }
                }
                Some(Err(e)) => return Err(format!("сигнал PrepareForSleep: {e}")),
                None => return Err("поток PrepareForSleep закрыт".into()),
            },
            msg = owners.next() => match msg {
                Some(Ok(msg)) => {
                    if !handle_owner(&msg, notify)? {
                        return Ok(());
                    }
                }
                Some(Err(e)) => return Err(format!("сигнал NameOwnerChanged: {e}")),
                None => return Err("поток NameOwnerChanged закрыт".into()),
            },
        }
    }
}

fn handle_sleep<F>(msg: &Message, notify: &F) -> Result<bool, String>
where
    F: Fn(PowerEvent) -> bool + Send + Sync,
{
    let Ok((before,)) = msg.body().deserialize::<(bool,)>() else {
        return Ok(true);
    };
    if !before {
        return Ok(notify(PowerEvent::Resume));
    }
    Ok(true)
}

fn handle_owner<F>(msg: &Message, notify: &F) -> Result<bool, String>
where
    F: Fn(PowerEvent) -> bool + Send + Sync,
{
    let Ok((name, _old, new)) = msg.body().deserialize::<(String, String, String)>() else {
        return Ok(true);
    };
    if name == "org.freedesktop.login1" && !new.is_empty() {
        return Ok(notify(PowerEvent::Restarted));
    }
    Ok(true)
}
