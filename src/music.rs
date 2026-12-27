//! Does any media player play? Asked of the players themselves, which speak MPRIS on the session
//! bus.
//!
//! Only whether they play is read. What they play is nobody's business: players send title and
//! artist along with other news, and those are skipped without a look.

use std::collections::HashMap;
use std::num::NonZeroU32;
use std::pin::pin;

use anyhow::Result;
use serde::Deserialize;
use zbus::message::Type;
use zbus::names::OwnedUniqueName;
use zbus::{Connection, MatchRule, Message, MessageStream};

use crate::bus::{self, PROPERTIES};
use crate::message::{Post, Request};

const PLAYERS: &str = "org.mpris.MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const OBJECT: &str = "/org/mpris/MediaPlayer2";
const BUS: &str = "org.freedesktop.DBus";
const BUS_OBJECT: &str = "/org/freedesktop/DBus";

/// Sends `Request::Music` whenever music begins or ends, and at the start if it plays already.
/// Players with one of `ignore` in their name don't count. Without a session bus nothing happens.
pub fn watch(post: Post, ignore: &[String]) {
    let ignore = Ignored::new(ignore);
    let work = move || {
        let mut playing = false;
        let mut tell = |now| {
            let news = now != playing;
            playing = now;
            !news || post.send(Request::Music(now))
        };
        let bus = zbus::connection::Builder::session();
        let _ = zbus::block_on(async { follow(&bus.build().await?, ignore, &mut tell).await });
        // If the bus is gone, nobody would tell her that the music is over.
        tell(false);
    };
    // Without a thread it is as without players.
    let _ = std::thread::Builder::new().name("music".into()).stack_size(512 << 10).spawn(work);
}

/// Calls `tell` with whether anything plays after every message, until it returns false.
///
/// Nothing in here waits for an answer. Questions are sent off, and the answers come in among all
/// other messages, so a player that hangs holds up nobody.
async fn follow(
    bus: &Connection,
    ignore: Ignored,
    tell: &mut impl FnMut(bool) -> bool,
) -> Result<()> {
    let mut messages = pin!(MessageStream::from(bus));
    let mut band = Band { bus, ignore, players: HashMap::new(), asked: HashMap::new() };
    // Listening comes before asking, so that no change gets lost in between.
    let signal = |sender: &'static str| MatchRule::builder().msg_type(Type::Signal).path(sender);
    let coming = signal(BUS_OBJECT).sender(BUS).interface(BUS).member("NameOwnerChanged");
    let changing = signal(OBJECT).interface(PROPERTIES).member("PropertiesChanged");
    for rule in [coming.arg0ns(PLAYERS).build()?, changing.add_arg(PLAYER).build()?] {
        band.ask_bus("AddMatch", &rule.to_string(), None).await?;
    }
    band.ask_bus("ListNames", &(), Some(Question::Names)).await?;
    loop {
        let message = bus::next(&mut messages).await?;
        // Nonsense from one player is no reason to stop listening to the others. If the bus is
        // gone, the next message tells.
        let _ = band.hear(&message).await;
        if !tell(band.players.values().any(|player| player.playing)) {
            return Ok(());
        }
    }
}

/// Which players don't count.
struct Ignored(Vec<String>);

impl Ignored {
    fn new(names: &[String]) -> Ignored {
        // An empty one would be in every name.
        Ignored(names.iter().filter(|name| !name.is_empty()).map(|n| n.to_lowercase()).collect())
    }

    /// Is this the bus name of a player that counts?
    fn allows(&self, name: &str) -> bool {
        let Some(name) = name.strip_prefix(PLAYERS).and_then(|name| name.strip_prefix('.')) else {
            return false;
        };
        let name = name.to_lowercase();
        // `playerctld` only repeats what the others say.
        name != "playerctld" && !self.0.iter().any(|ignored| name.contains(ignored))
    }
}

struct Player {
    /// The connection behind the name. Signals carry only this, and one may have several names.
    owner: OwnedUniqueName,
    playing: bool,
    /// It has been asked and not answered yet, and has to be asked again after that. This way a
    /// player that never answers collects no questions.
    asked: bool,
    again: bool,
}

/// What an answer is about.
enum Question {
    Names,
    Owner(String),
    Status(String, OwnedUniqueName),
}

/// All players that count, by name.
struct Band<'a> {
    bus: &'a Connection,
    ignore: Ignored,
    players: HashMap<String, Player>,
    asked: HashMap<NonZeroU32, Question>,
}

/// The one property that is read. The others are skipped, whatever they are.
#[derive(Deserialize, zbus::Type)]
#[zbus(signature = "dict")]
struct News<'a> {
    #[serde(rename = "PlaybackStatus", with = "zbus::as_variant::optional", default, borrow)]
    status: Option<&'a str>,
}

fn is_playing(status: &str) -> bool {
    status == "Playing"
}

impl Band<'_> {
    async fn hear(&mut self, message: &Message) -> Result<()> {
        let header = message.header();
        let Some(sender) = header.sender() else { return Ok(()) };
        let from_bus = sender.as_str() == BUS;
        let member = header.member().map(|member| member.as_str());
        match (message.message_type(), member) {
            (Type::Signal, Some("NameOwnerChanged")) if from_bus => {
                let body = message.body();
                let (name, _, owner): (&str, &str, &str) = body.deserialize()?;
                self.meet(name, owner).await
            }
            (Type::Signal, Some("PropertiesChanged")) => {
                self.news(&OwnedUniqueName::from(sender.to_owned()), message).await
            }
            (kind @ (Type::MethodReturn | Type::Error), _) => {
                let Some(serial) = header.reply_serial() else { return Ok(()) };
                let good = kind == Type::MethodReturn;
                match self.asked.remove(&serial) {
                    Some(Question::Names) if good && from_bus => {
                        for name in message.body().deserialize::<Vec<&str>>()? {
                            if self.ignore.allows(name) {
                                let question = Some(Question::Owner(name.to_owned()));
                                self.ask_bus("GetNameOwner", &name, question).await?;
                            }
                        }
                        Ok(())
                    }
                    Some(Question::Owner(name)) if good && from_bus => {
                        self.meet(&name, message.body().deserialize()?).await
                    }
                    Some(Question::Status(name, owner)) => {
                        let status = message.body();
                        let status = status.deserialize::<zbus::Variant>();
                        let status = status.as_ref().ok().filter(|_| good);
                        let playing = status
                            .and_then(|status| status.downcast_ref::<&str>().ok())
                            .is_some_and(is_playing);
                        self.answer(&name, &owner, playing).await
                    }
                    _ => Ok(()),
                }
            }
            _ => Ok(()),
        }
    }

    /// A name has a new owner, or none any more if `owner` is empty.
    async fn meet(&mut self, name: &str, owner: &str) -> Result<()> {
        if !self.ignore.allows(name) {
            return Ok(());
        }
        if self.players.get(name).is_some_and(|player| player.owner.as_str() == owner) {
            return Ok(());
        }
        self.players.remove(name);
        if owner.is_empty() {
            return Ok(());
        }
        let owner = OwnedUniqueName::try_from(owner)?;
        let player = Player { owner, playing: false, asked: false, again: false };
        self.players.insert(name.to_owned(), player);
        self.ask_player(name).await
    }

    /// Something about a player changed.
    async fn news(&mut self, sender: &OwnedUniqueName, message: &Message) -> Result<()> {
        let names = self.players.iter().filter(|(_, player)| player.owner == *sender);
        let names: Vec<String> = names.map(|(name, _)| name.clone()).collect();
        if names.is_empty() {
            return Ok(());
        }
        let body = message.body();
        let news = body.deserialize::<(&str, News, Vec<&str>)>();
        if news.as_ref().is_ok_and(|(interface, ..)| *interface != PLAYER) {
            return Ok(());
        }
        for name in names {
            match &news {
                Ok((_, News { status: Some(status) }, _)) => {
                    if let Some(player) = self.players.get_mut(&name) {
                        player.playing = is_playing(status);
                    }
                }
                Ok((.., stale)) if !stale.contains(&"PlaybackStatus") => {}
                // It changed without a word on how, or that can't be read.
                _ => self.ask_player(&name).await?,
            }
        }
        Ok(())
    }

    async fn answer(&mut self, name: &str, owner: &OwnedUniqueName, playing: bool) -> Result<()> {
        let player = self.players.get_mut(name).filter(|player| player.owner == *owner);
        let Some(player) = player else { return Ok(()) };
        (player.playing, player.asked) = (playing, false);
        if std::mem::take(&mut player.again) { self.ask_player(name).await } else { Ok(()) }
    }

    async fn ask_player(&mut self, name: &str) -> Result<()> {
        let Some(player) = self.players.get_mut(name) else { return Ok(()) };
        if player.asked {
            player.again = true;
            return Ok(());
        }
        player.asked = true;
        let owner = player.owner.clone();
        let call = Message::method_call(OBJECT, "Get")
            .destination(&owner)
            .interface(PROPERTIES)
            .build(&(PLAYER, "PlaybackStatus"))?;
        self.send(call, Some(Question::Status(name.to_owned(), owner.clone()))).await
    }

    async fn ask_bus<B>(
        &mut self,
        method: &str,
        about: &B,
        question: Option<Question>,
    ) -> Result<()>
    where
        B: serde::Serialize + zbus::DynamicType,
    {
        let call = Message::method_call(BUS_OBJECT, method)
            .destination(BUS)
            .interface(BUS)
            .build(about)?;
        self.send(call, question).await
    }

    async fn send(&mut self, call: Message, question: Option<Question>) -> Result<()> {
        if let Some(question) = question {
            self.asked.insert(call.primary_header().serial_num(), question);
        }
        Ok(self.bus.send(&call).await?)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use zbus::Variant;

    use super::*;
    use crate::bus::tests::{Daemon, connect};

    const SOON: Duration = Duration::from_secs(10);
    /// Long enough for news that shouldn't come.
    const WHILE: Duration = Duration::from_millis(300);

    /// What a pretended player answers.
    #[derive(Clone, Copy, PartialEq)]
    enum Answer {
        Status(&'static str),
        /// Never.
        Silence,
        Error,
        /// Something other than text.
        Number,
        Empty,
    }

    struct Fake {
        bus: Connection,
        answer: Arc<Mutex<Answer>>,
        /// How often it was asked.
        asked: Arc<Mutex<usize>>,
    }

    impl Fake {
        /// A player with these names after the common part.
        fn new(daemon: &Daemon, names: &[&str], answer: Answer) -> Fake {
            let bus = zbus::block_on(connect(&daemon.address));
            let answer = Arc::new(Mutex::new(answer));
            let asked = Arc::new(Mutex::new(0));
            let fake = Fake { bus: bus.clone(), answer: answer.clone(), asked: asked.clone() };
            let calls = MessageStream::from(&bus);
            std::thread::spawn(move || {
                zbus::block_on(async {
                    let mut calls = pin!(calls);
                    while let Ok(call) = bus::next(&mut calls).await {
                        let header = call.header();
                        if header.member().is_none_or(|member| member.as_str() != "Get") {
                            continue;
                        }
                        *asked.lock().unwrap() += 1;
                        let answer = *answer.lock().unwrap();
                        let _ = match answer {
                            Answer::Status(status) => {
                                bus.reply(&header, &Variant::from(status)).await
                            }
                            Answer::Number => bus.reply(&header, &Variant::from(7)).await,
                            Answer::Error => {
                                bus.reply_error(&header, "org.example.No", &"no").await
                            }
                            Answer::Empty => bus.reply(&header, &()).await,
                            Answer::Silence => Ok(()),
                        };
                    }
                });
            });
            for name in names {
                let name = format!("{PLAYERS}.{name}");
                zbus::block_on(fake.bus.request_name(name.as_str())).unwrap();
            }
            fake
        }

        fn signal<B: serde::Serialize + zbus::DynamicType>(&self, news: &B) {
            let sent =
                self.bus.emit_signal(None::<&str>, OBJECT, PROPERTIES, "PropertiesChanged", news);
            zbus::block_on(sent).unwrap();
            // Once the bus answers, it has passed the signal on. Otherwise that of another player
            // could overtake it.
            let answer = self.bus.call_method(Some(BUS), BUS_OBJECT, Some(BUS), "GetId", &());
            zbus::block_on(answer).unwrap();
        }

        fn change(&self, status: &'static str) {
            *self.answer.lock().unwrap() = Answer::Status(status);
            // As real players do, it tells more than anybody asked for.
            let song = HashMap::from([("xesam:title", Variant::from("private"))]);
            let news = HashMap::from([
                ("Metadata", Variant::from(song)),
                ("PlaybackStatus", Variant::from(status)),
                ("Volume", Variant::from(0.5)),
            ]);
            self.signal(&(PLAYER, news, Vec::<&str>::new()));
        }

        /// Says that something changed, but not how.
        fn hint(&self, stale: &str) {
            self.signal(&(PLAYER, HashMap::<&str, Variant>::new(), vec![stale]));
        }

        fn die(self) {
            zbus::block_on(self.bus.close()).unwrap();
        }
    }

    /// The changes that `follow` tells. None: it ended.
    struct Told(Receiver<Option<bool>>);

    impl Told {
        fn follow(daemon: &Daemon, ignore: &[&str]) -> Told {
            let (sender, told) = channel();
            let address = daemon.address.clone();
            let ignore: Vec<String> = ignore.iter().map(ToString::to_string).collect();
            std::thread::spawn(move || {
                let mut last = false;
                let mut tell = |now| {
                    let news = now != last;
                    last = now;
                    !news || sender.send(Some(now)).is_ok()
                };
                let _ = zbus::block_on(async {
                    follow(&connect(&address).await, Ignored::new(&ignore), &mut tell).await
                });
                let _ = sender.send(None);
            });
            Told(told)
        }

        fn soon(&self, playing: bool) {
            assert_eq!(self.0.recv_timeout(SOON), Ok(Some(playing)));
        }

        fn nothing(&self) {
            assert_eq!(self.0.recv_timeout(WHILE), Err(RecvTimeoutError::Timeout));
        }
    }

    const PLAYING: Answer = Answer::Status("Playing");
    const PAUSED: Answer = Answer::Status("Paused");

    #[test]
    fn hears_players_that_are_there_and_that_come_and_go() {
        let Some(daemon) = Daemon::start() else { return };
        let first = Fake::new(&daemon, &["first"], PLAYING);
        let told = Told::follow(&daemon, &[]);
        told.soon(true);
        first.change("Paused");
        told.soon(false);
        first.change("Playing");
        told.soon(true);
        first.change("Stopped");
        told.soon(false);

        let second = Fake::new(&daemon, &["second.instance7"], PLAYING);
        told.soon(true);
        first.change("Playing");
        second.change("Paused");
        told.nothing();
        first.change("Paused");
        told.soon(false);

        // It dies while it plays.
        second.change("Playing");
        told.soon(true);
        second.die();
        told.soon(false);

        // Something else on the bus that plays is no player.
        let other = Fake::new(&daemon, &["third"], PAUSED);
        other.signal(&("org.example.Player", HashMap::from([("PlaybackStatus", "Playing")]), [""]));
        told.nothing();
    }

    #[test]
    fn asks_when_it_is_only_told_that_something_changed() {
        let Some(daemon) = Daemon::start() else { return };
        let player = Fake::new(&daemon, &["terse"], PAUSED);
        let told = Told::follow(&daemon, &[]);
        told.nothing();
        assert_eq!(*player.asked.lock().unwrap(), 1);
        *player.answer.lock().unwrap() = PLAYING;
        player.hint("Metadata");
        told.nothing();
        assert_eq!(*player.asked.lock().unwrap(), 1, "that was about something else");
        player.hint("PlaybackStatus");
        told.soon(true);
        *player.answer.lock().unwrap() = Answer::Error;
        player.hint("PlaybackStatus");
        told.soon(false);
    }

    #[test]
    fn some_players_do_not_count() {
        let Some(daemon) = Daemon::start() else { return };
        let _repeats = Fake::new(&daemon, &["playerctld"], PLAYING);
        let _firefox = Fake::new(&daemon, &["Firefox.instance_1_23"], PLAYING);
        let told = Told::follow(&daemon, &["", "fireFOX"]);
        told.nothing();
        let _other = Fake::new(&daemon, &["mpv"], PLAYING);
        told.soon(true);
        Told::follow(&daemon, &["firefox", "mpv"]).nothing();
        // An empty text is in every name, but means none.
        Told::follow(&daemon, &[""]).soon(true);
    }

    #[test]
    fn broken_and_hanging_players_hold_up_nobody() {
        let Some(daemon) = Daemon::start() else { return };
        let answers = [Answer::Silence, Answer::Error, Answer::Number, Answer::Empty];
        let names = ["a", "b", "c", "d"];
        let broken: Vec<Fake> = names
            .iter()
            .zip(answers)
            .map(|(name, answer)| Fake::new(&daemon, &[name], answer))
            .collect();
        let told = Told::follow(&daemon, &[]);
        told.nothing();
        for fake in &broken {
            fake.signal(&());
            fake.signal(&"nonsense");
            fake.signal(&(PLAYER, 5));
            let number = HashMap::from([("PlaybackStatus", Variant::from(5))]);
            fake.signal(&(PLAYER, number, Vec::<&str>::new()));
        }
        told.nothing();
        let good = Fake::new(&daemon, &["good"], PLAYING);
        told.soon(true);
        good.change("Paused");
        told.soon(false);
        for _ in 0..200 {
            broken[0].hint("PlaybackStatus");
        }
        told.nothing();
        assert_eq!(*broken[0].asked.lock().unwrap(), 1, "it never answered the first time");
        // Even one that never answers may tell by itself.
        for fake in broken {
            fake.change("Playing");
            told.soon(true);
            fake.die();
            told.soon(false);
        }
    }

    #[test]
    fn one_connection_may_have_several_names() {
        let Some(daemon) = Daemon::start() else { return };
        let player = Fake::new(&daemon, &["one", "two", "ignored"], PAUSED);
        let told = Told::follow(&daemon, &["ignored"]);
        told.nothing();
        player.change("Playing");
        told.soon(true);
        zbus::block_on(player.bus.release_name(format!("{PLAYERS}.one"))).unwrap();
        told.nothing();
        zbus::block_on(player.bus.release_name(format!("{PLAYERS}.two"))).unwrap();
        told.soon(false);
        player.change("Paused");
        player.change("Playing");
        told.nothing();
    }

    #[test]
    fn many_players_are_no_trouble() {
        let Some(daemon) = Daemon::start() else { return };
        let names: Vec<String> = (0..200).map(|i| format!("player{i}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let players: Vec<Fake> =
            names.chunks(20).map(|names| Fake::new(&daemon, names, PAUSED)).collect();
        let told = Told::follow(&daemon, &[]);
        told.nothing();
        for player in &players {
            player.change("Playing");
        }
        told.soon(true);
        let (last, others) = players.split_last().unwrap();
        for player in others {
            player.change("Paused");
        }
        told.nothing();
        last.change("Paused");
        told.soon(false);
    }

    #[test]
    fn it_ends_quietly_with_the_bus() {
        let Some(daemon) = Daemon::start() else { return };
        let _player = Fake::new(&daemon, &["last"], PLAYING);
        let told = Told::follow(&daemon, &[]);
        told.soon(true);
        drop(daemon);
        assert_eq!(told.0.recv_timeout(SOON), Ok(None));
    }
}
