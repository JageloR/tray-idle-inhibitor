//! Медиа через MPRIS: событийно, без опроса.
//!
//! Подписываемся на сигналы сессионной шины:
//!   * `PropertiesChanged` у `org.mpris.MediaPlayer2.Player` — сменился
//!     `PlaybackStatus` у уже известного плеера;
//!   * `NameOwnerChanged` в пространстве `org.mpris.MediaPlayer2` — плеер
//!     появился (читаем его статус один раз) или ушёл.
//!
//! На каждое событие считаем агрегат «играет ли хоть что-то» и сообщаем его
//! в канал только при фактической смене. Периодического опроса нет: состояние
//! меняется тогда, когда о нём сообщила шина, а не тогда, когда сработал таймер.
//! Хук `SIGHUP` в `main` перечитывает состояние через `any_playing`.

use futures_util::StreamExt;
use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use zbus::message::Type;
use zbus::zvariant::OwnedValue;
use zbus::{Connection, MatchRule, Message, MessageStream};

const PLAYER_PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER_IFACE: &str = "org.mpris.MediaPlayer2.Player";
const NAME_PREFIX: &str = "org.mpris.MediaPlayer2";
const BUS_NAME: &str = "org.freedesktop.DBus";
const BUS_PATH: &str = "/org/freedesktop/DBus";
const CALL_TIMEOUT: Duration = Duration::from_millis(1500);

/// Диагностику шины печатаем один раз: события могут идти часто, а причина
/// одна и та же — без MPRIS `--auto` работать не может.
static WARNED: AtomicBool = AtomicBool::new(false);

fn warn_once(message: impl std::fmt::Display) {
    if !WARNED.swap(true, Ordering::Relaxed) {
        eprintln!("tray-idle-inhibitor: MPRIS: {message}");
    }
}

/// Играет ли хоть один плеер. Один запрос: при старте и по хуку `SIGHUP`.
pub async fn any_playing() -> bool {
    match Connection::session().await {
        Ok(conn) => aggregate(&read_all(&conn).await),
        Err(e) => {
            warn_once(format!(
                "сессионная шина недоступна ({e}); --auto переподключится"
            ));
            false
        }
    }
}

/// Следить за MPRIS и сообщать агрегат при его смене.
///
/// `notify` возвращает `false`, когда получатель больше не нужен: тогда
/// наблюдение прекращается. При обрыве шины наблюдатель переподключается
/// с паузой: авторежим не должен умирать до перезапуска программы.
pub async fn watch<F>(notify: F)
where
    F: Fn(bool) -> bool + Send + Sync,
{
    let mut backoff = Duration::from_secs(1);
    loop {
        let started = Instant::now();
        match watch_once(&notify).await {
            Ok(()) => return,
            Err(e) => {
                // После долгой успешной работы пауза начинается заново.
                if started.elapsed() > Duration::from_secs(30) {
                    backoff = Duration::from_secs(1);
                }
                eprintln!(
                    "tray-idle-inhibitor: MPRIS: {e}; переподключение через {} с",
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
    F: Fn(bool) -> bool + Send + Sync,
{
    let conn = Connection::session()
        .await
        .map_err(|e| format!("сессионная шина: {e}"))?;

    let props_rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .interface("org.freedesktop.DBus.Properties")
        .map_err(|e| e.to_string())?
        .member("PropertiesChanged")
        .map_err(|e| e.to_string())?
        .path(PLAYER_PATH)
        .map_err(|e| e.to_string())?
        .build();
    let owners_rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .interface(BUS_NAME)
        .map_err(|e| e.to_string())?
        .member("NameOwnerChanged")
        .map_err(|e| e.to_string())?
        .arg0ns(NAME_PREFIX)
        .map_err(|e| e.to_string())?
        .build();

    let mut props = MessageStream::for_match_rule(props_rule, &conn, Some(64))
        .await
        .map_err(|e| format!("подписка PropertiesChanged: {e}"))?;
    let mut owners = MessageStream::for_match_rule(owners_rule, &conn, Some(64))
        .await
        .map_err(|e| format!("подписка NameOwnerChanged: {e}"))?;

    // Читаем состояние после подписки: смена, случившаяся в этом окне, уже
    // попадёт в очередь шины, а не потеряется.
    let mut statuses = read_all(&conn).await;
    let mut last = aggregate(&statuses);
    if !notify(last) {
        return Ok(());
    }

    loop {
        tokio::select! {
            msg = props.next() => match msg {
                Some(Ok(msg)) => handle_properties(&conn, &msg, &mut statuses).await,
                Some(Err(e)) => return Err(format!("сигнал шины: {e}")),
                None => return Err("поток PropertiesChanged закрыт".into()),
            },
            msg = owners.next() => match msg {
                Some(Ok(msg)) => handle_owner(&conn, &msg, &mut statuses).await,
                Some(Err(e)) => return Err(format!("сигнал шины: {e}")),
                None => return Err("поток NameOwnerChanged закрыт".into()),
            },
        }

        let now = aggregate(&statuses);
        if now != last {
            last = now;
            if !notify(now) {
                return Ok(());
            }
        }
    }
}

/// Все известные плееры: уникальное имя соединения → `PlaybackStatus`.
async fn read_all(conn: &Connection) -> HashMap<String, String> {
    let names = match list_players(conn).await {
        Ok(names) => names,
        Err(e) => {
            eprintln!("tray-idle-inhibitor: MPRIS: {e}");
            return HashMap::new();
        }
    };
    let mut statuses = HashMap::new();
    for name in names {
        let Some(owner) = owner_of(conn, &name).await else {
            eprintln!("tray-idle-inhibitor: MPRIS: {name}: владелец не определён");
            continue;
        };
        match status_of(conn, &owner).await {
            Some(status) => {
                statuses.insert(owner, status);
            }
            None => eprintln!("tray-idle-inhibitor: MPRIS: {name}: PlaybackStatus не прочитан"),
        }
    }
    statuses
}

async fn list_players(conn: &Connection) -> Result<Vec<String>, String> {
    let reply = timed(conn.call_method(Some(BUS_NAME), BUS_PATH, Some(BUS_NAME), "ListNames", &()))
        .await
        .ok_or_else(|| "ListNames: нет ответа".to_string())?;
    let names: Vec<String> = reply
        .body()
        .deserialize()
        .map_err(|e| format!("ListNames: {e}"))?;
    Ok(names
        .into_iter()
        .filter(|name| name.starts_with(NAME_PREFIX))
        .collect())
}

async fn owner_of(conn: &Connection, name: &str) -> Option<String> {
    let reply = timed(conn.call_method(
        Some(BUS_NAME),
        BUS_PATH,
        Some(BUS_NAME),
        "GetNameOwner",
        &(name,),
    ))
    .await?;
    reply.body().deserialize().ok()
}

async fn status_of(conn: &Connection, owner: &str) -> Option<String> {
    let reply = timed(conn.call_method(
        Some(owner),
        PLAYER_PATH,
        Some("org.freedesktop.DBus.Properties"),
        "Get",
        &(PLAYER_IFACE, "PlaybackStatus"),
    ))
    .await?;
    let value: OwnedValue = reply.body().deserialize().ok()?;
    String::try_from(value).ok()
}

/// Вызов шины с потолком времени: зависший плеер не должен блокировать
/// обработку остальных событий.
async fn timed<F, T>(call: F) -> Option<T>
where
    F: Future<Output = zbus::Result<T>>,
{
    tokio::time::timeout(CALL_TIMEOUT, call).await.ok()?.ok()
}

async fn handle_properties(
    conn: &Connection,
    msg: &Message,
    statuses: &mut HashMap<String, String>,
) {
    let Some(sender) = msg.header().sender().map(|s| s.to_string()) else {
        return;
    };
    let Ok((iface, changed, invalidated)) =
        msg.body()
            .deserialize::<(String, HashMap<String, OwnedValue>, Vec<String>)>()
    else {
        return;
    };
    if iface != PLAYER_IFACE {
        return;
    }
    if let Some(value) = changed.get("PlaybackStatus") {
        if let Ok(status) = String::try_from(value.clone()) {
            statuses.insert(sender, status);
        }
        return;
    }
    // Плеер вправе инвалидировать свойство вместо передачи значения:
    // перечитываем статус, иначе состояние останется старым.
    if invalidated.iter().any(|p| p == "PlaybackStatus") {
        match status_of(conn, &sender).await {
            Some(status) => {
                statuses.insert(sender, status);
            }
            None => eprintln!(
                "tray-idle-inhibitor: MPRIS: {sender}: PlaybackStatus не перечитан после invalidation"
            ),
        }
    }
}

async fn handle_owner(conn: &Connection, msg: &Message, statuses: &mut HashMap<String, String>) {
    let Ok((name, old, new)) = msg.body().deserialize::<(String, String, String)>() else {
        return;
    };
    if !name.starts_with(NAME_PREFIX) {
        return;
    }
    if !old.is_empty() {
        statuses.remove(&old);
    }
    if !new.is_empty() {
        // `new` из NameOwnerChanged — уже уникальное имя нового владельца,
        // отдельный GetNameOwner не нужен.
        match status_of(conn, &new).await {
            Some(status) => {
                statuses.insert(new, status);
            }
            None => eprintln!(
                "tray-idle-inhibitor: MPRIS: {name}: PlaybackStatus нового владельца не прочитан"
            ),
        }
    }
}

/// Играет ли хоть один плеер из набора.
fn aggregate(statuses: &HashMap<String, String>) -> bool {
    statuses.values().any(|status| status == "Playing")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aggregate_is_true_only_while_some_player_plays() {
        let mut statuses = HashMap::new();
        assert!(!aggregate(&statuses));
        statuses.insert(":1.1".into(), "Paused".into());
        assert!(!aggregate(&statuses));
        statuses.insert(":1.2".into(), "Playing".into());
        assert!(aggregate(&statuses));
        statuses.insert(":1.2".into(), "Stopped".into());
        assert!(!aggregate(&statuses));
    }
}
