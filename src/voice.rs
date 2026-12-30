//! Her voice: she listens to a question and reads answers aloud, all on this computer.
//!
//! The work is done by a helper, a process of its own (`voice/worker.rs`). It runs only while it is
//! needed, takes its memory with it when it goes, and can crash without her. This side starts it,
//! passes orders on and tells the main loop what comes back. What is said never goes into a log.

mod letters;
mod sentences;
mod setup;
mod sherpa;
mod worker;

use std::ffi::OsString;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, ExitCode, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use crate::config::{LANGUAGES, language};
use crate::message::{Heard, Post, Request};
use sentences::Sentences;

/// The helper goes after so long without anything to do.
const REST: Duration = Duration::from_secs(120);
/// How long it may take to end by itself. The microphone is closed at once.
const GOODBYE: Duration = Duration::from_millis(500);
/// How far the pitch may be moved, in half tones. Beyond that it sounds broken.
const PITCH: f64 = 6.0;

/// The hidden option that makes this program the helper.
const WORKER: &str = "--voice-worker";

/// One line to the helper.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(tag = "do", rename_all = "lowercase")]
enum Order {
    Listen,
    /// The question is over: read it.
    Finish,
    /// Close the microphone and forget what was said.
    Cancel,
    Say {
        text: String,
    },
    Hush,
}

/// One line from it.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(tag = "is", rename_all = "lowercase")]
enum Is {
    /// The microphone is open.
    Listening,
    Level {
        level: f32,
    },
    /// It is closed, and the words are being read.
    Thinking,
    /// Empty if nothing was said.
    Heard {
        text: String,
    },
    Speaking {
        on: bool,
    },
    Failed {
        why: String,
    },
}

/// How she sounds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VoiceSettings {
    /// Which voice, 1 to 5.
    pub name: u8,
    /// Higher or lower than that voice is, in half tones.
    pub pitch: f64,
    /// The language she listens to and speaks, one of `LANGUAGES`.
    pub language: &'static str,
}

impl VoiceSettings {
    fn check(self) -> Result<VoiceSettings> {
        ensure!((1..=5).contains(&self.name), "voice_name must be 1 to 5, not {}", self.name);
        ensure!(
            (-PITCH..=PITCH).contains(&self.pitch),
            "voice_pitch must be between -{PITCH} and {PITCH}, not {}",
            self.pitch
        );
        Ok(self)
    }
}

/// One model knows English best. Another one knows everything else.
fn is_english(language: &str) -> bool {
    language == LANGUAGES[0]
}

/// Runs `sidekick voice ...`, or the helper. None if the arguments are neither.
pub fn cli(args: &[String]) -> Option<ExitCode> {
    let (word, rest) = args.split_first()?;
    match word.as_str() {
        "voice" => Some(setup::cli(rest)),
        WORKER => Some(match worker_settings(rest).and_then(worker::run) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("sidekick: {error:#}");
                ExitCode::FAILURE
            }
        }),
        _ => None,
    }
}

/// `--voice-worker [NAME [PITCH [LANGUAGE]]]`
fn worker_settings(args: &[String]) -> Result<VoiceSettings> {
    let name = args.first().map_or(Ok(1), |text| text.parse()).context("a voice is a number")?;
    let pitch = args.get(1).map_or(Ok(0.0), |text| text.parse()).context("a pitch is a number")?;
    let code = args.get(2).map_or(LANGUAGES[0], String::as_str);
    let language = language(code).context("this language is not known")?;
    VoiceSettings { name, pitch, language }.check()
}

/// What reaches her side of the line.
enum Event {
    Listen,
    Finish,
    Cancel,
    Say(String),
    End,
    Hush,
    /// The helper with this number said something, or has ended.
    News(u64, Is),
    Gone(u64),
    /// She is leaving.
    Over,
}

/// Her voice and her ears. Nothing here ever waits: what comes of it arrives as `Request::Voice`.
pub struct Voice {
    events: Sender<Event>,
}

impl Voice {
    pub fn new(post: Post, settings: VoiceSettings) -> Result<Voice> {
        let VoiceSettings { name, pitch, language } = settings.check()?;
        // This very program, also if its file was replaced since she started.
        let mut command: Vec<OsString> = vec!["/proc/self/exe".into(), WORKER.into()];
        command.extend([name.to_string().into(), pitch.to_string().into(), language.into()]);
        let installed = if is_english(language) {
            || setup::is_installed(true)
        } else {
            || setup::is_installed(false)
        };
        Voice::at(command, post, REST, installed)
    }

    fn at(
        command: Vec<OsString>,
        post: Post,
        rest: Duration,
        installed: fn() -> bool,
    ) -> Result<Voice> {
        let (events, inbox) = channel();
        let line = Line {
            command,
            post,
            rest,
            installed,
            events: events.clone(),
            sentences: Sentences::default(),
            helper: None,
            count: 0,
            asked: false,
            listening: false,
            speaking: false,
            owed: false,
            quiet: Instant::now(),
        };
        std::thread::Builder::new()
            .name("voice".into())
            .stack_size(256 << 10)
            .spawn(move || line.run(&inbox))?;
        Ok(Voice { events })
    }

    /// Opens the microphone. Whatever she is saying stops first.
    pub fn listen(&self) {
        self.send(Event::Listen);
    }

    /// The question is over, without waiting for a pause.
    pub fn finish(&self) {
        self.send(Event::Finish);
    }

    /// Closes the microphone. Nothing more comes of what was said.
    pub fn cancel(&self) {
        self.send(Event::Cancel);
    }

    /// Reads this aloud after what she is saying. It may come in pieces, cut anywhere: she says a
    /// sentence as soon as it is whole.
    pub fn say(&self, piece: &str) {
        self.send(Event::Say(piece.to_owned()));
    }

    /// The text is complete: what is left of it is the last sentence.
    pub fn end(&self) {
        self.send(Event::End);
    }

    /// Stops speaking, and forgets what was to be said.
    pub fn hush(&self) {
        self.send(Event::Hush);
    }

    fn send(&self, event: Event) {
        let _ = self.events.send(event);
    }
}

impl Drop for Voice {
    fn drop(&mut self) {
        self.send(Event::Over);
    }
}

/// The running helper.
struct Helper {
    child: Child,
    stdin: Option<ChildStdin>,
}

impl Drop for Helper {
    /// Its input closes, which ends it. If it hangs, it is killed.
    fn drop(&mut self) {
        self.stdin.take();
        let until = Instant::now() + GOODBYE;
        while Instant::now() < until {
            if !matches!(self.child.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The thread between her and the helper.
struct Line {
    command: Vec<OsString>,
    post: Post,
    rest: Duration,
    installed: fn() -> bool,
    /// For the threads that read what the helpers say.
    events: Sender<Event>,
    sentences: Sentences,
    helper: Option<Helper>,
    /// How many helpers there have been.
    count: u64,
    /// She wants to listen. News of a listening that she cancelled are dropped.
    asked: bool,
    /// The microphone is open, or what was said is being read.
    listening: bool,
    speaking: bool,
    /// Something is to be said, and she wasn't heard yet.
    owed: bool,
    /// Since when nothing has happened.
    quiet: Instant,
}

impl Line {
    fn run(mut self, inbox: &Receiver<Event>) {
        loop {
            let event = if self.helper.is_some() {
                let left = (self.quiet + self.rest).saturating_duration_since(Instant::now());
                match inbox.recv_timeout(left) {
                    Ok(event) => event,
                    Err(RecvTimeoutError::Timeout) => {
                        if self.asked || self.speaking {
                            self.quiet = Instant::now();
                        } else {
                            self.helper = None;
                        }
                        continue;
                    }
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            } else {
                let Ok(event) = inbox.recv() else { return };
                event
            };
            self.quiet = Instant::now();
            match event {
                Event::Listen => {
                    // What is left of an answer isn't said afterwards.
                    self.sentences = Sentences::default();
                    (self.asked, self.owed) = (true, false);
                    self.order(&Order::Listen);
                }
                Event::Finish if self.asked => self.order(&Order::Finish),
                Event::Cancel if self.asked => {
                    (self.asked, self.listening) = (false, false);
                    self.order(&Order::Cancel);
                }
                Event::Finish | Event::Cancel => {}
                Event::Say(piece) => {
                    for text in self.sentences.push(&piece) {
                        self.speak(text);
                    }
                }
                Event::End => {
                    if let Some(text) = self.sentences.finish() {
                        self.speak(text);
                    }
                }
                Event::Hush => {
                    self.sentences = Sentences::default();
                    self.owed = false;
                    if self.helper.is_some() {
                        self.order(&Order::Hush);
                    }
                }
                Event::News(number, news) if number == self.count => self.pass_on(news),
                Event::Gone(number) if number == self.count && self.helper.is_some() => {
                    self.lost();
                }
                Event::News(..) | Event::Gone(_) => {}
                Event::Over => return,
            }
        }
    }

    fn tell(&self, heard: Heard) {
        self.post.send(Request::Voice(heard));
    }

    fn speak(&mut self, text: String) {
        self.owed = true;
        self.order(&Order::Say { text });
    }

    fn order(&mut self, order: &Order) {
        if let Err(error) = self.try_order(order) {
            self.give_up(format!("{error:#}"));
        }
    }

    /// Passes it on, to a new helper if there is none.
    fn try_order(&mut self, order: &Order) -> Result<()> {
        let mut line = serde_json::to_vec(order)?;
        line.push(b'\n');
        if self.helper.is_none() {
            ensure!((self.installed)(), "Her voice isn't installed: run `sidekick voice install`");
            self.start().context("The voice helper can't be started")?;
        }
        let stdin = self.helper.as_mut().and_then(|helper| helper.stdin.as_mut());
        let stdin = stdin.context("The voice helper is gone")?;
        // If this fails, it has ended. The one who reads from it notices that, too.
        let _ = stdin.write_all(&line);
        Ok(())
    }

    fn start(&mut self) -> Result<()> {
        let (program, args) = self.command.split_first().context("no program")?;
        let mut child = Command::new(program)
            .args(args)
            .current_dir("/")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // A library may complain about a text there, and that is nobody's business.
            .stderr(Stdio::null())
            .spawn()?;
        let (stdin, stdout) = (child.stdin.take(), child.stdout.take());
        // From here on, dropping it ends it.
        let helper = Helper { child, stdin };
        self.count += 1;
        let (number, events) = (self.count, self.events.clone());
        let stdout = stdout.context("no output")?;
        std::thread::Builder::new().name("voice news".into()).stack_size(128 << 10).spawn(
            move || {
                for line in BufReader::new(stdout).split(b'\n') {
                    let Ok(line) = line else { break };
                    if let Ok(news) = serde_json::from_slice(&line)
                        && events.send(Event::News(number, news)).is_err()
                    {
                        return;
                    }
                }
                let _ = events.send(Event::Gone(number));
            },
        )?;
        self.helper = Some(helper);
        Ok(())
    }

    fn pass_on(&mut self, news: Is) {
        match news {
            Is::Listening if self.asked => {
                self.listening = true;
                self.tell(Heard::Listening);
            }
            Is::Level { level } if self.listening => self.tell(Heard::Level(level)),
            Is::Thinking if self.asked => self.tell(Heard::Thinking),
            Is::Heard { text } if self.asked => {
                (self.asked, self.listening) = (false, false);
                self.tell(Heard::Text(text));
            }
            // They belong to a listening that was cancelled.
            Is::Listening | Is::Level { .. } | Is::Thinking | Is::Heard { .. } => {}
            Is::Speaking { on } => {
                (self.speaking, self.owed) = (on, false);
                self.tell(Heard::Speaking(on));
            }
            Is::Failed { why } => {
                if self.asked {
                    // The microphone is never open without her showing it.
                    self.order(&Order::Cancel);
                }
                self.give_up(why);
            }
        }
    }

    /// The helper has ended without being asked to.
    fn lost(&mut self) {
        self.helper = None;
        // While it rests, nobody misses it: the next order starts another.
        if self.asked || self.speaking || self.owed {
            self.give_up("The voice helper has stopped unexpectedly".into());
        }
    }

    fn give_up(&mut self, why: String) {
        (self.asked, self.listening, self.owed) = (false, false, false);
        if std::mem::take(&mut self.speaking) {
            self.tell(Heard::Speaking(false));
        }
        self.tell(Heard::Failed(why));
    }
}

#[cfg(test)]
#[path = "voice_tests.rs"]
mod tests;
