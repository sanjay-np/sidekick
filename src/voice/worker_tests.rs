//! The helper with pretended models, a file as microphone and a file as loudspeaker.

use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

/// Whatever is loud is speech, until half a second of silence is over, as the real one does.
#[derive(Default)]
struct Loud {
    seen: usize,
    start: Option<usize>,
    last: usize,
    done: VecDeque<Range<usize>>,
}

impl Pauses for Loud {
    fn hear(&mut self, samples: &[f32; WINDOW]) -> bool {
        self.seen += WINDOW;
        if samples.iter().any(|sample| sample.abs() > 0.1) {
            self.start.get_or_insert(self.seen - WINDOW);
            self.last = self.seen;
        } else if self.seen - self.last >= BREATH {
            self.finish();
        }
        self.start.is_some()
    }

    fn finish(&mut self) {
        self.done.extend(self.start.take().map(|start| start..self.last));
    }

    fn next(&mut self) -> Option<Range<usize>> {
        self.done.pop_front()
    }
}

/// Hears only how long it was, in tenths of a second.
struct Ruler;

impl Listen for Ruler {
    fn words(&mut self, samples: &[f32]) -> Result<String> {
        Ok(format!(" {} ", samples.len() / (RATE / 10)))
    }
}

/// Speaks a letter in 10 ms. "slow" takes its time, "bad" can't be said, "-" makes no sound.
struct Letters;

impl Speak for Letters {
    fn sound(&mut self, text: &str, go_on: &dyn Fn() -> bool) -> Result<(Vec<f32>, u32)> {
        if text == "slow" {
            for _ in 0..200 {
                if !go_on() {
                    return Ok((vec![0.9; 10], 8000));
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        if text == "bad" {
            bail!("a bad word");
        }
        let count = if text == "-" { 0 } else { text.len() * 80 };
        Ok((vec![0.5; count], 8000))
    }
}

#[derive(Default)]
struct Fakes {
    /// How often the listening model was loaded.
    loaded: Arc<AtomicUsize>,
    /// The time that takes.
    delay: Duration,
    broken: bool,
}

impl Brains for Fakes {
    fn pauses(&self) -> Result<Box<dyn Pauses>> {
        if self.broken {
            bail!("it is broken");
        }
        std::thread::sleep(self.delay);
        Ok(Box::new(Loud::default()))
    }

    fn listener(&self) -> Result<Box<dyn Listen>> {
        self.loaded.fetch_add(1, Ordering::Relaxed);
        std::thread::sleep(self.delay);
        Ok(Box::new(Ruler))
    }

    fn speaker(&self) -> Result<Box<dyn Speak>> {
        Ok(Box::new(Letters))
    }
}

/// Collects the news.
#[derive(Clone, Default)]
struct News(Arc<Mutex<Vec<u8>>>);

impl Write for News {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        lock(&self.0).extend(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl News {
    /// All of them, but for the levels.
    fn all(&self) -> Vec<Is> {
        let lines = lock(&self.0).clone();
        let lines = lines.split(|byte| *byte == b'\n').filter(|line| !line.is_empty());
        let news = lines.map(|line| serde_json::from_slice(line).unwrap());
        news.filter(|news| !matches!(news, Is::Level { .. })).collect()
    }

    /// Waits until there are so many.
    fn wait(&self, count: usize) -> Vec<Is> {
        let until = Instant::now() + Duration::from_secs(10);
        while self.all().len() < count && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(2));
        }
        self.all()
    }
}

struct Rig {
    worker: Arc<Worker>,
    news: News,
    dir: PathBuf,
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.worker.cancel();
        self.worker.hush();
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn shell(script: &str) -> Vec<String> {
    ["sh", "-c", script].map(str::to_owned).to_vec()
}

impl Rig {
    /// `DIR` in the scripts is a folder of the test's own.
    fn new(name: &str, brains: Fakes, record: &[&str], play: &[&str]) -> Rig {
        Rig::with_mute(name, brains, &[], record, play)
    }

    fn with_mute(name: &str, brains: Fakes, mute: &[&str], record: &[&str], play: &[&str]) -> Rig {
        let dir = std::env::temp_dir().join(format!("sidekick-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let place = |script: &&str| shell(&script.replace("DIR", dir.to_str().unwrap()));
        let programs = Programs {
            mute: mute.iter().map(place).collect(),
            record: record.iter().map(place).collect(),
            play: play.iter().map(place).collect(),
        };
        let news = News::default();
        let worker = Worker::new(Box::new(brains), programs, 0.0, Box::new(news.clone()));
        Rig { worker, news, dir }
    }

    /// What the microphone will hear: seconds, and whether somebody speaks.
    fn microphone(&self, parts: &[(f64, bool)]) {
        let mut bytes = Vec::new();
        for &(time, loud) in parts {
            let count = (time * RATE as f64) as usize;
            bytes.extend((0..count).flat_map(|_| (if loud { 9000i16 } else { 0 }).to_le_bytes()));
        }
        fs::write(self.dir.join("in"), bytes).unwrap();
    }

    fn say(&self, texts: &[&str]) {
        for text in texts {
            lock(&self.worker.mouth).texts.push_back((*text).to_owned());
        }
        self.worker.changed.notify_all();
    }

    fn pid(&self, file: &str) -> Option<i32> {
        let until = Instant::now() + Duration::from_secs(10);
        while Instant::now() < until {
            let text = fs::read_to_string(self.dir.join(file)).unwrap_or_default();
            if let Some(pid) = text.strip_suffix('\n') {
                return pid.parse().ok();
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        None
    }
}

fn runs(pid: i32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

fn heard(text: &str) -> Is {
    Is::Heard { text: text.into() }
}

fn speaking(on: bool) -> Is {
    Is::Speaking { on }
}

/// Plays the file, then stays open like a microphone does.
const FILE: &str = "echo $$ >DIR/mic; cat DIR/in; exec sleep 60";
/// Like a real one it goes on after that, with silence, however late the models are.
const MICROPHONE: &str =
    "echo $$ >DIR/mic; cat DIR/in; while sleep .05; do head -c 1600 /dev/zero; done";
const TAPE: &str = "echo $$ >DIR/player; cat >>DIR/out";

#[test]
fn a_pause_ends_the_question() {
    let rig = Rig::new("pause", Fakes::default(), &[MICROPHONE], &[]);
    rig.microphone(&[(1.0, false), (2.0, true), (0.8, false), (1.0, true), (5.0, false)]);
    rig.worker.listen();
    // Both parts, the short pause between them and a little around them.
    assert_eq!(rig.news.wait(3), [Is::Listening, Is::Thinking, heard("44")]);
    assert!(!runs(rig.pid("mic").unwrap()));
}

#[test]
fn nothing_said_is_an_empty_question() {
    let rig = Rig::new("silence", Fakes::default(), &[FILE], &[]);
    rig.microphone(&[(21.0, false), (2.0, true)]);
    rig.worker.listen();
    assert_eq!(rig.news.wait(3), [Is::Listening, Is::Thinking, heard("")]);
    assert!(!runs(rig.pid("mic").unwrap()));
}

#[test]
fn a_minute_is_enough() {
    let rig = Rig::new("minute", Fakes::default(), &[FILE], &[]);
    rig.microphone(&[(80.0, true)]);
    rig.worker.listen();
    let news = rig.news.wait(3);
    assert!(!runs(rig.pid("mic").unwrap()));
    let Is::Heard { text } = &news[2] else { panic!("{news:?}") };
    let tenths: usize = text.split(' ').map(|part| part.parse::<usize>().unwrap()).sum();
    assert!((595..=602).contains(&tenths), "{text}");
}

#[test]
fn the_user_can_end_it_and_no_sound_is_lost() {
    let rig = Rig::new("finish", Fakes::default(), &[FILE], &[]);
    rig.microphone(&[(0.5, false), (2.0, true)]);
    rig.worker.listen();
    rig.news.wait(1);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(rig.news.all().len(), 1);
    rig.worker.finish();
    assert!(!runs(rig.pid("mic").unwrap()));
    assert_eq!(rig.news.wait(3)[1..], [Is::Thinking, heard("23")]);
}

#[test]
fn cancelling_closes_the_microphone_at_once() {
    let rig = Rig::new("cancel", Fakes::default(), &[FILE], &[]);
    rig.microphone(&[(2.0, true)]);
    rig.worker.listen();
    rig.news.wait(1);
    let pid = rig.pid("mic").unwrap();
    assert!(runs(pid));
    rig.worker.cancel();
    assert!(!runs(pid));
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(rig.news.all(), [Is::Listening]);
    // And she can listen again.
    rig.microphone(&[(1.0, true), (2.0, false)]);
    rig.worker.listen();
    assert_eq!(rig.news.wait(4)[1..], [Is::Listening, Is::Thinking, heard("13")]);
}

#[test]
fn words_are_kept_while_the_models_load() {
    let brains = Fakes { delay: Duration::from_millis(300), ..Fakes::default() };
    let loaded = brains.loaded.clone();
    // A real microphone goes on with silence.
    let script = "cat DIR/in; while :; do head -c 3200 /dev/zero; sleep 0.05; done";
    let rig = Rig::new("load", brains, &[script], &[]);
    rig.microphone(&[(1.0, true), (1.0, false)]);
    for round in 1..=2 {
        rig.worker.listen();
        assert_eq!(rig.news.wait(3 * round)[3 * round - 1], heard("13"));
    }
    assert_eq!(loaded.load(Ordering::Relaxed), 1);
}

#[test]
fn another_program_is_tried_if_one_does_not_work() {
    let rig = Rig::new("second", Fakes::default(), &["exit 1", MICROPHONE], &["exit 1", TAPE]);
    rig.microphone(&[(1.0, true), (2.0, false)]);
    rig.worker.listen();
    assert_eq!(rig.news.wait(3), [Is::Listening, Is::Thinking, heard("13")]);
    rig.say(&["hello"]);
    assert_eq!(rig.news.wait(5)[3..], [speaking(true), speaking(false)]);
    assert_eq!(fs::read(rig.dir.join("out")).unwrap().len(), 800 + 2 * 8 * 300);
}

#[test]
fn it_tells_what_is_wrong() {
    let rig = Rig::new("wrong", Fakes::default(), &["exit 1"], &["exit 1"]);
    rig.worker.listen();
    let news = rig.news.wait(1);
    assert!(matches!(&news[..], [Is::Failed { why }] if why.contains("microphone")), "{news:?}");
    rig.say(&["hello"]);
    let news = rig.news.wait(4);
    assert_eq!(news[1..3], [speaking(true), speaking(false)]);
    assert!(matches!(&news[3], Is::Failed { why } if why.contains("pw-play")), "{news:?}");

    let brains = Fakes { broken: true, ..Fakes::default() };
    let rig = Rig::new("broken", brains, &[FILE], &[TAPE]);
    rig.microphone(&[(5.0, true)]);
    rig.worker.listen();
    let news = rig.news.wait(2);
    assert!(matches!(news.last(), Some(Is::Failed { why }) if why == "it is broken"), "{news:?}");
    assert!(!runs(rig.pid("mic").unwrap()));
}

#[test]
fn a_muted_microphone_is_not_opened() {
    // The first one doesn't know.
    let mute = ["exit 2", "echo 'Volume: 0.00 [MUTED]'"];
    let rig = Rig::with_mute("muted", Fakes::default(), &mute, &[FILE], &[]);
    rig.microphone(&[(1.0, true), (2.0, false)]);
    rig.worker.listen();
    let why = "Your microphone is muted, and its volume is at 0 %".to_owned();
    assert_eq!(rig.news.wait(1), [Is::Failed { why }]);
    assert!(!rig.dir.join("mic").exists());
}

#[test]
fn not_knowing_whether_it_is_muted_is_no_obstacle() {
    for (name, mute) in [
        ("on", "echo 'Volume: 0.80'"),
        ("unknown", "echo nonsense"),
        ("hanging", "exec sleep 60"),
        ("endless", "exec yes"),
    ] {
        let rig = Rig::with_mute(name, Fakes::default(), &[mute], &[MICROPHONE], &[]);
        rig.microphone(&[(1.0, true), (2.0, false)]);
        rig.worker.listen();
        assert_eq!(rig.news.wait(3), [Is::Listening, Is::Thinking, heard("13")], "{name}");
    }
}

#[test]
fn it_understands_what_the_programs_say() {
    let muted = Some("Your microphone is muted");
    assert_eq!(why_silent("Volume: 0.80\n"), Some(""));
    assert_eq!(why_silent("Volume: 0.80 [MUTED]\n"), muted);
    assert_eq!(why_silent("Volume: 0.00\n"), Some("The volume of your microphone is at 0 %"));
    assert_eq!(why_silent("Mute: yes\n"), muted);
    assert_eq!(why_silent("Mute: no\n"), Some(""));
    assert_eq!(why_silent(""), None);
    assert_eq!(why_silent("Volume: loud"), None);
}

#[test]
fn sentences_follow_each_other_in_one_go() {
    let rig = Rig::new("say", Fakes::default(), &[], &[TAPE]);
    rig.say(&["one", "-", "three", "fourteen"]);
    assert_eq!(rig.news.wait(2), [speaking(true), speaking(false)]);
    let sound = fs::read(rig.dir.join("out")).unwrap();
    let loud = sound.as_chunks::<2>().0.iter().filter(|two| **two != [0, 0]).count();
    assert_eq!(loud, 16 * 80);
    // Nothing to say isn't speaking.
    rig.say(&["-"]);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(rig.news.all().len(), 2);
}

#[test]
fn a_hush_is_heard_at_once() {
    // This player takes longer than anyone would wait.
    let rig = Rig::new("hush", Fakes::default(), &[FILE], &["echo $$ >DIR/player; exec sleep 60"]);
    let long = "long ".repeat(400);
    rig.say(&[&long, "slow", "never"]);
    rig.news.wait(1);
    let pid = rig.pid("player").unwrap();
    let start = Instant::now();
    rig.worker.hush();
    assert!(start.elapsed() < Duration::from_millis(50));
    assert!(!runs(pid));
    assert_eq!(rig.news.all(), [speaking(true), speaking(false)]);
    std::thread::sleep(Duration::from_millis(50));
    let mouth = lock(&rig.worker.mouth);
    assert!(!mouth.more_comes() && mouth.player.is_none());
    drop(mouth);
    // Listening makes her fall silent, too.
    fs::remove_file(rig.dir.join("player")).unwrap();
    rig.say(&[&long]);
    let pid = rig.pid("player").unwrap();
    rig.microphone(&[(5.0, true)]);
    rig.worker.listen();
    assert!(!runs(pid));
    assert_eq!(rig.news.wait(5)[3..], [speaking(false), Is::Listening]);
}

#[test]
fn she_says_nothing_while_the_microphone_is_open() {
    let rig = Rig::new("wait", Fakes::default(), &[FILE], &[TAPE]);
    rig.microphone(&[(1.0, true)]);
    rig.worker.listen();
    rig.say(&["later"]);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(rig.news.all(), [Is::Listening]);
    rig.worker.cancel();
    assert_eq!(rig.news.wait(3)[1..], [speaking(true), speaking(false)]);
}

#[test]
fn a_sentence_that_fails_ends_the_talk() {
    let rig = Rig::new("bad", Fakes::default(), &[], &[TAPE]);
    rig.say(&["bad", "never"]);
    assert_eq!(rig.news.wait(1), [Is::Failed { why: "a bad word".into() }]);
    rig.say(&["good"]);
    assert_eq!(rig.news.wait(3)[1..], [speaking(true), speaking(false)]);
}

#[test]
fn it_ends_when_nobody_gives_orders_any_more() {
    let rig = Rig::new("end", Fakes::default(), &[FILE], &[TAPE]);
    rig.microphone(&[(1.0, true)]);
    rig.worker.obey(&b"what?\n{\"do\":\"dance\"}\n{\"do\":\"listen\"}\n"[..]);
    // Whether or not it had been opened, it isn't any more.
    std::thread::sleep(Duration::from_millis(50));
    assert!(lock(&rig.worker.ear).microphone.is_none());
    if rig.dir.join("mic").exists() {
        assert!(!runs(rig.pid("mic").unwrap_or(-1)));
    }
}

#[test]
fn a_program_dies_with_the_thread_that_started_it() {
    let dir = std::env::temp_dir().join(format!("sidekick-{}-thread", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let start = || {
        let program = Program::start(&shell("exec sleep 60"), Stdio::null(), Stdio::null());
        let program = program.unwrap();
        let pid = lock(&program.0).id() as i32;
        // As if the whole process were gone: nobody ends it.
        std::mem::forget(program);
        pid
    };
    let pid = std::thread::spawn(start).join().unwrap();
    // It has died, but nobody has asked how, so it is still listed.
    let until = Instant::now() + Duration::from_secs(5);
    let dead = || {
        let state = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
        state.contains(") Z ") || state.is_empty()
    };
    while !dead() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(dead());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_protocol_is_the_one_of_the_plan() {
    let order = |text: &str| serde_json::from_str::<Order>(text).unwrap();
    assert_eq!(order(r#"{"do":"listen"}"#), Order::Listen);
    assert_eq!(order(r#"{"do":"finish"}"#), Order::Finish);
    assert_eq!(order(r#"{"do":"cancel"}"#), Order::Cancel);
    assert_eq!(order(r#"{"do":"say","text":"a\nb"}"#), Order::Say { text: "a\nb".into() });
    assert_eq!(order(r#"{"do":"hush"}"#), Order::Hush);
    let line = |news: Is| serde_json::to_string(&news).unwrap();
    assert_eq!(line(Is::Listening), r#"{"is":"listening"}"#);
    assert_eq!(line(Is::Level { level: 0.4 }), r#"{"is":"level","level":0.4}"#);
    assert_eq!(line(Is::Thinking), r#"{"is":"thinking"}"#);
    assert_eq!(line(heard("hi")), r#"{"is":"heard","text":"hi"}"#);
    assert_eq!(line(speaking(true)), r#"{"is":"speaking","on":true}"#);
    assert_eq!(line(Is::Failed { why: "x".into() }), r#"{"is":"failed","why":"x"}"#);
}

#[test]
fn levels_come_at_most_ten_times_a_second() {
    let mut meter = Meter::default();
    let start = Instant::now();
    let mut levels = Vec::new();
    for step in 0..100 {
        let loud = if step < 50 { 0.0 } else { 0.3 };
        levels.extend(meter.level(&[loud; 160], start + Duration::from_millis(10 * step)));
    }
    assert_eq!(levels.len(), 10);
    assert_eq!(levels[0], 0.0);
    assert!(levels[9] > 0.9, "{levels:?}");
    assert_eq!(Meter::default().level(&[], start), None);
}

#[test]
fn long_speech_is_heard_in_stretches() {
    let time = |seconds: f64| (seconds * RATE as f64).round() as usize;
    let part = |from: f64, to: f64| time(from)..time(to);
    assert!(stretches(&[], time(5.0)).is_empty());
    // Close to the beginning and the end there is less around it.
    assert_eq!(stretches(&[part(0.1, 4.9)], time(5.0)), [part(0.0, 5.0)]);
    let speech = [part(1.0, 10.0), part(11.0, 20.0), part(20.4, 30.0), part(31.0, 33.0)];
    assert_eq!(stretches(&speech, time(60.0)), [part(0.7, 20.3), part(20.3, 33.3)]);
}

#[test]
fn silence_around_a_sentence_goes() {
    let sound = |parts: &[(usize, f32)]| {
        parts.iter().flat_map(|(count, level)| vec![*level; *count]).collect::<Vec<f32>>()
    };
    let long = sound(&[(200, 0.001), (55, 0.5), (300, 0.0), (20, -0.5), (200, 0.0)]);
    assert_eq!(trim(&long, 10), &long[170..640]);
    let short = sound(&[(5, 0.5), (3, 0.0)]);
    assert_eq!(trim(&short, 10), short);
    assert!(trim(&sound(&[(100, 0.005)]), 10).is_empty() && trim(&[], 10).is_empty());
}

#[test]
fn letters_choose_the_language() {
    assert_eq!(language("Hello, 5 friends"), "en");
    assert_eq!(language("नमस्ते, OK?"), "hi");
    assert_eq!(language("123"), "en");
}
