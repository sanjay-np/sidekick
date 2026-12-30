//! Her side, with a shell script as helper.

use std::fs;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use super::*;

/// Writes down its orders and answers them.
const HELPER: &str = r#"
echo $$ >>DIR/pids
while read -r line; do
    printf '%s\n' "$line" >>DIR/orders
    case $line in
        *listen*) printf '%s\n' nonsense '{"is":"level","level":0.5}' '{"is":"listening"}' \
            '{"is":"level","level":0.5}' ;;
        *finish*) printf '%s\n' '{"is":"thinking"}' '{"is":"heard","text":"hi you"}' ;;
        *cancel*) printf '%s\n' '{"is":"thinking"}' '{"is":"heard","text":"too late"}' ;;
        *crash*) exit 1 ;;
        *wrong*) echo '{"is":"failed","why":"no sound"}' ;;
        *say*) echo '{"is":"speaking","on":true}' ;;
        *hush*) echo '{"is":"speaking","on":false}' ;;
    esac
done
echo closed >>DIR/orders
"#;

struct Rig {
    voice: Option<Voice>,
    news: Receiver<Request>,
    _wake: UnixStream,
    dir: PathBuf,
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

impl Rig {
    fn new(rest: Duration) -> Rig {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let count = COUNT.fetch_add(1, Ordering::Relaxed);
        let name = format!("sidekick-{}-voice-{count}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let script = HELPER.replace("DIR", dir.to_str().unwrap());
        let command = ["sh", "-c", &script].map(OsString::from).to_vec();
        let (sender, news) = channel();
        let (wake, waker) = UnixStream::pair().unwrap();
        let voice = Voice::at(command, Post::new(sender, waker), rest, || true).unwrap();
        Rig { voice: Some(voice), news, _wake: wake, dir }
    }

    fn voice(&self) -> &Voice {
        self.voice.as_ref().unwrap()
    }

    fn next(&self) -> Heard {
        match self.news.recv_timeout(Duration::from_secs(10)) {
            Ok(Request::Voice(heard)) => heard,
            other => panic!("{other:?}"),
        }
    }

    fn nothing_more(&self) {
        assert_eq!(self.news.recv_timeout(Duration::from_millis(150)).ok(), None);
    }

    fn lines(&self, file: &str) -> Vec<String> {
        let text = fs::read_to_string(self.dir.join(file)).unwrap_or_default();
        text.lines().map(str::to_owned).collect()
    }

    fn wait_for(&self, file: &str, count: usize) -> Vec<String> {
        let until = Instant::now() + Duration::from_secs(10);
        while self.lines(file).len() < count && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        self.lines(file)
    }
}

#[test]
fn a_question_is_heard() {
    let rig = Rig::new(REST);
    rig.voice().listen();
    assert_eq!([rig.next(), rig.next()], [Heard::Listening, Heard::Level(0.5)]);
    rig.voice().finish();
    assert_eq!([rig.next(), rig.next()], [Heard::Thinking, Heard::Text("hi you".into())]);
    // Nothing is open any more.
    rig.voice().finish();
    rig.voice().cancel();
    rig.nothing_more();
    assert_eq!(rig.lines("orders"), [r#"{"do":"listen"}"#, r#"{"do":"finish"}"#]);
}

#[test]
fn nothing_comes_of_a_cancelled_question() {
    let rig = Rig::new(REST);
    rig.voice().listen();
    assert_eq!([rig.next(), rig.next()], [Heard::Listening, Heard::Level(0.5)]);
    rig.voice().cancel();
    rig.nothing_more();
}

#[test]
fn an_answer_is_said_sentence_by_sentence() {
    let rig = Rig::new(REST);
    for piece in ["**He", "llo!** I am", " fine. An", "d you"] {
        rig.voice().say(piece);
    }
    let orders = rig.wait_for("orders", 2);
    assert_eq!(orders, [r#"{"do":"say","text":"Hello!"}"#, r#"{"do":"say","text":"I am fine."}"#]);
    rig.voice().end();
    assert_eq!(rig.wait_for("orders", 3)[2], r#"{"do":"say","text":"And you"}"#);
    // What isn't whole yet is forgotten, too.
    rig.voice().say("Not this");
    rig.voice().hush();
    rig.voice().end();
    rig.voice().say("Nor this");
    rig.voice().listen();
    rig.voice().end();
    let orders = rig.wait_for("orders", 5);
    assert_eq!(orders[3..], [r#"{"do":"hush"}"#, r#"{"do":"listen"}"#]);
    assert_eq!(rig.next(), Heard::Speaking(true));
}

#[test]
fn it_is_not_started_for_nothing() {
    let rig = Rig::new(REST);
    rig.voice().hush();
    rig.voice().cancel();
    rig.voice().finish();
    rig.voice().end();
    rig.nothing_more();
    assert!(rig.lines("pids").is_empty());
}

#[test]
fn after_a_crash_there_is_another_one() {
    let rig = Rig::new(REST);
    rig.voice().say("One! crash\n");
    assert_eq!(rig.next(), Heard::Speaking(true));
    // She doesn't stay "speaking".
    assert_eq!(rig.next(), Heard::Speaking(false));
    assert!(matches!(rig.next(), Heard::Failed(why) if why.contains("unexpectedly")));
    rig.voice().listen();
    assert_eq!(rig.next(), Heard::Listening);
    assert_eq!(rig.wait_for("pids", 2).len(), 2);
}

#[test]
fn a_failure_closes_the_microphone() {
    let rig = Rig::new(REST);
    rig.voice().listen();
    assert_eq!([rig.next(), rig.next()], [Heard::Listening, Heard::Level(0.5)]);
    rig.voice().say("wrong\n");
    assert_eq!(rig.next(), Heard::Failed("no sound".into()));
    assert_eq!(rig.wait_for("orders", 3)[2], r#"{"do":"cancel"}"#);
    rig.nothing_more();
}

#[test]
fn it_goes_when_it_has_nothing_to_do() {
    let rig = Rig::new(Duration::from_millis(200));
    rig.voice().say("Hi\n");
    assert_eq!(rig.next(), Heard::Speaking(true));
    // While she speaks it stays, however long that takes.
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(rig.lines("orders").len(), 1);
    rig.voice().hush();
    assert_eq!(rig.next(), Heard::Speaking(false));
    assert_eq!(rig.wait_for("orders", 3)[2], "closed");
    rig.nothing_more();
    rig.voice().listen();
    assert_eq!(rig.next(), Heard::Listening);
    assert_eq!(rig.lines("pids").len(), 2);
}

#[test]
fn it_ends_with_her() {
    let mut rig = Rig::new(REST);
    rig.voice().listen();
    assert_eq!(rig.next(), Heard::Listening);
    rig.voice.take();
    assert_eq!(rig.wait_for("orders", 2)[1], "closed");
}

#[test]
fn without_an_installation_she_says_what_to_do() {
    let (sender, news) = channel();
    let (_wake, waker) = UnixStream::pair().unwrap();
    let voice = Voice::at(vec!["false".into()], Post::new(sender, waker), REST, || false).unwrap();
    voice.listen();
    let Ok(Request::Voice(Heard::Failed(why))) = news.recv() else { panic!() };
    assert!(why.contains("sidekick voice install"), "{why}");
}

#[test]
fn settings_have_limits() {
    let good = |name, pitch| VoiceSettings { name, pitch, language: "en" }.check().is_ok();
    assert!(good(1, 0.0) && good(5, -6.0) && good(3, 6.0));
    assert!(!good(0, 0.0) && !good(6, 0.0) && !good(1, 6.1) && !good(1, f64::NAN));
    let args = |args: &[&str]| {
        worker_settings(&args.iter().map(ToString::to_string).collect::<Vec<_>>()).ok()
    };
    assert_eq!(args(&[]), Some(VoiceSettings { name: 1, pitch: 0.0, language: "en" }));
    let nepali = VoiceSettings { name: 4, pitch: 1.5, language: "ne" };
    assert_eq!(args(&["4", "1.5", "ne"]), Some(nepali));
    assert_eq!(args(&["4", "1.5", "xx"]), None);
    assert_eq!(args(&["x"]), None);
}
