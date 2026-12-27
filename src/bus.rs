//! What the listeners on D-Bus share.

use std::pin::Pin;

use anyhow::{Context, Result};
use futures_core::Stream;
use zbus::{Message, MessageStream};

pub const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

/// Sleeps until the next message. An error means that the bus is gone.
pub async fn next(messages: &mut Pin<&mut MessageStream>) -> Result<Message> {
    let message = std::future::poll_fn(|context| messages.as_mut().poll_next(context)).await;
    Ok(message.context("the bus is gone")??)
}

#[cfg(test)]
pub mod tests {
    use std::io::{BufRead, BufReader};
    use std::process::{Child, Command, Stdio};

    use zbus::Connection;

    /// A bus of our own, so that no test touches the user's screen or players.
    pub struct Daemon {
        process: Child,
        pub address: String,
    }

    impl Daemon {
        /// None where there is no `dbus-daemon`.
        pub fn start() -> Option<Daemon> {
            let mut process = Command::new("dbus-daemon")
                .args(["--session", "--nofork", "--nopidfile", "--print-address"])
                .stdout(Stdio::piped())
                .spawn()
                .ok()?;
            let mut address = String::new();
            BufReader::new(process.stdout.take()?).read_line(&mut address).ok()?;
            Some(Daemon { process, address: address.trim().to_owned() })
        }
    }

    impl Drop for Daemon {
        fn drop(&mut self) {
            let _ = self.process.kill();
            let _ = self.process.wait();
        }
    }

    pub async fn connect(address: &str) -> Connection {
        zbus::connection::Builder::address(address).build().await.unwrap()
    }
}
