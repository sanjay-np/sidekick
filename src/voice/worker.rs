//! The voice helper: a process of its own that listens and speaks, `sidekick --voice-worker`.
//!
//! Orders come as JSON lines on stdin, news go out the same way on stdout. It ends when stdin
//! closes. The microphone is a child process: it runs only while she listens, and dies with the
//! thread that started it, however that ends. Sound stays in memory, and what is said is written
//! nowhere but in the answer.

use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, BufRead, ErrorKind, Read, Write};
use std::ops::Range;
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use rustix::event::{PollFd, PollFlags, Timespec, poll};

use super::letters::{Careful, spoken};
use super::sherpa::{self, HEARING_RATE, Sherpa, Style};
use super::{Is, Order, VoiceSettings, is_english, setup};

const RATE: usize = HEARING_RATE as usize;
const WINDOW: usize = sherpa::Pauses::WINDOW;

/// Silence for so long ends the question, in samples as all times below.
const PAUSE: usize = RATE * 12 / 10;
/// The model notices the end of speech so much too late.
const LATE: usize = RATE * 3 / 10;
/// The microphone closes after so long without a word, and after so long in any case.
const SILENCE: usize = RATE * 20;
const LONGEST: usize = RATE * 60;
/// A shorter silence between words: a good place to cut.
const BREATH: usize = RATE / 2;
/// The longest stretch the listening model gets at once. It was made for less than 30 seconds.
const STRETCH: usize = RATE * 24;
/// What is kept around speech, so that no sound is cut off.
const EDGE: usize = RATE * 3 / 10;

/// An open microphone always sends something, if only silence.
const STALL: Duration = Duration::from_secs(5);
/// Whether the microphone is muted is known at once, or doesn't matter.
const ASK: Duration = Duration::from_millis(500);
/// Time between two levels.
const LEVEL: Duration = Duration::from_millis(100);
/// How many sentences are made ahead of the one that is playing.
const AHEAD: usize = 2;
/// The pause after each sentence. The model's own ones are as long as they happen to be.
const REST: Duration = Duration::from_millis(300);
/// The player never has less than this to play, or it would stutter.
const RESERVE: Duration = Duration::from_millis(150);

/// Her voices among those of the model, in the order of `voice_name`.
const VOICES: [i32; 5] = [0, 1, 2, 3, 4];

/// Cuts speech into stretches.
pub trait Pauses: Send {
    fn hear(&mut self, samples: &[f32; WINDOW]) -> bool;
    fn finish(&mut self);
    fn next(&mut self) -> Option<Range<usize>>;
}

pub trait Listen: Send {
    fn words(&mut self, samples: &[f32]) -> Result<String>;
}

pub trait Speak: Send {
    /// The sound of a sentence, and its rate. May be cut short when `go_on` says no.
    fn sound(&mut self, sentence: &str, go_on: &dyn Fn() -> bool) -> Result<(Vec<f32>, u32)>;
}

/// Loads the models. Another one in tests.
pub trait Brains: Send + Sync {
    fn pauses(&self) -> Result<Box<dyn Pauses>>;
    fn listener(&self) -> Result<Box<dyn Listen>>;
    fn speaker(&self) -> Result<Box<dyn Speak>>;
}

/// The real models, in their folder.
struct Models {
    folder: PathBuf,
    settings: VoiceSettings,
    library: Mutex<Option<Sherpa>>,
}

impl Models {
    fn library(&self) -> Result<Sherpa> {
        let mut library = lock(&self.library);
        if library.is_none() {
            *library = Some(Sherpa::open(&self.folder.join("lib"))?);
        }
        library.context("the voice library isn't open")
    }
}

impl Brains for Models {
    fn pauses(&self) -> Result<Box<dyn Pauses>> {
        let [breath, longest] = [BREATH, STRETCH].map(|time| time as f32 / RATE as f32);
        let model = self.folder.join("pauses/silero_vad.onnx");
        Ok(Box::new(self.library()?.pauses(&model, breath, longest)?))
    }

    fn listener(&self) -> Result<Box<dyn Listen>> {
        let library = self.library()?;
        let language = self.settings.language;
        if is_english(language) {
            return Ok(Box::new(library.listener(&self.folder.join("listen"))?));
        }
        let listener = library.listener_to_all(&self.folder.join("listen-all"))?;
        Ok(Box::new(Careful { listener, language }))
    }

    fn speaker(&self) -> Result<Box<dyn Speak>> {
        let speaker = self.library()?.speaker(&self.folder.join("speak"))?;
        let voice = VOICES[usize::from(self.settings.name.clamp(1, 5)) - 1];
        // The player raises the pitch by playing faster. So she has to speak slower.
        let speed = 1.0 / raise(self.settings.pitch) as f32;
        let language = self.settings.language;
        Ok(Box::new(Voiced { speaker, style: Style { voice, speed }, language }))
    }
}

struct Voiced {
    speaker: sherpa::Speaker,
    style: Style,
    language: &'static str,
}

impl Pauses for sherpa::Pauses {
    fn hear(&mut self, samples: &[f32; WINDOW]) -> bool {
        self.hear(samples)
    }

    fn finish(&mut self) {
        self.finish();
    }

    fn next(&mut self) -> Option<Range<usize>> {
        self.next()
    }
}

impl Listen for sherpa::Listener {
    fn words(&mut self, samples: &[f32]) -> Result<String> {
        self.words(samples)
    }
}

impl Speak for Voiced {
    fn sound(&mut self, sentence: &str, go_on: &dyn Fn() -> bool) -> Result<(Vec<f32>, u32)> {
        self.speaker.sound(sentence, spoken(sentence, self.language), self.style, go_on)
    }
}

/// How much higher so many half tones are.
fn raise(pitch: f64) -> f64 {
    (pitch / 12.0).exp2()
}

/// The programs for recording and playing: the first one that works.
struct Programs {
    /// They tell whether the microphone is muted. The first one that knows is believed.
    mute: Vec<Vec<String>>,
    record: Vec<Vec<String>>,
    /// `RATE` stands for the samples a second.
    play: Vec<Vec<String>>,
}

impl Programs {
    fn usual() -> Programs {
        let split = |line: &str| line.split(' ').map(str::to_owned).collect::<Vec<String>>();
        Programs {
            mute: vec![
                split("env LC_ALL=C wpctl get-volume @DEFAULT_AUDIO_SOURCE@"),
                split("env LC_ALL=C pactl get-source-mute @DEFAULT_SOURCE@"),
            ],
            record: vec![
                split("pw-record --raw --rate=16000 --channels=1 --format=s16 --latency=50ms -"),
                split(
                    "parec --raw --rate=16000 --channels=1 --format=s16le --latency-msec=50 \
                     --client-name=Sidekick",
                ),
            ],
            play: vec![
                split("pw-play --raw --rate=RATE --channels=1 --format=s16 -"),
                split("pw-cat --playback --raw --rate=RATE --channels=1 --format=s16 -"),
                split(
                    "pacat --playback --raw --rate=RATE --channels=1 --format=s16le \
                     --client-name=Sidekick",
                ),
            ],
        }
    }
}

/// A child that never outlives the thread that started it.
struct Program(Mutex<Child>);

impl Program {
    fn start(command: &[String], stdin: Stdio, stdout: Stdio) -> io::Result<Program> {
        let (name, args) = command.split_first().ok_or(ErrorKind::InvalidInput)?;
        let mut command = Command::new(name);
        command.args(args).stdin(stdin).stdout(stdout).stderr(Stdio::null());
        let parent = rustix::process::getpid();
        // SAFETY: between fork and exec it makes two system calls, and allocates nothing.
        unsafe {
            command.pre_exec(move || {
                die_with_parent()?;
                // The parent may have died just before that.
                if rustix::process::getppid() == Some(parent) {
                    Ok(())
                } else {
                    Err(ErrorKind::BrokenPipe.into())
                }
            });
        }
        command.spawn().map(|child| Program(Mutex::new(child)))
    }

    /// Ends it at once. Nothing happens if it has ended.
    fn kill(&self) {
        let mut child = lock(&self.0);
        let _ = child.kill();
        let _ = child.wait();
    }

    /// Waits for its end, but can be interrupted by `kill`.
    fn wait(&self) -> io::Result<ExitStatus> {
        loop {
            if let Some(status) = lock(&self.0).try_wait()? {
                return Ok(status);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        self.kill();
    }
}

/// The kernel kills this process when the thread that started it ends.
fn die_with_parent() -> io::Result<()> {
    // SAFETY: only sets a property of this process.
    let done = unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as libc::c_ulong) };
    if done == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

/// Nothing is left half done when a thread panics, so the lock is still good.
fn lock<T: ?Sized>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Runs until stdin closes.
pub fn run(settings: VoiceSettings) -> Result<()> {
    // If she crashes, stdin closes as well. This is for a crash of the reading end here.
    let _ = die_with_parent();
    keep_no_traces();
    let folder = setup::folder().context("no home folder")?;
    let out = own_stdout()?;
    let models = Models { folder, settings, library: Mutex::new(None) };
    let worker = Worker::new(Box::new(models), Programs::usual(), settings.pitch, Box::new(out));
    worker.obey(io::stdin().lock());
    // The models may be at work, and end best without any tidying up.
    // SAFETY: ends the process. Its children were ended before.
    unsafe { libc::_exit(0) }
}

/// After a crash, the system may write all memory of a program to the disk, and what was said would
/// be in it. Not from here.
fn keep_no_traces() {
    // SAFETY: only sets a property of this process. Programs it starts are not affected.
    unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0 as libc::c_ulong) };
}

/// Stdout for the news alone: whatever a library prints there goes nowhere.
fn own_stdout() -> Result<File> {
    use std::os::fd::AsFd;
    let own = io::stdout().as_fd().try_clone_to_owned()?;
    let nowhere = File::options().write(true).open("/dev/null")?;
    // SAFETY: both are open, and nothing here has a claim on stdout.
    if unsafe { libc::dup2(nowhere.as_raw_fd(), libc::STDOUT_FILENO) } < 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(own.into())
}

/// What the microphone is doing.
#[derive(Default)]
struct Ear {
    /// Counts up when the listening of before is of no interest any more.
    round: u64,
    open: bool,
    /// She was told that the question is over.
    finish: bool,
    microphone: Option<Arc<Program>>,
}

/// A sentence, ready to be played.
struct Sound {
    bytes: Vec<u8>,
    rate: u32,
}

impl Sound {
    fn new(samples: &[f32], rate: u32) -> Sound {
        let level = |sample: &f32| (sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16;
        Sound { bytes: samples.iter().flat_map(|s| level(s).to_le_bytes()).collect(), rate }
    }

    fn silence(time: Duration, rate: u32) -> Sound {
        Sound { bytes: vec![0; (time.as_secs_f64() * f64::from(rate)) as usize * 2], rate }
    }

    fn time(&self) -> Duration {
        Duration::from_secs_f64(self.bytes.len() as f64 / 2.0 / f64::from(self.rate))
    }
}

#[derive(Default)]
struct Mouth {
    /// Counts up when all that was to be said is dropped.
    round: u64,
    texts: VecDeque<String>,
    /// A sentence is being made.
    making: bool,
    sounds: VecDeque<Sound>,
    player: Option<Arc<Program>>,
    /// She was told that it speaks.
    speaking: bool,
    /// Nothing is said while the microphone is open: it would hear that.
    waits: bool,
}

impl Mouth {
    fn more_comes(&self) -> bool {
        self.making || !self.texts.is_empty() || !self.sounds.is_empty()
    }
}

/// Sound, and where in it somebody speaks.
type Recording = (Vec<f32>, Vec<Range<usize>>);

/// Locks are taken in the order of the fields.
pub struct Worker {
    ear: Mutex<Ear>,
    mouth: Mutex<Mouth>,
    /// Something in `mouth` changed.
    changed: Condvar,
    out: Mutex<Box<dyn Write + Send>>,
    listener: Mutex<Option<Box<dyn Listen>>>,
    brains: Box<dyn Brains>,
    programs: Programs,
    pitch: f64,
}

impl Worker {
    fn new(
        brains: Box<dyn Brains>,
        programs: Programs,
        pitch: f64,
        out: Box<dyn Write + Send>,
    ) -> Arc<Worker> {
        let worker = Arc::new(Worker {
            ear: Mutex::default(),
            mouth: Mutex::default(),
            changed: Condvar::new(),
            out: Mutex::new(out),
            listener: Mutex::new(None),
            brains,
            programs,
            pitch,
        });
        for work in [Worker::make_sounds as fn(&Worker), Worker::play_sounds] {
            let worker = worker.clone();
            std::thread::spawn(move || work(&worker));
        }
        worker
    }

    /// Follows orders until there are no more, then falls silent.
    fn obey(self: &Arc<Worker>, orders: impl BufRead) {
        for line in orders.split(b'\n') {
            let Ok(line) = line else { break };
            match serde_json::from_slice(&line) {
                Ok(Order::Listen) => self.listen(),
                Ok(Order::Finish) => self.finish(),
                Ok(Order::Cancel) => self.cancel(),
                Ok(Order::Say { text }) => {
                    lock(&self.mouth).texts.push_back(text);
                    self.changed.notify_all();
                }
                Ok(Order::Hush) => self.hush(),
                // A newer Sidekick may know more. What it says isn't repeated anywhere.
                Err(_) => {}
            }
        }
        self.cancel();
        self.hush();
    }

    fn tell(&self, news: &Is) {
        let Ok(mut line) = serde_json::to_vec(news) else { return };
        line.push(b'\n');
        let mut out = lock(&self.out);
        // If nobody reads any more, stdin closes too.
        let _ = out.write_all(&line).and_then(|()| out.flush());
    }

    // Listening.

    fn listen(self: &Arc<Worker>) {
        self.hush();
        let mut ear = lock(&self.ear);
        if ear.open {
            return;
        }
        ear.round += 1;
        (ear.open, ear.finish) = (true, false);
        lock(&self.mouth).waits = true;
        let (worker, round) = (self.clone(), ear.round);
        std::thread::spawn(move || {
            if let Err(error) = worker.hear(round) {
                let mut ear = lock(&worker.ear);
                if ear.round == round {
                    worker.close(&mut ear);
                    worker.tell(&Is::Failed { why: format!("{error:#}") });
                }
            }
        });
    }

    /// Sends what was said so far.
    fn finish(&self) {
        let mut ear = lock(&self.ear);
        if ear.open {
            ear.finish = true;
            if let Some(microphone) = ear.microphone.take() {
                microphone.kill();
            }
        }
    }

    /// Forgets what was said, also if it is being read.
    fn cancel(&self) {
        let mut ear = lock(&self.ear);
        ear.round += 1;
        self.close(&mut ear);
    }

    /// The microphone is off when this returns.
    fn close(&self, ear: &mut Ear) {
        ear.open = false;
        if let Some(microphone) = ear.microphone.take() {
            microphone.kill();
        }
        lock(&self.mouth).waits = false;
        self.changed.notify_all();
    }

    /// Tells it only if that listening still counts.
    fn tell_of(&self, round: u64, news: &Is) -> bool {
        let ear = lock(&self.ear);
        let counts = ear.round == round;
        if counts {
            self.tell(news);
        }
        counts
    }

    /// Everything from opening the microphone to the words.
    fn hear(&self, round: u64) -> Result<()> {
        // It would give nothing but silence, and she would wait for a word in vain.
        if let Some(why) = self.programs.mute.iter().find_map(|program| ask_mute(program)) {
            ensure!(why.is_empty(), "{why}");
        }
        std::thread::scope(|scope| {
            let (sender, pauses) = channel();
            // The models load while the microphone runs already.
            let listener = scope.spawn(move || {
                let _ = sender.send(self.brains.pauses());
                let mut listener = lock(&self.listener);
                if listener.is_none() {
                    *listener = Some(self.brains.listener()?);
                }
                Ok::<(), anyhow::Error>(())
            });
            let recorded = self.record(round, &pauses);
            if recorded.is_err() {
                // Now, and not when the models are done.
                let mut ear = lock(&self.ear);
                if ear.round == round {
                    self.close(&mut ear);
                }
            }
            let Some((sound, speech)) = recorded? else { return Ok(()) };
            if !self.tell_of(round, &Is::Thinking) {
                return Ok(());
            }
            let mut words = Vec::new();
            let stretches = stretches(&speech, sound.len());
            if !stretches.is_empty() {
                listener.join().ok().context("the listening model can't be loaded")??;
                let mut listener = lock(&self.listener);
                let listener = listener.as_mut().context("the listening model isn't there")?;
                for stretch in stretches {
                    words.push(listener.words(&sound[stretch])?.trim().to_owned());
                }
            }
            words.retain(|words| !words.is_empty());
            self.tell_of(round, &Is::Heard { text: words.join(" ") });
            Ok(())
        })
    }

    /// Records until the question is over. Returns the sound and where in it somebody speaks, or
    /// None if nobody wants it any more.
    fn record(
        &self,
        round: u64,
        loading: &Receiver<Result<Box<dyn Pauses>>>,
    ) -> Result<Option<Recording>> {
        let mut sound: Vec<f32> = Vec::new();
        let mut pauses: Option<Box<dyn Pauses>> = None;
        let mut watch = Watch::default();
        let mut meter = Meter::default();
        let begin = Instant::now();
        let mut over = false;
        for program in &self.programs.record {
            let Some(mut stream) = self.open_microphone(round, program)? else { continue };
            let mut odd = None;
            loop {
                let mut bytes = [0; 4096];
                let count = match stream.as_mut() {
                    Some(stream) => read_soon(stream, &mut bytes)?,
                    None => 0,
                };
                if lock(&self.ear).round != round {
                    return Ok(None);
                }
                if count == 0 {
                    break;
                }
                if sound.is_empty() && !self.tell_of(round, &Is::Listening) {
                    return Ok(None);
                }
                let bytes = odd.take().into_iter().chain(bytes[..count].iter().copied());
                let bytes: Vec<u8> = bytes.collect();
                let (samples, rest) = bytes.as_chunks();
                odd = rest.first().copied();
                let start = sound.len();
                sound.extend(
                    samples.iter().map(|two| f32::from(i16::from_le_bytes(*two)) / 32768.0),
                );
                if let Some(level) = meter.level(&sound[start..], Instant::now())
                    && !self.tell_of(round, &Is::Level { level })
                {
                    return Ok(None);
                }
                if pauses.is_none() {
                    pauses = match loading.try_recv() {
                        Ok(loaded) => Some(loaded?),
                        Err(TryRecvError::Empty) => None,
                        Err(TryRecvError::Disconnected) => {
                            bail!("the voice models can't be loaded")
                        }
                    };
                }
                if let Some(pauses) = &mut pauses {
                    over = watch.look(&sound, pauses.as_mut());
                }
                // Whatever happens, it doesn't stay open for longer.
                over |= sound.len() >= LONGEST
                    || begin.elapsed().as_secs() > (LONGEST / RATE) as u64 + 1;
                if over {
                    break;
                }
            }
            over |= lock(&self.ear).finish;
            if over || !sound.is_empty() {
                break;
            }
        }
        {
            let mut ear = lock(&self.ear);
            if ear.round != round {
                return Ok(None);
            }
            self.close(&mut ear);
        }
        if sound.is_empty() && !over {
            bail!("The microphone can't be used: neither pw-record nor parec gives any sound");
        }
        let mut pauses = match pauses {
            Some(pauses) => pauses,
            None => loading.recv().context("the voice models can't be loaded")??,
        };
        watch.look(&sound, pauses.as_mut());
        pauses.finish();
        let speech: Vec<_> = std::iter::from_fn(|| pauses.next()).collect();
        if !over && speech.is_empty() {
            bail!("The microphone was switched off");
        }
        Ok(Some((sound, speech)))
    }

    /// None if the program isn't there. Some(None) if there is no need for it any more.
    fn open_microphone(
        &self,
        round: u64,
        program: &[String],
    ) -> Result<Option<Option<ChildStdout>>> {
        // Held while it starts, so that whoever closes it afterwards finds it.
        let mut ear = lock(&self.ear);
        if ear.round != round || ear.finish {
            return Ok(Some(None));
        }
        let program = match Program::start(program, Stdio::null(), Stdio::piped()) {
            Ok(program) => program,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error).context("The microphone can't be opened"),
        };
        let stream = lock(&program.0).stdout.take();
        // The one before has ended by itself.
        ear.microphone = Some(Arc::new(program));
        Ok(Some(stream))
    }

    // Speaking.

    /// Stops speaking at once, and forgets what was to be said.
    fn hush(&self) {
        let mut mouth = lock(&self.mouth);
        self.drop_all(&mut mouth);
    }

    fn drop_all(&self, mouth: &mut Mouth) {
        mouth.round += 1;
        mouth.texts.clear();
        mouth.sounds.clear();
        if let Some(player) = mouth.player.take() {
            player.kill();
        }
        self.fall_silent(mouth);
        self.changed.notify_all();
    }

    fn fall_silent(&self, mouth: &mut Mouth) {
        if std::mem::take(&mut mouth.speaking) {
            self.tell(&Is::Speaking { on: false });
        }
    }

    fn cannot_speak(&self, round: u64, error: &anyhow::Error) {
        let mut mouth = lock(&self.mouth);
        if mouth.round == round {
            self.drop_all(&mut mouth);
            self.tell(&Is::Failed { why: format!("{error:#}") });
        }
    }

    /// A thread of its own: turns texts into sounds, a little ahead of the player.
    fn make_sounds(&self) {
        let mut speaker = None;
        loop {
            let (text, round) = {
                let mouth = lock(&self.mouth);
                let idle = |mouth: &mut Mouth| {
                    mouth.texts.is_empty() || mouth.sounds.len() >= AHEAD || mouth.waits
                };
                let mouth = self.changed.wait_while(mouth, idle);
                let mut mouth = mouth.unwrap_or_else(PoisonError::into_inner);
                let Some(text) = mouth.texts.pop_front() else { continue };
                mouth.making = true;
                (text, mouth.round)
            };
            let made = self.make_sound(&mut speaker, &text, round);
            let mut mouth = lock(&self.mouth);
            mouth.making = false;
            match made {
                Ok(sound) if mouth.round == round => mouth.sounds.extend(sound),
                Ok(_) => {}
                Err(error) => {
                    drop(mouth);
                    self.cannot_speak(round, &error);
                }
            }
            self.changed.notify_all();
        }
    }

    fn make_sound(
        &self,
        speaker: &mut Option<Box<dyn Speak>>,
        text: &str,
        round: u64,
    ) -> Result<Option<Sound>> {
        let speaker = match speaker {
            Some(speaker) => speaker,
            None => speaker.insert(self.brains.speaker()?),
        };
        let (samples, rate) = speaker.sound(text, &|| lock(&self.mouth).round == round)?;
        let samples = trim(&samples, rate as usize / 100);
        // Played faster than it was made, it sounds higher.
        let rate = (f64::from(rate) * raise(self.pitch)).round() as u32;
        Ok((!samples.is_empty() && rate > 0).then(|| {
            let mut sound = Sound::new(samples, rate);
            sound.bytes.extend(Sound::silence(REST, rate).bytes);
            sound
        }))
    }

    /// A thread of its own: plays the sounds.
    fn play_sounds(&self) {
        // The first program that works is kept.
        let mut working = 0;
        loop {
            let mouth = lock(&self.mouth);
            let idle = |mouth: &mut Mouth| mouth.sounds.is_empty() || mouth.waits;
            let mouth = self.changed.wait_while(mouth, idle);
            let mut mouth = mouth.unwrap_or_else(PoisonError::into_inner);
            let round = mouth.round;
            let Some(first) = mouth.sounds.pop_front() else { continue };
            drop(mouth);
            // There is room to make another one.
            self.changed.notify_all();
            let played = loop {
                let Some(program) = self.programs.play.get(working) else {
                    working = 0;
                    break Err(anyhow::anyhow!(
                        "No sound can be played: neither pw-play nor pacat works"
                    ));
                };
                match self.play(program, &first, round) {
                    Ok(true) => break Ok(()),
                    Ok(false) => working += 1,
                    Err(error) => break Err(error),
                }
            };
            if let Err(error) = played {
                self.cannot_speak(round, &error);
            }
        }
    }

    /// Plays `first` and what comes after it, until there is no more. False if this program
    /// doesn't even play the first one.
    fn play(&self, program: &[String], first: &Sound, round: u64) -> Result<bool> {
        let program: Vec<String> =
            program.iter().map(|arg| arg.replace("RATE", &first.rate.to_string())).collect();
        let (player, mut stream) = {
            // Held while it starts, so that a hush afterwards finds it.
            let mut mouth = lock(&self.mouth);
            if mouth.round != round {
                return Ok(true);
            }
            let player = match Program::start(&program, Stdio::piped(), Stdio::null()) {
                Ok(player) => Arc::new(player),
                Err(_) => return Ok(false),
            };
            let stream = lock(&player.0).stdin.take().context("the player takes no sound")?;
            mouth.player = Some(player.clone());
            if !std::mem::replace(&mut mouth.speaking, true) {
                self.tell(&Is::Speaking { on: true });
            }
            (player, stream)
        };
        let mut count = 0;
        // When all that was handed over will have been played.
        let mut until = Instant::now();
        let mut give = |stream: &mut ChildStdin, sound: &Sound| {
            until = until.max(Instant::now()) + sound.time();
            stream.write_all(&sound.bytes).is_ok().then_some(until)
        };
        let mut until = give(&mut stream, first);
        while let Some(end) = until {
            count += 1;
            let sound = {
                let mut mouth = lock(&self.mouth);
                loop {
                    if mouth.round != round {
                        return Ok(true);
                    }
                    if let Some(sound) = mouth.sounds.pop_front() {
                        self.changed.notify_all();
                        break Some(sound);
                    }
                    if !mouth.more_comes() {
                        break None;
                    }
                    // The next sentence isn't ready. Silence keeps the player going, but not a
                    // moment before it is needed.
                    let left = end.saturating_duration_since(Instant::now());
                    let Some(rest) = left.checked_sub(RESERVE).filter(|rest| !rest.is_zero())
                    else {
                        break Some(Sound::silence(RESERVE / 3, first.rate));
                    };
                    let waited = self.changed.wait_timeout(mouth, rest);
                    mouth = waited.unwrap_or_else(PoisonError::into_inner).0;
                }
            };
            let Some(sound) = sound else { break };
            until = give(&mut stream, &sound);
        }
        // It plays what it has, and ends.
        drop(stream);
        let good = player.wait().is_ok_and(|status| status.success()) && until.is_some();
        let mut mouth = lock(&self.mouth);
        if mouth.round != round {
            return Ok(true);
        }
        mouth.player = None;
        if !good {
            if count <= 1 {
                return Ok(false);
            }
            bail!("The sound stopped: {} gave up", program[0]);
        }
        if !mouth.more_comes() {
            self.fall_silent(&mut mouth);
        }
        Ok(true)
    }
}

/// The sound without the silence before and after it, looking at so many samples at a time.
fn trim(samples: &[f32], block: usize) -> &[f32] {
    let blocks = || samples.chunks(block.max(1));
    let loud = |part: &[f32]| part.iter().any(|sample| sample.abs() > 0.01);
    let Some(start) = blocks().position(loud) else { return &[] };
    let end = blocks().rposition(loud).map_or(0, |last| last + 1);
    // Soft sounds begin and end below that.
    let (start, end) = (start.saturating_sub(3) * block, (end + 6) * block);
    &samples[start..end.min(samples.len())]
}

/// Asks a program about the microphone. None if it can't tell.
fn ask_mute(program: &[String]) -> Option<&'static str> {
    let program = Program::start(program, Stdio::null(), Stdio::piped()).ok()?;
    let mut stream = lock(&program.0).stdout.take()?;
    let until = Instant::now() + ASK;
    let mut text = Vec::new();
    loop {
        let mut bytes = [0; 256];
        let left = until.saturating_duration_since(Instant::now());
        match read_within(&mut stream, &mut bytes, left).ok()? {
            0 => return why_silent(&String::from_utf8_lossy(&text)),
            count if text.len() < 4096 => text.extend(&bytes[..count]),
            _ => return None,
        }
    }
}

/// Why nothing can be heard, or "" if something can. Understands `Volume: 0.80 [MUTED]` from wpctl
/// and `Mute: yes` from pactl.
fn why_silent(text: &str) -> Option<&'static str> {
    if let Some(mute) = text.trim().strip_prefix("Mute: ") {
        return Some(if mute == "yes" { "Your microphone is muted" } else { "" });
    }
    let mut words = text.trim().strip_prefix("Volume: ")?.split(' ');
    let off = words.next()?.parse::<f64>().ok()? < 0.005;
    // The key for muting changes only one of the two.
    Some(match (words.next() == Some("[MUTED]"), off) {
        (true, true) => "Your microphone is muted, and its volume is at 0 %",
        (true, false) => "Your microphone is muted",
        (false, true) => "The volume of your microphone is at 0 %",
        (false, false) => "",
    })
}

/// Reads what is there. 0 at the end, an error if nothing comes for too long.
fn read_soon(stream: &mut ChildStdout, bytes: &mut [u8]) -> Result<usize> {
    read_within(stream, bytes, STALL)
}

fn read_within(stream: &mut ChildStdout, bytes: &mut [u8], limit: Duration) -> Result<usize> {
    let limit = Timespec { tv_sec: limit.as_secs() as i64, tv_nsec: limit.subsec_nanos().into() };
    loop {
        match poll(&mut [PollFd::new(&*stream, PollFlags::IN)], Some(&limit)) {
            Ok(0) => bail!("The microphone gives no sound"),
            Ok(_) => {}
            Err(rustix::io::Errno::INTR) => continue,
            Err(error) => return Err(error).context("The microphone can't be read"),
        }
        match stream.read(bytes) {
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            read => return read.context("The microphone can't be read"),
        }
    }
}

/// Decides when the question is over.
#[derive(Default)]
struct Watch {
    /// So much was looked at.
    seen: usize,
    /// Where the last speech ended.
    spoke: Option<usize>,
}

impl Watch {
    /// Looks at what is new. True once enough was said, or nothing for too long.
    fn look(&mut self, sound: &[f32], pauses: &mut dyn Pauses) -> bool {
        while let Some(window) = sound[self.seen..].first_chunk::<WINDOW>() {
            self.seen += WINDOW;
            if pauses.hear(window) {
                self.spoke = Some(self.seen);
            }
        }
        match self.spoke {
            // It says "speech" until the first BREATH of a silence is over.
            Some(end) => self.seen - end >= PAUSE - LATE - BREATH,
            None => self.seen >= SILENCE,
        }
    }
}

/// How loud it is, now and then.
#[derive(Default)]
struct Meter {
    last: Option<Instant>,
    power: f32,
    count: usize,
}

impl Meter {
    fn level(&mut self, samples: &[f32], now: Instant) -> Option<f32> {
        self.power += samples.iter().map(|sample| sample * sample).sum::<f32>();
        self.count += samples.len();
        if self.count == 0 || self.last.is_some_and(|last| now - last < LEVEL) {
            return None;
        }
        let decibels = 10.0 * (self.power / self.count as f32).max(1e-10).log10();
        *self = Meter { last: Some(now), power: 0.0, count: 0 };
        // From the noise of a quiet room to a voice close by.
        let level = ((decibels + 60.0) / 45.0).clamp(0.0, 1.0);
        Some((level * 100.0).round() / 100.0)
    }
}

/// The parts of the sound to listen to: with a little around the speech, and none too long.
fn stretches(speech: &[Range<usize>], end: usize) -> Vec<Range<usize>> {
    let mut all: Vec<Range<usize>> = Vec::new();
    for part in speech {
        let part = part.start.saturating_sub(EDGE)..(part.end + EDGE).min(end);
        match all.last_mut() {
            Some(last) if part.end.saturating_sub(last.start) <= STRETCH => last.end = part.end,
            // The edges of two parts may overlap: no word should be heard twice.
            Some(last) => {
                let start = part.start.max(last.end);
                all.push(start..part.end);
            }
            None => all.push(part),
        }
    }
    all.retain(|part| !part.is_empty());
    all
}

#[cfg(test)]
#[path = "worker_tests.rs"]
mod tests;
