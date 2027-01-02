//! Talking to a running Sidekick: the socket she listens on, and the commands that use it.

use std::collections::VecDeque;
use std::fs;
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use serde::{Deserialize, Serialize};

use crate::chat::MAX_QUESTION;
use crate::clock;
use crate::errands::{self, Errand};
use crate::hook::{self, Report, Turns};
use crate::message::{MAX_NAME, MAX_TEXT, Mood, Note, Post, Request};

/// Longest line she reads: the longest text with every character escaped fits in easily.
const MAX_LINE: usize = 64 << 10;
/// Most programs talking to her at once. One more, and the oldest has to go.
const MAX_OPEN: usize = 16;
/// How long either side waits for the other.
const PATIENCE: Duration = Duration::from_secs(2);
/// Longest time a note stays or notes are held: a week.
const MAX_SECONDS: f64 = 7.0 * 24.0 * 3600.0;

const USAGE: &str = "\
Tell a running Sidekick something:

  sidekick say [--from NAME] [--key KEY] [--for SECONDS] [--mood glad|sad] TEXT...
                         show a note (`-` reads it from stdin, `--for 0` keeps
                         it until it is clicked, `--` ends the options)
  sidekick unsay KEY     take the note with this key back
  sidekick remind WHEN TEXT...
                         have her remind you: 20m, 1h30m, 15:30, tomorrow 9:00
                         or 2027-01-04 9:00
  sidekick reminders     list them with their numbers
  sidekick forget NUMBER take a reminder back
  sidekick focus [MINUTES] [WHAT...]
                         she holds her notes and works along, for 25 minutes if
                         not told otherwise; `focus end` ends it sooner
  sidekick status        she tells what is going on
  sidekick hide
  sidekick show
  sidekick quiet [MINUTES|off]
                         hold all notes, for an hour if not told otherwise
  sidekick chat [new]    open or close her chat box, or begin a new conversation
  sidekick ask TEXT...   ask her something (`-` reads it from stdin)
  sidekick talk          speak to her; once more sends what you said
  sidekick quit
  sidekick hook claude|codex|opencode
                         for the hooks of coding agents
";

/// Names this user's session on this display, for the lock file and the socket.
pub fn session() -> String {
    let var = |name| std::env::var(name).unwrap_or_default();
    let session: String = format!("{}-{}", var("WAYLAND_DISPLAY"), var("DISPLAY"))
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' })
        .collect();
    format!("sidekick-{}-{session}", rustix::process::getuid().as_raw())
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Command {
    Say,
    Unsay,
    Hide,
    Show,
    Quiet,
    Chat,
    NewChat,
    Ask,
    Talk,
    Remind,
    Forget,
    Focus,
    Status,
    Quit,
    /// From a coding agent's hook.
    Agent,
}

/// One line to her.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
struct Line {
    cmd: Command,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    seconds: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mood: Option<Mood>,
    #[serde(skip_serializing_if = "Option::is_none")]
    report: Option<Report>,
}

impl Command {
    /// What the errand is called that it gives her, if it does.
    fn verb(self) -> Option<&'static str> {
        match self {
            Command::Remind => Some("remind"),
            Command::Forget => Some("forget"),
            Command::Focus => Some("focus"),
            _ => None,
        }
    }
}

impl Line {
    /// What she is to do for the user.
    fn errand(&self, now: i64) -> Result<Errand> {
        let verb = self.cmd.verb().context("that is no errand")?;
        Errand::parse(verb, self.text.as_deref().unwrap_or_default(), now)
    }

    fn new(cmd: Command) -> Line {
        Line { cmd, text: None, from: None, key: None, seconds: None, mood: None, report: None }
    }

    /// Cleaned and checked. Both sides do this: the command to complain at once, and she because
    /// anything may have written the line.
    fn checked(mut self) -> Result<Line> {
        let most = if self.cmd == Command::Ask { MAX_QUESTION } else { MAX_TEXT };
        self.text = self.text.map(|text| clean(&text, most)).filter(|text| !text.is_empty());
        self.from = self.from.map(|from| name(&from)).filter(|from| !from.is_empty());
        self.key = self.key.map(|key| name(&key)).filter(|key| !key.is_empty());
        if let Some(report) = &mut self.report {
            report.session = name(&report.session);
            report.folder = name(&report.folder);
            report.by = report.by.as_deref().map(name);
        }
        match self.cmd {
            Command::Say | Command::Ask if self.text.is_none() => bail!("text is empty"),
            // Complains if it can't be understood.
            cmd if cmd.verb().is_some() => drop(self.errand(clock::now())?),
            Command::Unsay if self.key.is_none() => bail!("key is empty"),
            Command::Agent if self.report.is_none() => bail!("report is missing"),
            _ => {}
        }
        if self.seconds.is_some_and(|seconds| !(0.0..=MAX_SECONDS).contains(&seconds)) {
            bail!("the time must be between 0 and a week");
        }
        Ok(self)
    }
}

#[derive(Debug, Deserialize, Serialize)]
struct Answer {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

/// Plain text of at most `max` characters. Control characters go, except line breaks.
pub fn clean(text: &str, max: usize) -> String {
    let text: String = text
        .chars()
        .map(|c| if c == '\t' { ' ' } else { c })
        .filter(|c| !c.is_control() || *c == '\n')
        .collect();
    let text = text.trim();
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let short: String = text.chars().take(max.saturating_sub(1)).collect();
    format!("{}…", short.trim_end())
}

/// A name or key: one short line.
pub fn name(text: &str) -> String {
    clean(&text.replace('\n', " "), MAX_NAME)
}

/// Runs `sidekick say` and the like. None if the arguments are not such a command.
pub fn cli(args: &[String]) -> Option<ExitCode> {
    let (word, rest) = args.split_first()?;
    let cmd = match word.as_str() {
        "say" => Command::Say,
        "unsay" => Command::Unsay,
        "hide" => Command::Hide,
        "show" => Command::Show,
        "quiet" => Command::Quiet,
        "chat" => Command::Chat,
        "ask" => Command::Ask,
        "talk" => Command::Talk,
        "remind" if rest.is_empty() => return Some(list()),
        "reminders" => return Some(list()),
        "remind" => Command::Remind,
        "forget" => Command::Forget,
        "focus" => Command::Focus,
        "status" => Command::Status,
        "quit" => Command::Quit,
        "hook" => return Some(hook::run(rest)),
        _ => return None,
    };
    let line = match parse(cmd, rest, &mut std::io::stdin()) {
        Ok(Some(line)) => line,
        Ok(None) => {
            let _ = write!(std::io::stdout(), "{USAGE}");
            return Some(ExitCode::SUCCESS);
        }
        Err(error) => {
            eprintln!("sidekick: {error:#}");
            return Some(ExitCode::from(2));
        }
    };
    let now = clock::now();
    let errand = line.errand(now).ok();
    let sent = reach(false).and_then(|stream| {
        errand.as_ref().map_or(Ok(()), errands::check)?;
        ask(stream, &line)
    });
    Some(match sent {
        Ok(Answer { ok: true, .. }) => {
            if let Some(Errand::Remind { at, text }) = errand {
                let _ = writeln!(std::io::stdout(), "{} {text}", clock::tell(at, now));
            }
            ExitCode::SUCCESS
        }
        Ok(Answer { error, .. }) => {
            eprintln!("sidekick: {}", error.as_deref().unwrap_or("she refused"));
            ExitCode::from(2)
        }
        Err(error) => {
            eprintln!("sidekick: {error:#}");
            ExitCode::from(1)
        }
    })
}

/// Her reminders, as her file has them.
fn list() -> ExitCode {
    let _ = writeln!(std::io::stdout(), "{}", errands::list(clock::now()));
    ExitCode::SUCCESS
}

/// Reads the arguments of a command. None if they ask for help.
fn parse(cmd: Command, args: &[String], stdin: &mut dyn Read) -> Result<Option<Line>> {
    let mut line = Line::new(cmd);
    let mut words: Vec<&str> = Vec::new();
    let mut args = args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        let (option, inline) = match arg.split_once('=') {
            Some((option, value)) if option.starts_with("--") => (option, Some(value)),
            _ => (arg, None),
        };
        let mut value =
            || inline.or_else(|| args.next()).with_context(|| format!("{option} needs a value"));
        match option {
            "--from" if cmd == Command::Say => line.from = Some(value()?.to_owned()),
            "--key" if cmd == Command::Say => line.key = Some(value()?.to_owned()),
            "--for" if cmd == Command::Say => line.seconds = Some(number(value()?)?),
            "--mood" if cmd == Command::Say => {
                line.mood = Some(match value()? {
                    "glad" => Mood::Glad,
                    "sad" => Mood::Sad,
                    "plain" => Mood::Plain,
                    other => bail!("--mood is glad, sad or plain, not \"{other}\""),
                });
            }
            "--help" => return Ok(None),
            "--" => words.extend(args.by_ref()),
            _ if option.starts_with("--") => {
                bail!("unknown option \"{option}\" (write -- before a text that starts with --)")
            }
            _ => words.push(arg),
        }
    }
    match (cmd, words.as_slice()) {
        (Command::Say | Command::Ask, ["-"]) => {
            // More than she shows, so that she knows where to put the "…".
            let mut text = Vec::new();
            stdin.take(MAX_LINE as u64).read_to_end(&mut text).context("cannot read stdin")?;
            line.text = Some(String::from_utf8_lossy(&text).into_owned());
        }
        (Command::Chat, ["new"]) => line.cmd = Command::NewChat,
        (
            Command::Say | Command::Ask | Command::Remind | Command::Forget | Command::Focus,
            words,
        ) => line.text = Some(words.join(" ")),
        (Command::Unsay, [key]) => line.key = Some((*key).to_owned()),
        (Command::Unsay, _) => bail!("unsay needs one key"),
        (Command::Quiet, []) => {}
        (Command::Quiet, ["off"]) => line.seconds = Some(0.0),
        (Command::Quiet, [minutes]) => line.seconds = Some(number(minutes)? * 60.0),
        (_, []) => {}
        (_, [word, ..]) => bail!("\"{word}\" is one word too many"),
    }
    line.checked().map(Some)
}

fn number(text: &str) -> Result<f64> {
    text.parse().ok().with_context(|| format!("\"{text}\" is not a number"))
}

/// Passes on what an agent's hook has to say, without waiting for an answer.
pub fn report(report: Report) -> Result<()> {
    let line = Line { report: Some(report), ..Line::new(Command::Agent) }.checked()?;
    // Agents may run in a service that is older than the session: its display is no help then.
    write_line(&mut reach(true)?, &line)
}

fn write_line(stream: &mut UnixStream, value: &impl Serialize) -> Result<()> {
    let mut bytes = serde_json::to_vec(value)?;
    bytes.push(b'\n');
    Ok(stream.write_all(&bytes)?)
}

fn ask(mut stream: UnixStream, line: &Line) -> Result<Answer> {
    let mut talk = || -> Result<Answer> {
        stream.set_read_timeout(Some(PATIENCE))?;
        stream.set_write_timeout(Some(PATIENCE))?;
        write_line(&mut stream, line)?;
        let mut answer = String::new();
        BufReader::new((&stream).take(MAX_LINE as u64)).read_line(&mut answer)?;
        Ok(serde_json::from_str(&answer)?)
    };
    talk().ok().context("she doesn't answer")
}

/// Connects to her. Without a display, or if it leads nowhere and `any` of this user's will do,
/// to the only Sidekick there is.
fn reach(any: bool) -> Result<UnixStream> {
    let shown = |name| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    let session = (shown("WAYLAND_DISPLAY") || shown("DISPLAY")).then(session);
    reach_in(&runtime_dir()?, session.as_deref(), any)
}

fn reach_in(dir: &Path, session: Option<&str>, any: bool) -> Result<UnixStream> {
    if let Some(session) = session {
        match UnixStream::connect(dir.join(format!("{session}.sock"))) {
            Ok(stream) => return Ok(stream),
            Err(_) if any => {}
            Err(_) => bail!("she isn't running"),
        }
    }
    let prefix = format!("sidekick-{}-", rustix::process::getuid().as_raw());
    let mut found = fs::read_dir(dir)?.flatten().filter_map(|entry| {
        let file = entry.file_name();
        let file = file.to_str()?;
        // The file may be left over from one who was killed.
        (file.starts_with(&prefix) && file.ends_with(".sock"))
            .then(|| UnixStream::connect(entry.path()).ok())?
    });
    match (found.next(), found.next()) {
        (Some(only), None) => Ok(only),
        (None, _) => bail!("she isn't running"),
        _ => bail!("more than one is running: WAYLAND_DISPLAY or DISPLAY must say which"),
    }
}

/// The user's own folder for sockets. Anything less private will not do.
fn runtime_dir() -> Result<PathBuf> {
    let user = rustix::process::getuid().as_raw();
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    let dir = dir
        .filter(|dir| dir.is_absolute())
        .unwrap_or_else(|| PathBuf::from(format!("/run/user/{user}")));
    check_private(&dir)?;
    Ok(dir)
}

fn check_private(dir: &Path) -> Result<()> {
    let about = fs::metadata(dir).with_context(|| format!("cannot use {}", dir.display()))?;
    let user = rustix::process::getuid().as_raw();
    if !about.is_dir() || about.uid() != user || about.mode() & 0o077 != 0 {
        bail!("{} is not a private folder of this user", dir.display());
    }
    Ok(())
}

/// Listens until dropped.
pub struct Server {
    path: PathBuf,
    /// Closing it tells the thread to end.
    stop: Option<UnixStream>,
    thread: Option<JoinHandle<()>>,
}

/// Only one Sidekick per session may call this: the one that holds the session's lock.
/// `agent_after`: shorter turns of coding agents are not worth a note when they end.
/// `chat`: whether she can be talked to. `voice`: also aloud.
pub fn serve(post: Post, agent_after: Duration, chat: bool, voice: bool) -> Result<Server> {
    serve_at(runtime_dir()?.join(format!("{}.sock", session())), post, agent_after, chat, voice)
}

fn serve_at(
    path: PathBuf,
    post: Post,
    agent_after: Duration,
    chat: bool,
    voice: bool,
) -> Result<Server> {
    match fs::symlink_metadata(&path) {
        // Left behind by one who was killed: whoever holds the lock is the only one.
        Ok(about) if about.file_type().is_socket() => fs::remove_file(&path)?,
        Ok(_) => bail!("{} is in the way", path.display()),
        Err(_) => {}
    }
    let context = || format!("cannot listen on {}", path.display());
    let listener = UnixListener::bind(&path).with_context(context)?;
    let (stop, stopped) = UnixStream::pair()?;
    // From here on, dropping it cleans up.
    let mut server = Server { path: path.clone(), stop: Some(stop), thread: None };
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).with_context(context)?;
    listener.set_nonblocking(true)?;
    let ear = Ear { post, turns: Turns::new(agent_after), start: Instant::now(), chat, voice };
    let thread = std::thread::Builder::new()
        .name("control".into())
        .stack_size(128 << 10)
        .spawn(move || listen(&listener, &stopped, ear))?;
    server.thread = Some(thread);
    Ok(server)
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        let _ = fs::remove_file(&self.path);
    }
}

/// A program that talks to her.
struct Caller {
    stream: UnixStream,
    /// What came since the last whole line.
    heard: VecDeque<u8>,
    /// When she loses patience.
    until: Instant,
}

/// One thread serves everybody and waits for nobody in particular, so nobody can hold it up.
fn listen(listener: &UnixListener, stopped: &UnixStream, mut ear: Ear) {
    let mut callers: Vec<Caller> = Vec::new();
    loop {
        let now = Instant::now();
        callers.retain(|caller| caller.until > now);
        let time = callers.iter().map(|caller| caller.until - now).min().map(|time| Timespec {
            tv_sec: time.as_secs() as i64,
            tv_nsec: time.subsec_nanos().into(),
        });
        let mut fds =
            vec![PollFd::new(stopped, PollFlags::IN), PollFd::new(listener, PollFlags::IN)];
        fds.extend(callers.iter().map(|caller| PollFd::new(&caller.stream, PollFlags::IN)));
        match poll(&mut fds, time.as_ref()) {
            Ok(_) => {}
            Err(rustix::io::Errno::INTR) => continue,
            Err(_) => return,
        }
        let mut ready =
            fds.iter().map(|fd| !fd.revents().is_empty()).collect::<Vec<_>>().into_iter();
        drop(fds);
        if ready.next() == Some(true) {
            return;
        }
        let knock = ready.next() == Some(true);
        callers.retain_mut(|caller| ready.next() != Some(true) || caller.listen(&mut ear));
        if !knock {
            continue;
        }
        match listener.accept() {
            Ok((stream, _)) if stream.set_nonblocking(true).is_ok() => {
                if callers.len() >= MAX_OPEN {
                    callers.remove(0);
                }
                let until = Instant::now() + PATIENCE;
                callers.push(Caller { stream, heard: VecDeque::new(), until });
            }
            Ok(_) => {}
            Err(error)
                if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {}
            // Out of file handles, most likely. The caller keeps knocking: don't spin.
            Err(_) => std::thread::sleep(Duration::from_millis(200)),
        }
    }
}

impl Caller {
    /// Reads what is there and answers whole lines. False when the talk is over.
    fn listen(&mut self, ear: &mut Ear) -> bool {
        let mut bytes = [0; 4096];
        let count = match self.stream.read(&mut bytes) {
            Ok(count) => count,
            Err(error) => {
                return matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted);
            }
        };
        self.heard.extend(&bytes[..count]);
        if count == 0 && !self.heard.is_empty() {
            // The last line may lack its end.
            self.heard.push_back(b'\n');
        }
        while let Some(end) = self.heard.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = self.heard.drain(..=end).collect();
            if !line.trim_ascii().is_empty() && !self.answer(ear.hear(&line)) {
                return false;
            }
            self.until = Instant::now() + PATIENCE;
        }
        if self.heard.len() > MAX_LINE {
            self.answer(Some(Err(anyhow::anyhow!("the line is too long"))));
            return false;
        }
        count > 0
    }

    /// Never waits: whoever doesn't read the answers can go.
    fn answer(&mut self, heard: Option<Result<()>>) -> bool {
        let Some(heard) = heard else { return false };
        let error = heard.err().map(|error| clean(&format!("{error:#}"), MAX_TEXT));
        write_line(&mut self.stream, &Answer { ok: error.is_none(), error }).is_ok()
    }
}

/// Understands the lines and passes them on.
struct Ear {
    post: Post,
    turns: Turns,
    start: Instant,
    chat: bool,
    voice: bool,
}

impl Ear {
    /// None if she is leaving.
    fn hear(&mut self, line: &[u8]) -> Option<Result<()>> {
        match self.understand(line, self.start.elapsed().as_secs_f64()) {
            Ok(requests) => {
                requests.into_iter().all(|request| self.post.send(request)).then_some(Ok(()))
            }
            Err(error) => Some(Err(error)),
        }
    }

    /// What the line asks for. A coding agent's may also be news for her alone.
    fn understand(&mut self, line: &[u8], now: f64) -> Result<Vec<Request>> {
        let line = serde_json::from_slice::<Line>(line)?.checked()?;
        if line.cmd.verb().is_some() {
            return Ok(vec![Request::Errand(line.errand(clock::now())?)]);
        }
        let Line { cmd, text, from, key, seconds, mood, report } = line;
        if cmd == Command::Talk && !(self.chat && self.voice) {
            bail!("voice is off; the README tells how to switch it on");
        }
        if matches!(cmd, Command::Chat | Command::NewChat | Command::Ask) && !self.chat {
            bail!("chat is off; `chat = true` in her settings switches it on");
        }
        Ok(vec![match cmd {
            Command::Say => {
                let mood = mood.unwrap_or_default();
                Request::Say(Note {
                    text: text.unwrap_or_default(),
                    from,
                    key,
                    seconds,
                    mood,
                    ..Note::default()
                })
            }
            Command::Unsay => Request::Unsay(key.unwrap_or_default()),
            Command::Hide => Request::Hide,
            Command::Show => Request::Show,
            Command::Quiet => {
                Request::Quiet(Some(seconds.unwrap_or(3600.0)).filter(|seconds| *seconds > 0.0))
            }
            Command::Chat => Request::Chat,
            Command::NewChat => Request::NewChat,
            Command::Ask => Request::Ask(text.unwrap_or_default()),
            Command::Talk => Request::Talk,
            Command::Status => Request::Status,
            Command::Quit => Request::Quit,
            Command::Remind | Command::Forget | Command::Focus => bail!("that is no errand"),
            Command::Agent => {
                let report = report.context("report is missing")?;
                let news = self.turns.report(report, now)?;
                let agents = Request::Agents(self.turns.at_work(now));
                return Ok(news.into_iter().chain([agents]).collect());
            }
        }])
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{Receiver, channel};

    use super::*;
    use crate::hook::{Agent, Event};

    /// A private folder that is gone after the test.
    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Dir {
            let dir = std::env::temp_dir().join(format!("sidekick-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir(&dir).unwrap();
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
            Dir(dir)
        }

        fn socket(&self, session: &str) -> PathBuf {
            self.0.join(format!("{}.sock", named(session)))
        }

        fn serve(&self, session: &str) -> (Server, Receiver<Request>) {
            let (sender, requests) = channel();
            let post = Post::new(sender, UnixStream::pair().unwrap().0);
            (serve_at(self.socket(session), post, Duration::ZERO, true, true).unwrap(), requests)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn named(session: &str) -> String {
        format!("sidekick-{}-{session}", rustix::process::getuid().as_raw())
    }

    fn arguments(cmd: Command, args: &[&str], stdin: &str) -> Result<Option<Line>> {
        let args: Vec<String> = args.iter().map(ToString::to_string).collect();
        parse(cmd, &args, &mut stdin.as_bytes())
    }

    /// What she would do about these arguments, sent as a line.
    fn request(cmd: Command, args: &[&str], stdin: &str) -> Result<Request> {
        let line = serde_json::to_vec(&arguments(cmd, args, stdin)?.unwrap())?;
        Ok(ear().understand(&line, 0.0)?.remove(0))
    }

    fn ear() -> Ear {
        let post = Post::new(channel().0, UnixStream::pair().unwrap().0);
        Ear {
            post,
            turns: Turns::new(Duration::ZERO),
            start: Instant::now(),
            chat: true,
            voice: true,
        }
    }

    fn say(text: &str) -> Request {
        Request::Say(Note { text: text.into(), ..Note::default() })
    }

    /// One line there and one back.
    fn talk(stream: &UnixStream, line: &str) -> String {
        stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let mut writer = stream;
        writer.write_all(line.as_bytes()).unwrap();
        let mut answer = String::new();
        BufReader::new(stream).read_line(&mut answer).unwrap();
        answer
    }

    #[test]
    fn text_is_cleaned() {
        assert_eq!(clean(" a\tb\r\nc\x1b\0\u{85} \n", 9), "a b\nc");
        assert_eq!(clean("ééééé", 5), "ééééé");
        assert_eq!(clean("éééééé", 5), "éééé…");
        assert_eq!(clean("abc  def", 5), "abc…");
        assert_eq!(name("a\nb"), "a b");
        assert_eq!(name(&"x".repeat(100)).chars().count(), MAX_NAME);
    }

    #[test]
    fn say_takes_options_anywhere_until_two_dashes() {
        let args = [
            "--from", "make", "build", "--key=b", "--for", "2.5", "--mood", "sad", "is", "--",
            "--done",
        ];
        let note = Note {
            text: "build is --done".into(),
            from: Some("make".into()),
            key: Some("b".into()),
            seconds: Some(2.5),
            mood: Mood::Sad,
            ..Note::default()
        };
        assert_eq!(request(Command::Say, &args, "").unwrap(), Request::Say(note));
        assert_eq!(request(Command::Say, &["-"], "a\nb\n").unwrap(), say("a\nb"));
        assert_eq!(request(Command::Say, &["-", "-5"], "x").unwrap(), say("- -5"));
        assert!(arguments(Command::Say, &["--help"], "").unwrap().is_none());
    }

    #[test]
    fn long_text_from_stdin_fits_in_a_line() {
        let Ok(Request::Say(note)) = request(Command::Say, &["-"], &"\"é".repeat(1 << 20)) else {
            panic!()
        };
        assert_eq!(note.text.chars().count(), MAX_TEXT);
        assert!(note.text.ends_with('…'));
    }

    #[test]
    fn the_other_commands() {
        assert_eq!(request(Command::Unsay, &["b"], "").unwrap(), Request::Unsay("b".into()));
        assert_eq!(request(Command::Quiet, &[], "").unwrap(), Request::Quiet(Some(3600.0)));
        assert_eq!(request(Command::Quiet, &["5"], "").unwrap(), Request::Quiet(Some(300.0)));
        assert_eq!(request(Command::Quiet, &["off"], "").unwrap(), Request::Quiet(None));
        assert_eq!(request(Command::Hide, &[], "").unwrap(), Request::Hide);
        assert_eq!(request(Command::Show, &[], "").unwrap(), Request::Show);
        assert_eq!(request(Command::Quit, &[], "").unwrap(), Request::Quit);
        assert_eq!(request(Command::Status, &[], "").unwrap(), Request::Status);
    }

    #[test]
    fn errands_are_read_on_both_sides() {
        let errand = |cmd, args: &[&str]| match request(cmd, args, "").unwrap() {
            Request::Errand(errand) => errand,
            other => panic!("{other:?}"),
        };
        let now = clock::now();
        let Errand::Remind { at, text } = errand(Command::Remind, &["20m", "call", "Ram"]) else {
            panic!()
        };
        assert!((now + 1200..now + 1210).contains(&at) && text == "call Ram");
        assert_eq!(errand(Command::Forget, &["3"]), Errand::Forget(3));
        assert_eq!(errand(Command::Focus, &["end"]), Errand::EndFocus);
        let session = Errand::Focus { minutes: 25, on: String::new() };
        assert_eq!(errand(Command::Focus, &[]), session);
    }

    #[test]
    fn wrong_commands_are_refused() {
        for (cmd, args) in [
            (Command::Say, &[][..]),
            (Command::Say, &[" \x07 "]),
            (Command::Say, &["--from"]),
            (Command::Say, &["--for", "-1", "x"]),
            (Command::Say, &["--for", "NaN", "x"]),
            (Command::Say, &["--for", "inf", "x"]),
            (Command::Say, &["--loud", "x"]),
            (Command::Say, &["--mood", "odd", "x"]),
            (Command::Unsay, &["--mood", "sad", "x"]),
            (Command::Unsay, &[]),
            (Command::Unsay, &["a", "b"]),
            (Command::Unsay, &[""]),
            (Command::Quiet, &["soon"]),
            (Command::Quiet, &["1", "2"]),
            (Command::Hide, &["now"]),
            (Command::Hide, &["--key", "x"]),
            (Command::Remind, &["tea"]),
            (Command::Remind, &["20m"]),
            (Command::Forget, &[]),
            (Command::Focus, &["300"]),
            (Command::Status, &["now"]),
        ] {
            assert!(arguments(cmd, args, "").is_err(), "{cmd:?} {args:?}");
        }
        let args = |args: &[&str]| args.iter().map(ToString::to_string).collect::<Vec<_>>();
        assert_eq!(cli(&args(&["say"])), Some(ExitCode::from(2)));
        assert_eq!(cli(&args(&["--log", "say"])), None);
        assert_eq!(cli(&[]), None);
    }

    #[test]
    fn she_trusts_no_line() {
        let long = format!(r#"{{"cmd":"say","text":"{}\u0007"}}"#, "x".repeat(5000));
        let heard = ear().understand(long.as_bytes(), 0.0).unwrap();
        let [Request::Say(note)] = heard.as_slice() else { panic!() };
        assert_eq!(note.text.chars().count(), MAX_TEXT);
        let deep = "[".repeat(MAX_LINE);
        let deep_value = format!(r#"{{"x":{}"#, "[".repeat(MAX_LINE - 10));
        for line in [
            "",
            "null",
            "[]",
            "{}",
            r#"{"cmd":"say"}"#,
            r#"{"cmd":"say","text":"\u0000"}"#,
            r#"{"cmd":"say","text":5}"#,
            r#"{"cmd":"say","text":"x","seconds":-1}"#,
            r#"{"cmd":"say","text":"x","seconds":1e999}"#,
            r#"{"cmd":"unsay","key":"\n"}"#,
            r#"{"cmd":"agent"}"#,
            r#"{"cmd":"locked"}"#,
            r#"{"cmd":"remind"}"#,
            r#"{"cmd":"remind","text":"soon tea"}"#,
            r#"{"cmd":"focus","text":"9000"}"#,
            r#"{"cmd":"forget","text":"all"}"#,
            &deep,
            &deep_value,
        ] {
            assert!(ear().understand(line.as_bytes(), 0.0).is_err(), "{line:.60}");
        }
        assert!(ear().understand(b"{\"cmd\":\"say\",\"text\":\"\xff\"}", 0.0).is_err());
    }

    #[test]
    fn she_answers_and_passes_on() {
        let dir = Dir::new("answers");
        let (server, requests) = dir.serve("a");
        let mode = fs::metadata(dir.socket("a")).unwrap().mode();
        assert_eq!(mode & 0o777, 0o600);
        let stream = reach_in(&dir.0, Some(&named("a")), false).unwrap();
        assert_eq!(talk(&stream, "{\"cmd\":\"say\",\"text\":\"hi\"}\n"), "{\"ok\":true}\n");
        assert_eq!(requests.recv().unwrap(), say("hi"));
        assert!(talk(&stream, "nonsense\n").starts_with("{\"ok\":false,\"error\":\""));
        assert_eq!(talk(&stream, "\n{\"cmd\":\"hide\"}\n"), "{\"ok\":true}\n");
        assert_eq!(requests.recv().unwrap(), Request::Hide);
        // A last line without an end counts too.
        (&stream).write_all(b"{\"cmd\":\"show\"}").unwrap();
        stream.shutdown(std::net::Shutdown::Write).unwrap();
        assert_eq!(requests.recv_timeout(Duration::from_secs(10)).unwrap(), Request::Show);

        let line = arguments(Command::Quiet, &["off"], "").unwrap().unwrap();
        let answer = ask(reach_in(&dir.0, None, false).unwrap(), &line).unwrap();
        assert!(answer.ok);
        assert_eq!(requests.recv().unwrap(), Request::Quiet(None));
        drop(server);
        assert!(!dir.socket("a").exists());
        assert!(reach_in(&dir.0, None, true).is_err());
    }

    #[test]
    fn nobody_can_hold_her_up() {
        let dir = Dir::new("hostile");
        let (_server, requests) = dir.serve("a");
        let connect = || UnixStream::connect(dir.socket("a")).unwrap();
        // Silent ones, slow ones and half lines, more than she lets in.
        let mut silent: Vec<UnixStream> = (0..MAX_OPEN * 3).map(|_| connect()).collect();
        for stream in &mut silent {
            let _ = stream.write_all(b"{\"cmd\":");
        }
        let start = Instant::now();
        assert_eq!(talk(&connect(), "{\"cmd\":\"hide\"}\n"), "{\"ok\":true}\n");
        assert!(start.elapsed() < PATIENCE / 2);
        // One who never ends a line.
        let mut endless = connect();
        endless.set_write_timeout(Some(Duration::from_secs(10))).unwrap();
        while endless.write_all(&[b'x'; 4096]).is_ok() {}
        // One who asks and asks and never listens.
        let mut deaf = connect();
        deaf.set_write_timeout(Some(Duration::from_secs(10))).unwrap();
        while deaf.write_all(&b"{\"cmd\":\"nothing\"}\n".repeat(100)).is_ok() {}
        assert_eq!(talk(&connect(), "{\"cmd\":\"show\"}\n"), "{\"ok\":true}\n");
        assert_eq!(requests.try_iter().collect::<Vec<_>>(), [Request::Hide, Request::Show]);
        // The silent ones are gone after a while.
        for stream in &mut silent {
            stream.set_read_timeout(Some(PATIENCE * 3)).unwrap();
            assert!(matches!(stream.read(&mut [0]), Ok(0)) || stream.take_error().is_ok());
        }
    }

    #[test]
    fn she_leaves_other_files_alone() {
        let dir = Dir::new("stale");
        let path = dir.socket("a");
        fs::write(&path, "precious").unwrap();
        let post = Post::new(channel().0, UnixStream::pair().unwrap().0);
        assert!(serve_at(path.clone(), post, Duration::ZERO, true, true).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "precious");
        fs::remove_file(&path).unwrap();
        // The socket of one who was killed is nobody's.
        drop(UnixListener::bind(&path).unwrap());
        assert!(path.exists());
        let (_server, _requests) = dir.serve("a");
        assert!(reach_in(&dir.0, Some(&named("a")), false).is_ok());
    }

    #[test]
    fn the_only_one_is_found_without_a_display() {
        let dir = Dir::new("find");
        assert!(reach_in(&dir.0, None, false).is_err());
        let (first, _requests) = dir.serve("a");
        drop(UnixListener::bind(dir.socket("dead")).unwrap());
        assert!(reach_in(&dir.0, None, false).is_ok());
        assert!(reach_in(&dir.0, Some(&named("b")), false).is_err());
        assert!(reach_in(&dir.0, Some(&named("b")), true).is_ok());
        let (_second, _requests) = dir.serve("b");
        assert!(reach_in(&dir.0, None, false).is_err());
        assert!(reach_in(&dir.0, Some(&named("b")), true).is_ok());
        drop(first);
        assert!(reach_in(&dir.0, None, false).is_ok());
    }

    #[test]
    fn only_a_private_folder_will_do() {
        let dir = Dir::new("private");
        assert!(check_private(&dir.0).is_ok());
        assert!(check_private(&dir.0.join("nothing")).is_err());
        assert!(check_private(Path::new("/")).is_err());
        for mode in [0o755, 0o710, 0o701, 0o777] {
            fs::set_permissions(&dir.0, fs::Permissions::from_mode(mode)).unwrap();
            assert!(check_private(&dir.0).is_err(), "{mode:o}");
        }
    }

    #[test]
    fn a_report_carries_no_more_than_it_must() {
        let report = Report {
            agent: Agent::OpenCode,
            event: Event::Needs,
            session: "s\n1".into(),
            by: None,
            folder: "x".repeat(500),
        };
        let line = Line { report: Some(report), ..Line::new(Command::Agent) }.checked().unwrap();
        let text = serde_json::to_string(&line).unwrap();
        let folder = format!("{}…", "x".repeat(MAX_NAME - 1));
        assert_eq!(
            text,
            format!(
                "{{\"cmd\":\"agent\",\"report\":{{\"agent\":\"opencode\",\"event\":\"needs\",\
                 \"session\":\"s 1\",\"folder\":\"{folder}\"}}}}"
            )
        );
        let heard = ear().understand(text.as_bytes(), 0.0).unwrap();
        let [Request::Say(note), Request::Agents(at_work)] = heard.as_slice() else { panic!() };
        assert!(at_work.len() == 1 && at_work[0].waits);
        assert_eq!(note.key.as_deref(), Some("opencode:s 1"));
    }
}
