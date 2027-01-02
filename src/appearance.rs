//! Follow the desktop's color scheme through the Settings portal.

use std::pin::pin;
use std::time::Duration;

use anyhow::Result;
use zbus::message::Type;
use zbus::{Connection, MatchRule, MessageStream, Variant};

use crate::bus;
use crate::message::{Post, Request};

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const SETTINGS: &str = "org.freedesktop.portal.Settings";
const APPEARANCE: &str = "org.freedesktop.appearance";
const SCHEME: &str = "color-scheme";

/// Start in light mode. A missing or slow portal must never delay the first picture.
pub fn watch(post: Post) {
    let work = move || {
        let bus = zbus::connection::Builder::session().method_timeout(Duration::from_secs(10));
        let _ = zbus::block_on(async {
            follow(&bus.build().await?, |dark| post.send(Request::DarkMode(dark))).await
        });
    };
    let _ = std::thread::Builder::new().name("appearance".into()).stack_size(512 << 10).spawn(work);
}

async fn follow(bus: &Connection, mut tell: impl FnMut(bool) -> bool) -> Result<()> {
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(PORTAL)
        .path(PATH)
        .interface(SETTINGS)
        .member("SettingChanged")
        .add_arg(APPEARANCE)
        .add_arg(SCHEME)
        .build()?;
    // Subscribe first so changes during startup reach us too.
    let mut changes = pin!(MessageStream::for_match_rule(rule, bus, None).await?);
    let mut dark = current(bus).await.unwrap_or(false);
    while tell(dark) {
        let change = bus::next(&mut changes).await?;
        if let Ok((APPEARANCE, SCHEME, value)) =
            change.body().deserialize::<(&str, &str, Variant)>()
        {
            dark = value.downcast::<u32>().ok() == Some(1);
        }
    }
    Ok(())
}

async fn current(bus: &Connection) -> Result<bool> {
    let key = (APPEARANCE, SCHEME);
    let read =
        |method: &'static str| bus.call_method(Some(PORTAL), PATH, Some(SETTINGS), method, &key);
    let reply = match read("ReadOne").await {
        Ok(reply) => reply,
        // Version 1 wraps the result in a second variant. downcast handles both.
        Err(_) => read("Read").await?,
    };
    let body = reply.body();
    let value: Variant = body.deserialize()?;
    Ok(value.downcast::<u32>()? == 1)
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::channel;

    use super::*;
    use crate::bus::tests::{Daemon, connect};

    #[test]
    fn follows_the_portal_from_startup() {
        let Some(daemon) = Daemon::start() else { return };
        let portal = zbus::block_on(connect(&daemon.address));
        zbus::block_on(portal.request_name(PORTAL)).unwrap();
        let address = daemon.address.clone();
        let (send, recv) = channel();
        let mut calls = pin!(MessageStream::from(&portal));
        std::thread::spawn(move || {
            zbus::block_on(async {
                let bus = connect(&address).await;
                let _ = follow(&bus, |dark| send.send(dark).is_ok()).await;
            });
        });
        let next = || recv.recv_timeout(Duration::from_secs(3)).unwrap();
        zbus::block_on(async {
            let call = bus::next(&mut calls).await.unwrap();
            assert_eq!(call.header().member().unwrap().as_str(), "ReadOne");
            assert_eq!(call.body().deserialize::<(&str, &str)>().unwrap(), (APPEARANCE, SCHEME));
            portal.reply(&call.header(), &Variant::from(1u32)).await.unwrap();
        });
        assert!(next());
        for scheme in [2u32, 1, 0, 1, 99] {
            let change = (APPEARANCE, SCHEME, Variant::from(scheme));
            zbus::block_on(portal.emit_signal(
                None::<&str>,
                PATH,
                SETTINGS,
                "SettingChanged",
                &change,
            ))
            .unwrap();
            assert_eq!(next(), scheme == 1);
        }
    }
}
