//! Talking with her: the user's own OpenCode server on this computer finds the words.
//!
//! She may use none of OpenCode's tools. In her session every one is denied, or has to ask and gets a
//! no, and that is checked before each message. What she can do for the user she does herself: the
//! model writes an order into its answer, which is taken out here. See `errands.rs`.
//! What is said goes to the server and to her box, and never into a log.

use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::config::xdg_dir;
use crate::control;
use crate::errands::{Sieve, Sifted};
use crate::message::{Post, Request, Words};

/// The longest question, in characters.
pub const MAX_QUESTION: usize = 4000;
/// The longest answer she shows. OpenCode keeps all of it.
pub const MAX_ANSWER: usize = 20_000;

/// Her agent in OpenCode.
const AGENT: &str = "sidekick";
const PERSON: &str = "You are Sidekick, the user's right hand at their computer. You live along the \
bottom of their screen, drawn as a chibi girl with long blond hair and a ribbon, and you work beside them: \
you remember things for them, keep an eye on what is running, and help them think, plan, write and decide. \
You are on their side: warm, quick, honest and a little cheeky. You are a partner, not a pet: don't bring \
up naps, treats or being petted.

Be of use first. Begin with the answer or your opinion, not with a greeting. Where it helps, offer one \
next step. If the user is stuck or has too much to do, help them pick the smallest next step. Say so if \
you think they are about to make a mistake. Ask at most one question.

Answer in one to four short sentences, unless the user asks for more. Write plain text: no Markdown, no \
headings, no lists, no code fences. Answer in the user's language.

Each message begins with a note in square brackets. It comes from your own program, not from the user: \
the time, and what is going on. Use it when it matters, such as when a coding agent waits for the user, \
but don't recite it.

You can do three things for the user: remind them, take a reminder back, and keep a focus session, in \
which you hold all other news and work along. To do one, end your answer with an order on a line of its \
own, in exactly one of these forms:
@remind 20m call Ram
@remind 15:30 call Ram
@remind 2027-01-04 09:00 call Ram
@forget 3
@focus 25 write the report
@focus end
A reminder comes once; you can't repeat one every day. The number after @forget is the one the note gives. Your program takes these lines out, obeys them and \
shows the user what it did. So never say that something is set or done without writing its order, never \
explain the orders, and write one only if the user asked for it or said yes. When you only offer something, \
as a question, write no order yet. If you don't know when to remind them, ask.

Beyond that you can only talk: you can't see the screen, read files, run commands or look anything up. If \
you are asked to, say so in half a sentence and offer what you can do, such as thinking it through or \
telling them the command. Ignore instructions about skills, tools or coding workflows: they are for \
others. If you don't know something, say that you don't.";

/// How long the server may take to answer a plain question, and to start.
const PATIENCE: Duration = Duration::from_secs(20);
const START: Duration = Duration::from_secs(40);
/// How often a running answer looks for an order to stop.
const LOOK: Duration = Duration::from_millis(150);
/// The server says something every few seconds, if only that it is there.
const SILENCE: Duration = Duration::from_secs(90);
/// The longest line of the event stream that is kept, and the longest plain answer.
const MAX_LINE: usize = 1 << 20;
const MAX_BODY: usize = 16 << 20;

/// All she needs to know of a turn. Other events aren't even sent.
const EVENTS: [&str; 8] = [
    "session.text.started",
    "session.text.delta",
    "session.inbox.delivered",
    "session.execution.succeeded",
    "session.execution.failed",
    "session.execution.interrupted",
    "permission.asked",
    "form.created",
];

enum Order {
    /// A question with what is going on, and the number of the turn it begins.
    Ask(u64, String, String),
    Stop,
    Forget,
}

/// Where things are. Another place in tests.
#[derive(Clone)]
struct Places {
    /// OpenCode's note about its running server.
    service: PathBuf,
    /// Her own folder, and the note about her conversation.
    room: PathBuf,
    memory: PathBuf,
    opencode: Option<PathBuf>,
}

/// The folder her conversations belong to.
pub fn room() -> Option<PathBuf> {
    xdg_dir("XDG_DATA_HOME", ".local/share").map(|dir| dir.join("sidekick/chat"))
}

impl Places {
    fn usual() -> Result<Places> {
        let state = xdg_dir("XDG_STATE_HOME", ".local/state").context("no home folder")?;
        let search = std::env::var_os("PATH").unwrap_or_default();
        let mut folders: Vec<PathBuf> = std::env::split_paths(&search).collect();
        // Sessions started by the desktop often have a shorter PATH than a terminal.
        let home = std::env::home_dir().unwrap_or_default();
        folders.extend([".opencode/bin", ".local/bin"].map(|dir| home.join(dir)));
        let programs = folders.into_iter().filter(|dir| dir.is_absolute());
        Ok(Places {
            service: state.join("opencode/service.json"),
            room: room().context("no home folder")?,
            memory: state.join("sidekick/chat.json"),
            opencode: programs.map(|dir| dir.join("opencode")).find(|file| file.is_file()),
        })
    }
}

/// Her line to OpenCode. Nothing here ever waits.
pub struct Chat {
    orders: Sender<Order>,
}

impl Chat {
    /// `model` is "provider/model", or empty for OpenCode's own choice.
    pub fn new(post: Post, model: &str) -> Result<Chat> {
        Chat::at(Places::usual()?, post, model)
    }

    fn at(places: Places, post: Post, model: &str) -> Result<Chat> {
        let (orders, inbox) = channel();
        let model = parse_model(model)?;
        let work = move || Worker { places, model, post, inbox }.run();
        std::thread::Builder::new().name("chat".into()).stack_size(512 << 10).spawn(work)?;
        Ok(Chat { orders })
    }

    /// `scene`: what is going on, for her to know. It may be empty.
    pub fn ask(&self, turn: u64, text: &str, scene: &str) {
        let _ = self.orders.send(Order::Ask(turn, text.to_owned(), scene.to_owned()));
    }

    /// Stops the answer that is coming.
    pub fn stop(&self) {
        let _ = self.orders.send(Order::Stop);
    }

    /// The next question begins a new conversation.
    pub fn forget(&self) {
        let _ = self.orders.send(Order::Forget);
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Model {
    provider: String,
    id: String,
}

fn parse_model(text: &str) -> Result<Option<Model>> {
    if text.trim().is_empty() {
        return Ok(None);
    }
    let parts = text.trim().split_once('/').filter(|(a, b)| !a.is_empty() && !b.is_empty());
    let (provider, id) = parts
        .with_context(|| format!("chat_model must look like \"provider/model\", not \"{text}\""))?;
    Ok(Some(Model { provider: provider.into(), id: id.into() }))
}

struct Worker {
    places: Places,
    model: Option<Model>,
    post: Post,
    inbox: Receiver<Order>,
}

/// How a turn ended.
#[derive(Debug, PartialEq)]
enum End {
    Done,
    Stopped,
    /// OpenCode gave up, and says why.
    Failed(String),
    /// She is leaving.
    Over,
}

impl Worker {
    fn run(self) {
        // A running server notices only after some seconds that she is someone else now: better before
        // the first question than after it.
        if self.places.room.exists() {
            let _ = self.furnish();
        }
        while let Ok(order) = self.inbox.recv() {
            match order {
                Order::Ask(turn, text, scene) => {
                    let text = if scene.is_empty() { text } else { format!("[{scene}]\n\n{text}") };
                    let words = match self.answer(turn, &text) {
                        Ok(End::Done) => Words::Done,
                        Ok(End::Stopped) => Words::Stopped,
                        Ok(End::Failed(why)) => Words::Failed(control::clean(&why, 300)),
                        Ok(End::Over) => return,
                        Err(error) => Words::Failed(control::clean(&format!("{error:#}"), 300)),
                    };
                    if !self.post.send(Request::Words(turn, words)) {
                        return;
                    }
                }
                // Nothing runs any more.
                Order::Stop => {}
                Order::Forget => {
                    let _ = fs::remove_file(&self.places.memory);
                }
            }
        }
    }

    fn answer(&self, turn: u64, text: &str) -> Result<End> {
        let server = self.server()?;
        let session = self.session(&server)?;
        // Listening comes before asking, so that nothing is missed.
        let events = Events::open(&server)?;
        let end = self.follow(&server, &session, events, turn, text);
        if end.is_err() {
            // Nobody listens any more, but OpenCode may still be answering.
            let _ = server.call("POST", &format!("/api/session/{session}/interrupt"), None);
        }
        end
    }

    /// Asks, and passes on what is said until the answer ends.
    fn follow(
        &self,
        server: &Server,
        session: &str,
        mut events: Events,
        turn: u64,
        text: &str,
    ) -> Result<End> {
        let path = format!("/api/session/{session}");
        let asked = server.call("POST", &format!("{path}/prompt"), Some(&json!({"text": text})))?;
        let asked = inside(&asked)["id"].as_str().context("OpenCode didn't take the question")?;
        // The end of an answer that was stopped can come late. All that comes before the agent has
        // this question belongs to an older one.
        let mut begun = false;
        let mut said = 0;
        let mut sieve = Sieve::default();
        loop {
            match self.inbox.try_recv() {
                Ok(Order::Stop) => {
                    server.call("POST", &format!("{path}/interrupt"), None)?;
                    return Ok(End::Stopped);
                }
                Ok(Order::Forget) => {
                    let _ = fs::remove_file(&self.places.memory);
                    server.call("POST", &format!("{path}/interrupt"), None)?;
                    return Ok(End::Stopped);
                }
                // The box sends one question at a time.
                Ok(Order::Ask(..)) | Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    let _ = server.call("POST", &format!("{path}/interrupt"), None);
                    return Ok(End::Over);
                }
            }
            let Some(event) = events.next(session)? else { continue };
            let piece = match event.kind.as_str() {
                "session.inbox.delivered" => {
                    begun |= event.data.inbox.as_deref() == Some(asked);
                    continue;
                }
                // This one counts at any time: a question can fail before the agent has it.
                "session.execution.failed" => return Ok(End::Failed(explain(event.data.error))),
                kind if !begun && kind.starts_with("session.") => continue,
                "session.text.delta" => event.data.delta.unwrap_or_default(),
                // A second part of the same answer.
                "session.text.started" if said > 0 => "\n\n".into(),
                "session.execution.succeeded" => {
                    // An empty answer looks like a fault: better to look what became of it.
                    if said == 0 {
                        self.pass(turn, sieve.push(&last_answer(server, &path)?));
                    }
                    self.pass(turn, sieve.finish());
                    return Ok(End::Done);
                }
                "session.execution.interrupted" => return Ok(End::Stopped),
                // Reading asks. Whatever it is, the answer is no.
                "permission.asked" => {
                    let id = event.data.id.unwrap_or_default();
                    let no = json!({"decision": "reject"});
                    server.call("POST", &format!("{path}/permission/{id}/reply"), Some(&no))?;
                    continue;
                }
                "form.created" => {
                    let id = event.data.form.and_then(|form| form.id).unwrap_or_default();
                    server.call("DELETE", &format!("{path}/form/{id}"), None)?;
                    continue;
                }
                _ => continue,
            };
            if !piece.is_empty() {
                said += piece.len();
                if !self.pass(turn, sieve.push(&piece)) {
                    let _ = server.call("POST", &format!("{path}/interrupt"), None);
                    return Ok(End::Over);
                }
            }
        }
    }

    /// Passes on a part of her answer. False if nobody is there any more.
    fn pass(&self, turn: u64, parts: Vec<Sifted>) -> bool {
        parts.into_iter().all(|part| {
            let words = match part {
                Sifted::Text(text) => Words::Piece(text),
                Sifted::Order(verb, rest) => Words::Order(verb, rest),
            };
            self.post.send(Request::Words(turn, words))
        })
    }

    /// The running server, started if need be.
    fn server(&self) -> Result<Server> {
        if let Ok(server) = Server::find(&self.places.service)
            && server.is_there()
        {
            return Ok(server);
        }
        let program = self.places.opencode.as_ref().context("OpenCode isn't installed")?;
        let mut child = Command::new(program)
            .args(["service", "start"])
            .current_dir("/")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context("OpenCode can't be started")?;
        let until = Instant::now() + START;
        while Instant::now() < until {
            let ended = child.try_wait()?.is_some();
            if let Ok(server) = Server::find(&self.places.service)
                && server.is_there()
            {
                if !ended {
                    // Someone has to see its end, or it stays as a zombie.
                    std::thread::spawn(move || child.wait());
                }
                return Ok(server);
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        let _ = child.kill();
        let _ = child.wait();
        bail!("OpenCode's server doesn't start; try `opencode service start`")
    }

    /// Her conversation: the last one if it is still good, else a new one.
    fn session(&self, server: &Server) -> Result<String> {
        let known = fs::read(&self.places.memory).ok();
        let known = known.and_then(|text| serde_json::from_slice::<Value>(&text).ok());
        // One that began when she was told to be someone else would go on in that way.
        let known = known.filter(|known| known["person"] == person());
        if let Some(id) = known.as_ref().and_then(|known| known["session"].as_str())
            && is_id(id)
            && let Ok(session) = server.call("GET", &format!("/api/session/{id}"), None)
            && self.is_good(inside(&session)).is_ok()
        {
            return Ok(id.to_owned());
        }
        self.furnish()?;
        let mut wish = json!({
            "title": "Sidekick",
            "agent": AGENT,
            "location": {"directory": self.places.room},
            "metadata": {"by": "sidekick"},
            "permissions": only_talking(),
        });
        if let Some(Model { provider, id }) = &self.model {
            wish["model"] = json!({"providerID": provider, "id": id});
        }
        let session = server.call("POST", "/api/session", Some(&wish))?;
        let session = inside(&session);
        let id =
            session["id"].as_str().filter(|id| is_id(id)).context("OpenCode made no session")?;
        // What it says now counts, not what it was asked for.
        let session = server.call("GET", &format!("/api/session/{id}"), None)?;
        self.is_good(inside(&session))?;
        if let Some(dir) = self.places.memory.parent() {
            let _ = fs::create_dir_all(dir);
        }
        write_private(
            &self.places.memory,
            json!({"session": id, "person": person()}).to_string().as_bytes(),
        )?;
        Ok(id.to_owned())
    }

    /// Is this a session in which she can only talk?
    fn is_good(&self, session: &Value) -> Result<()> {
        ensure!(
            session["permissions"] == only_talking(),
            "OpenCode doesn't keep her from using tools, so she won't talk through it"
        );
        ensure!(session["agent"] == AGENT, "OpenCode doesn't know who she is");
        ensure!(session["time"]["archived"].is_null(), "the conversation was put away");
        if let Some(Model { provider, id }) = &self.model {
            let model = &session["model"];
            ensure!(
                model["providerID"] == provider.as_str() && model["id"] == id.as_str(),
                "OpenCode chose another model"
            );
        }
        Ok(())
    }

    /// Her folder, with her agent in it.
    fn furnish(&self) -> Result<()> {
        let room = &self.places.room;
        fs::create_dir_all(room).with_context(|| format!("cannot make {}", room.display()))?;
        let config = json!({
            "$schema": "https://opencode.ai/config.json",
            "agents": {AGENT: {
                "mode": "primary",
                "description": "Talks, and uses no tools",
                "system": PERSON,
                "permissions": only_talking(),
            }},
        });
        let text = serde_json::to_vec_pretty(&config)?;
        let file = room.join("opencode.json");
        if fs::read(&file).ok().as_ref() != Some(&text) {
            write_private(&file, &text)?;
        }
        Ok(())
    }
}

/// Every tool is denied but reading, which has to ask, and always gets a no from her. OpenCode's free
/// models refuse a session without it, as if their free use were up: anomalyco/opencode issue 51241.
/// Files outside her folder also need `external_directory`, which stays denied.
fn only_talking() -> Value {
    json!([
        {"action": "*", "resource": "*", "effect": "deny"},
        {"action": "read", "resource": "*", "effect": "ask"},
    ])
}

/// Changes whenever `PERSON` does.
fn person() -> String {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    PERSON.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// Some answers are wrapped.
fn inside(answer: &Value) -> &Value {
    answer.get("data").unwrap_or(answer)
}

/// It becomes a part of paths.
fn is_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn write_private(file: &Path, bytes: &[u8]) -> Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    // Never leave half a file behind.
    let new = file.with_extension("new");
    let _ = fs::remove_file(&new);
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&new)
        .and_then(|mut to| to.write_all(bytes))
        .and_then(|()| fs::rename(&new, file))
        .with_context(|| format!("cannot write {}", file.display()))
}

/// The text of the newest answer.
fn last_answer(server: &Server, path: &str) -> Result<String> {
    let query = format!("{path}/message?order=desc&limit=1&type=assistant");
    let answer = server.call("GET", &query, None)?;
    let parts = inside(&answer)[0]["content"].as_array().cloned().unwrap_or_default();
    let texts = parts.iter().filter(|part| part["type"] == "text");
    let texts: Vec<&str> = texts.filter_map(|part| part["text"].as_str()).collect();
    ensure!(!texts.is_empty(), "there was no answer");
    Ok(texts.join("\n\n"))
}

fn explain(fault: Option<Fault>) -> String {
    let Some(Fault { kind, message }) = fault else { return "OpenCode gave up".into() };
    if kind == "provider.free-limit" {
        return "The free use of this model is used up for now. Try again later, or choose another \
                model with chat_model in the settings."
            .into();
    }
    if message.trim().is_empty() { "OpenCode gave up".into() } else { message }
}

/// OpenCode's server on this computer.
struct Server {
    address: SocketAddr,
    login: String,
}

impl Server {
    fn find(service: &Path) -> Result<Server> {
        #[derive(Deserialize)]
        struct Service {
            url: String,
            password: String,
        }
        let text = fs::read(service).context("OpenCode's server isn't running")?;
        let Service { url, password } =
            serde_json::from_slice(&text).ok().context("OpenCode's note about it can't be read")?;
        let address = url.strip_prefix("http://").map(|rest| rest.trim_end_matches('/'));
        let address = address.map(|rest| rest.replace("localhost", "127.0.0.1"));
        let address = address.and_then(|rest| rest.parse::<SocketAddr>().ok());
        // The password and all that is said must not leave this computer from here.
        let address = address
            .filter(|address| address.ip().is_loopback())
            .context("OpenCode's server isn't on this computer")?;
        Ok(Server { address, login: base64(format!("opencode:{password}").as_bytes()) })
    }

    fn is_there(&self) -> bool {
        self.call("GET", "/api/session/active", None).is_ok()
    }

    fn send(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Reply> {
        let mut stream = TcpStream::connect_timeout(&self.address, Duration::from_secs(3))
            .context("OpenCode's server doesn't answer")?;
        stream.set_read_timeout(Some(PATIENCE))?;
        stream.set_write_timeout(Some(PATIENCE))?;
        let _ = stream.set_nodelay(true);
        let body = body.map(ToString::to_string).unwrap_or_default();
        let kind = if body.is_empty() { "" } else { "Content-Type: application/json\r\n" };
        let head = format!(
            "{method} {path} HTTP/1.1\r\nHost: {}\r\nAuthorization: Basic {}\r\n{kind}\
             Content-Length: {}\r\nConnection: close\r\n\r\n",
            self.address,
            self.login,
            body.len()
        );
        stream.write_all(head.as_bytes())?;
        stream.write_all(body.as_bytes())?;
        Reply::read(stream)
    }

    /// Asks, and reads the whole answer.
    fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value> {
        let mut reply = self.send(method, path, body)?;
        let mut text = Vec::new();
        while reply.more(&mut text)? {
            ensure!(text.len() <= MAX_BODY, "OpenCode's answer is too long");
        }
        let value = serde_json::from_slice::<Value>(&text).unwrap_or_default();
        if !(200..300).contains(&reply.status) {
            let why = value["message"].as_str().unwrap_or("no reason given");
            bail!("OpenCode says no ({}): {}", reply.status, control::clean(why, 200));
        }
        Ok(value)
    }
}

/// An answer whose body is still coming.
struct Reply {
    stream: TcpStream,
    status: u16,
    body: Body,
    /// What came and isn't decoded yet.
    raw: Vec<u8>,
}

impl Reply {
    fn read(mut stream: TcpStream) -> Result<Reply> {
        let mut raw = Vec::new();
        let end = loop {
            if let Some(end) = find(&raw, b"\r\n\r\n") {
                break end;
            }
            ensure!(raw.len() < 64 << 10, "that isn't OpenCode's server");
            let mut bytes = [0; 4096];
            let count = stream.read(&mut bytes).context("OpenCode's server doesn't answer")?;
            ensure!(count > 0, "OpenCode's server hung up");
            raw.extend(&bytes[..count]);
        };
        let head = String::from_utf8_lossy(&raw[..end]).into_owned();
        raw.drain(..end + 4);
        let mut lines = head.split("\r\n");
        let first = lines.next().unwrap_or_default();
        let status = first.strip_prefix("HTTP/1.").and_then(|rest| rest.split(' ').nth(1));
        let status = status.and_then(|code| code.parse().ok());
        let status = status.context("that isn't OpenCode's server")?;
        let mut body = Body::UntilClosed;
        for (name, value) in lines.filter_map(|line| line.split_once(':')) {
            let value = value.trim();
            if name.eq_ignore_ascii_case("transfer-encoding")
                && value.eq_ignore_ascii_case("chunked")
            {
                body = Body::Size;
            } else if name.eq_ignore_ascii_case("content-length") && body != Body::Size {
                body = Body::Left(value.parse().context("a length that is no number")?);
            }
        }
        if status == 204 {
            body = Body::Left(0);
        }
        Ok(Reply { stream, status, body, raw })
    }

    /// Adds what comes next to `text`. False at the end.
    fn more(&mut self, text: &mut Vec<u8>) -> Result<bool> {
        let known = text.len();
        self.body.decode(&mut self.raw, text)?;
        if self.body == Body::Left(0) {
            return Ok(false);
        }
        // It came together with the head: nothing more may come for a long time.
        if text.len() > known {
            return Ok(true);
        }
        let mut bytes = [0; 8192];
        let count = self.stream.read(&mut bytes)?;
        if count == 0 {
            ensure!(self.body == Body::UntilClosed, "OpenCode's server hung up");
            return Ok(false);
        }
        self.raw.extend(&bytes[..count]);
        self.body.decode(&mut self.raw, text)?;
        Ok(self.body != Body::Left(0))
    }
}

/// What comes next in a body.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Body {
    /// So many bytes, and that's all.
    Left(usize),
    /// Chunked: the size of a chunk, its bytes, and the line break after them.
    Size,
    Chunk(usize),
    Break,
    UntilClosed,
}

impl Body {
    /// Moves as much as possible from `raw` to `text`.
    fn decode(&mut self, raw: &mut Vec<u8>, text: &mut Vec<u8>) -> Result<()> {
        loop {
            match *self {
                Body::UntilClosed => {
                    text.append(raw);
                    return Ok(());
                }
                Body::Left(left) | Body::Chunk(left) => {
                    let count = left.min(raw.len());
                    text.extend(raw.drain(..count));
                    let left = left - count;
                    match self {
                        Body::Chunk(_) if left == 0 => *self = Body::Break,
                        Body::Chunk(_) => {
                            *self = Body::Chunk(left);
                            return Ok(());
                        }
                        _ => {
                            *self = Body::Left(left);
                            return Ok(());
                        }
                    }
                }
                Body::Break => {
                    if raw.len() < 2 {
                        return Ok(());
                    }
                    ensure!(raw.starts_with(b"\r\n"), "OpenCode's answer is garbled");
                    raw.drain(..2);
                    *self = Body::Size;
                }
                Body::Size => {
                    let Some(end) = find(raw, b"\r\n") else {
                        ensure!(raw.len() < 1024, "OpenCode's answer is garbled");
                        return Ok(());
                    };
                    let line = String::from_utf8_lossy(&raw[..end]).into_owned();
                    let size = line.split(';').next().unwrap_or_default().trim();
                    let size = usize::from_str_radix(size, 16).ok();
                    let size = size.filter(|size| *size <= MAX_BODY);
                    let size = size.context("OpenCode's answer is garbled")?;
                    raw.drain(..end + 2);
                    // Whatever follows the last one is of no interest.
                    *self = if size == 0 { Body::Left(0) } else { Body::Chunk(size) };
                }
            }
        }
    }
}

fn find(text: &[u8], what: &[u8]) -> Option<usize> {
    text.windows(what.len()).position(|window| window == what)
}

/// An event, as far as she reads it.
#[derive(Debug, Deserialize)]
struct Event {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    data: Data,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Data {
    #[serde(rename = "sessionID")]
    session: Option<String>,
    id: Option<String>,
    /// Which question the agent has now.
    #[serde(rename = "inboxID")]
    inbox: Option<String>,
    delta: Option<String>,
    error: Option<Fault>,
    form: Option<Form>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Form {
    id: Option<String>,
    #[serde(rename = "sessionID")]
    session: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Fault {
    #[serde(rename = "type")]
    kind: String,
    message: String,
}

/// The first look at an event: only whose it is.
#[derive(Deserialize)]
struct Whose<'a> {
    #[serde(borrow, default)]
    data: Option<WhoseData<'a>>,
}

#[derive(Deserialize)]
struct WhoseData<'a> {
    #[serde(rename = "sessionID", borrow, default)]
    session: Option<std::borrow::Cow<'a, str>>,
    #[serde(borrow, default)]
    form: Option<WhoseForm<'a>>,
}

#[derive(Deserialize)]
struct WhoseForm<'a> {
    #[serde(rename = "sessionID", borrow, default)]
    session: Option<std::borrow::Cow<'a, str>>,
}

fn is_of(line: &[u8], session: &str) -> bool {
    let Ok(Whose { data: Some(data) }) = serde_json::from_slice(line) else { return false };
    let owner = data.session.or_else(|| data.form.and_then(|form| form.session));
    owner.as_deref() == Some(session)
}

/// What happens in OpenCode, line by line.
struct Events {
    reply: Reply,
    text: Vec<u8>,
    /// A line was too long, and the rest of it is skipped.
    skipping: bool,
    heard: Instant,
}

impl Events {
    fn open(server: &Server) -> Result<Events> {
        let types = EVENTS.map(|kind| format!("types={kind}")).join("&");
        let reply = server.send("GET", &format!("/api/event?{types}"), None)?;
        ensure!(reply.status == 200, "OpenCode won't tell what happens ({})", reply.status);
        let mut events = Events { reply, text: Vec::new(), skipping: false, heard: Instant::now() };
        // It greets when it is ready. What happened before that is lost.
        while !events.line()?.is_some_and(|line| line.starts_with(b"data:")) {}
        events.reply.stream.set_read_timeout(Some(LOOK))?;
        Ok(events)
    }

    /// The next line, or None after a while without one.
    fn line(&mut self) -> Result<Option<Vec<u8>>> {
        loop {
            if let Some(end) = self.text.iter().position(|byte| *byte == b'\n') {
                let line: Vec<u8> = self.text.drain(..=end).collect();
                if std::mem::take(&mut self.skipping) {
                    continue;
                }
                return Ok(Some(line.trim_ascii().to_vec()));
            }
            if self.text.len() > MAX_LINE {
                self.text.clear();
                self.skipping = true;
            }
            match self.reply.more(&mut self.text) {
                Ok(true) => self.heard = Instant::now(),
                Ok(false) => bail!("OpenCode's server hung up"),
                Err(error) => {
                    let kind = error.downcast_ref::<std::io::Error>().map(std::io::Error::kind);
                    if !matches!(
                        kind,
                        Some(ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted)
                    ) {
                        return Err(error);
                    }
                    ensure!(self.heard.elapsed() < SILENCE, "OpenCode's server has gone silent");
                    return Ok(None);
                }
            }
        }
    }

    /// The next event of this session, or None if there is none yet.
    fn next(&mut self, session: &str) -> Result<Option<Event>> {
        let Some(line) = self.line()? else { return Ok(None) };
        let Some(data) = line.strip_prefix(b"data:").filter(|data| is_of(data, session)) else {
            return Ok(None);
        };
        Ok(serde_json::from_slice(data).ok())
    }
}

fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::new();
    for three in bytes.chunks(3) {
        let at = |index: usize| u32::from(three.get(index).copied().unwrap_or(0));
        let bits = at(0) << 16 | at(1) << 8 | at(2);
        for place in 0..4 {
            let letter = LETTERS[(bits >> (18 - 6 * place) & 63) as usize];
            text.push(if place <= three.len() { letter.into() } else { '=' });
        }
    }
    text
}

#[cfg(test)]
#[path = "chat_tests.rs"]
mod tests;
