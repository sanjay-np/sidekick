//! Is the screen locked? Asked of logind, which the desktops keep informed.

use std::collections::HashMap;
use std::pin::pin;
use std::time::Duration;

use anyhow::{Result, ensure};
use zbus::message::Type;
use zbus::{Connection, MatchRule, MessageStream, OwnedObjectPath, OwnedVariant, Variant};

use crate::bus::{self, PROPERTIES};
use crate::message::{Post, Request};

const LOGIND: &str = "org.freedesktop.login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";
const SESSION: &str = "org.freedesktop.login1.Session";
const USER: &str = "org.freedesktop.login1.User";

/// Sends `Request::Locked` on every change, and at the start if the screen is locked already.
/// Without logind nothing happens.
pub fn watch(post: Post) {
    let work = move || {
        let mut locked = false;
        let mut tell = |now| {
            let news = now != locked;
            locked = now;
            !news || post.send(Request::Locked(now))
        };
        let bus = zbus::connection::Builder::system().method_timeout(Duration::from_secs(20));
        let session = std::env::var("XDG_SESSION_ID").ok();
        let _ = zbus::block_on(async { follow(&bus.build().await?, session, &mut tell).await });
        // If logind is gone, nobody would tell her that the screen is open again.
        tell(false);
    };
    // Without a thread it is as without logind.
    let _ = std::thread::Builder::new().name("lock".into()).stack_size(512 << 10).spawn(work);
}

/// Calls `tell` with the present state and every later one until it returns false.
async fn follow(
    bus: &Connection,
    session: Option<String>,
    tell: &mut impl FnMut(bool) -> bool,
) -> Result<()> {
    let session = find_session(bus, session).await?;
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(LOGIND)
        .path(&session)
        .interface(PROPERTIES)
        .member("PropertiesChanged")
        .add_arg(SESSION)
        .build()?;
    // Listening comes before asking, so that no change gets lost in between.
    let mut changes = pin!(MessageStream::for_match_rule(rule, bus, None).await?);
    let mut locked = property(bus, &session, SESSION, "LockedHint").await?;
    while tell(locked) {
        let change = bus::next(&mut changes).await?;
        let body = change.body();
        let (_, new, stale): (&str, HashMap<&str, Variant>, Vec<&str>) = body.deserialize()?;
        if let Some(value) = new.get("LockedHint") {
            locked = value.downcast_ref()?;
        } else if stale.contains(&"LockedHint") {
            locked = property(bus, &session, SESSION, "LockedHint").await?;
        }
    }
    Ok(())
}

/// The session she is shown in: the one she was started from if it is at the screen, and not over
/// ssh say. Services have none or an old one: then the user's graphical session.
async fn find_session(bus: &Connection, id: Option<String>) -> Result<OwnedObjectPath> {
    if let Some(id) = id
        && let Ok(session) = object(bus, "GetSession", &id).await
        && let Ok((seat, _)) =
            property::<(String, OwnedObjectPath)>(bus, &session, SESSION, "Seat").await
        && !seat.is_empty()
        && property::<String>(bus, &session, SESSION, "State").await.is_ok_and(|s| s != "closing")
    {
        return Ok(session);
    }
    let user = object(bus, "GetUser", &rustix::process::getuid().as_raw()).await?;
    let (id, session): (String, _) = property(bus, &user, USER, "Display").await?;
    ensure!(!id.is_empty(), "no graphical session");
    Ok(session)
}

async fn object<A>(bus: &Connection, method: &str, about: &A) -> Result<OwnedObjectPath>
where
    A: serde::Serialize + zbus::DynamicType,
{
    let path = "/org/freedesktop/login1";
    let reply = bus.call_method(Some(LOGIND), path, Some(MANAGER), method, about).await?;
    Ok(reply.body().deserialize()?)
}

async fn property<T>(
    bus: &Connection,
    object: &OwnedObjectPath,
    interface: &str,
    name: &str,
) -> Result<T>
where
    T: TryFrom<OwnedVariant>,
    T::Error: Into<zbus::Error>,
{
    let about = (interface, name);
    let reply = bus.call_method(Some(LOGIND), object, Some(PROPERTIES), "Get", &about).await?;
    let value: OwnedVariant = reply.body().deserialize()?;
    Ok(value.try_into().map_err(Into::into)?)
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{Receiver, channel};

    use zbus::ObjectPath;

    use super::*;
    use crate::bus::tests::{Daemon, connect};

    /// A bus with a pretended logind.
    struct Bus(Daemon);

    impl Bus {
        /// None where there is no `dbus-daemon`.
        fn start() -> Option<Bus> {
            let bus = Bus(Daemon::start()?);
            let (ready, wait) = channel();
            let address = bus.0.address.clone();
            std::thread::spawn(move || {
                zbus::block_on(async {
                    let logind = connect(&address).await;
                    logind.request_name(LOGIND).await.unwrap();
                    ready.send(()).unwrap();
                    let _ = pretend(&logind).await;
                });
            });
            wait.recv().unwrap();
            Some(bus)
        }

        /// What `follow` tells about this session.
        fn follow(&self, session: Option<&str>) -> Receiver<Option<bool>> {
            let (sender, told) = channel();
            let (address, session) = (self.0.address.clone(), session.map(str::to_owned));
            std::thread::spawn(move || {
                let mut tell = |locked| sender.send(Some(locked)).is_ok();
                let _ = zbus::block_on(async {
                    follow(&connect(&address).await, session, &mut tell).await
                });
                let _ = sender.send(None);
            });
            told
        }

        /// Has the pretended logind do something.
        fn order(&self, order: &str) {
            zbus::block_on(async {
                let bus = connect(&self.0.address).await;
                bus.call_method(Some(LOGIND), "/", None::<&str>, order, &()).await.unwrap();
            });
        }
    }

    async fn pretend(bus: &Connection) -> Result<()> {
        let mut calls = pin!(MessageStream::from(bus));
        let mut locked = false;
        loop {
            let call = bus::next(&mut calls).await?;
            let header = call.header();
            let path = header.path().map(ToString::to_string).unwrap_or_default();
            let body = call.body();
            let changed = |new: HashMap<&'static str, Variant<'static>>,
                           stale: Vec<&'static str>| async move {
                let path = "/session/screen";
                let news = (SESSION, new, stale);
                bus.emit_signal(None::<&str>, path, PROPERTIES, "PropertiesChanged", &news).await
            };
            match header.member().map(|member| member.as_str()) {
                Some("GetSession") => match body.deserialize::<&str>()? {
                    id @ ("ssh" | "screen" | "closing") => {
                        let session = ObjectPath::try_from(format!("/session/{id}"))?;
                        bus.reply(&header, &session).await?;
                    }
                    _ => bus.reply_error(&header, "org.example.None", &"none").await?,
                },
                Some("GetUser") => bus.reply(&header, &ObjectPath::try_from("/user")?).await?,
                Some("Get") => {
                    let object = |path: &'static str| ObjectPath::from_static_str_unchecked(path);
                    let (_, name): (&str, &str) = body.deserialize()?;
                    let value = match (name, path.as_str()) {
                        ("Display", _) => Variant::from(("screen", object("/session/screen"))),
                        ("Seat", "/session/ssh") => Variant::from(("", object("/"))),
                        ("Seat", _) => Variant::from(("seat0", object("/seat"))),
                        ("State", "/session/closing") => Variant::from("closing"),
                        ("State", _) => Variant::from("active"),
                        ("LockedHint", "/session/screen") => Variant::from(locked),
                        _ => Variant::from("nonsense"),
                    };
                    bus.reply(&header, &value).await?;
                }
                Some(order @ ("Lock" | "Unlock" | "Hint" | "Other" | "Nonsense")) => {
                    locked = match order {
                        "Lock" | "Hint" => true,
                        "Unlock" => false,
                        _ => locked,
                    };
                    match order {
                        "Hint" => changed(HashMap::new(), vec!["LockedHint"]).await?,
                        "Other" => {
                            changed(HashMap::from([("Active", true.into())]), vec![]).await?
                        }
                        "Nonsense" => {
                            changed(HashMap::from([("LockedHint", "?".into())]), vec![]).await?;
                        }
                        _ => {
                            let new = HashMap::from([("LockedHint", locked.into())]);
                            changed(new, vec![]).await?;
                        }
                    }
                    bus.reply(&header, &()).await?;
                }
                _ => {}
            }
        }
    }

    const SOON: Duration = Duration::from_secs(10);

    #[test]
    fn changes_are_told() {
        let Some(bus) = Bus::start() else { return };
        // From a service, over ssh, and with a number from an earlier session.
        for id in [None, Some("screen"), Some("ssh"), Some("closing"), Some("17")] {
            let told = bus.follow(id);
            assert_eq!(told.recv_timeout(SOON), Ok(Some(false)), "{id:?}");
            for (order, locked) in [("Lock", true), ("Unlock", false), ("Hint", true)] {
                bus.order(order);
                assert_eq!(told.recv_timeout(SOON), Ok(Some(locked)), "{id:?} {order}");
            }
            // Locked already when she starts.
            assert_eq!(bus.follow(id).recv_timeout(SOON), Ok(Some(true)));
            bus.order("Unlock");
            assert_eq!(told.recv_timeout(SOON), Ok(Some(false)));
        }
    }

    #[test]
    fn it_ends_quietly() {
        let Some(bus) = Bus::start() else { return };
        let told = bus.follow(None);
        assert_eq!(told.recv_timeout(SOON), Ok(Some(false)));
        bus.order("Other");
        assert_eq!(told.recv_timeout(SOON), Ok(Some(false)));
        bus.order("Nonsense");
        assert_eq!(told.recv_timeout(SOON), Ok(None));
        let told = bus.follow(None);
        assert_eq!(told.recv_timeout(SOON), Ok(Some(false)));
        drop(bus);
        assert_eq!(told.recv_timeout(SOON), Ok(None));
    }
}
