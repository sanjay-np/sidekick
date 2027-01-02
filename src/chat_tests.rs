//! A pretended OpenCode server, so that no test reaches the user's own.

use std::net::TcpListener;
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex};

use super::*;

/// How the pretended server behaves.
#[derive(Clone, Copy, Default)]
struct Manner {
    /// It forgets the rules it was given.
    careless: bool,
    fail: bool,
    /// The answer never ends.
    endless: bool,
    /// All that belongs to the answer gets lost, but its end.
    mute: bool,
    /// Something asks for a permission and fills in a form.
    nosy: bool,
    /// The end of an older answer comes only now.
    late: bool,
    /// It fails before the agent has the question.
    lost: bool,
    /// The line breaks in the middle of the answer.
    cut: bool,
    /// It answers with an order.
    helpful: bool,
}

#[derive(Default)]
struct Seen {
    requests: Vec<(String, String)>,
    session: Value,
    created: usize,
    interrupted: bool,
}

struct Fake {
    places: Places,
    dir: PathBuf,
    seen: Arc<Mutex<Seen>>,
}

impl Drop for Fake {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn piece(stream: &mut TcpStream, text: &str) -> std::io::Result<()> {
    // In two parts, to see that chunks may break anywhere.
    write!(stream, "{:x}\r\n", text.len())?;
    let (a, b) = text.as_bytes().split_at(text.len() / 2);
    stream.write_all(a)?;
    stream.flush()?;
    std::thread::sleep(Duration::from_millis(2));
    stream.write_all(b)?;
    stream.write_all(b"\r\n")
}

fn event(stream: &mut TcpStream, kind: &str, data: Value) -> std::io::Result<()> {
    piece(stream, &format!("data: {}\n\n", json!({"id": "evt", "type": kind, "data": data})))
}

fn serve(mut stream: TcpStream, seen: &Mutex<Seen>, manner: Manner) -> std::io::Result<()> {
    let mut text = Vec::new();
    let (head, length) = loop {
        let mut bytes = [0; 1000];
        let count = stream.read(&mut bytes)?;
        text.extend(&bytes[..count]);
        if let Some(end) = find(&text, b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&text[..end]).into_owned();
            let length = head.lines().find_map(|line| line.strip_prefix("Content-Length: "));
            let length: usize = length.unwrap().parse().unwrap();
            text.drain(..end + 4);
            break (head, length);
        }
    };
    while text.len() < length {
        let mut bytes = [0; 1000];
        let count = stream.read(&mut bytes)?;
        text.extend(&bytes[..count]);
    }
    let body = String::from_utf8(text).unwrap();
    assert!(head.contains("Authorization: Basic b3BlbmNvZGU6c2VjcmV0"), "{head}");
    let first = head.lines().next().unwrap().trim_end_matches(" HTTP/1.1").to_owned();
    seen.lock().unwrap().requests.push((first.clone(), body.clone()));
    let mut reply = |status: &str, body: &Value| {
        let body = body.to_string();
        write!(stream, "HTTP/1.1 {status}\r\nContent-Length: {}\r\n\r\n{body}", body.len())
    };
    match first.as_str() {
        "GET /api/session/active" => reply("200 OK", &json!({"data": {}})),
        "POST /api/session" => {
            let mut session: Value = serde_json::from_str(&body).unwrap();
            let mut seen = seen.lock().unwrap();
            seen.created += 1;
            session["id"] = json!(format!("ses_{}", seen.created));
            session["time"] = json!({"created": 1, "updated": 1});
            if manner.careless {
                session["permissions"] = json!([]);
            }
            seen.session = session.clone();
            reply("200 OK", &json!({"data": session}))
        }
        _ if first.starts_with("GET /api/session/") && first.contains("/message?") => {
            let content =
                json!([{"type": "reasoning", "text": "hm"}, {"type": "text", "text": "Found it."}]);
            reply("200 OK", &json!({"data": [{"type": "assistant", "content": content}]}))
        }
        _ if first.starts_with("GET /api/session/") => {
            let session = seen.lock().unwrap().session.clone();
            if first.ends_with(session["id"].as_str().unwrap_or("-")) {
                reply("200 OK", &json!({"data": session}))
            } else {
                reply("404 Not Found", &json!({"message": "no such session"}))
            }
        }
        _ if first.starts_with("POST") && first.ends_with("/interrupt") => {
            seen.lock().unwrap().interrupted = true;
            reply("200 OK", &json!({"data": {"interrupted": true}}))
        }
        _ if first.starts_with("POST") && first.ends_with("/prompt") => {
            let seen = seen.lock().unwrap();
            let count = seen.requests.iter().filter(|(line, _)| line.ends_with("/prompt")).count();
            reply("200 OK", &json!({"data": {"id": format!("msg_{count}")}}))
        }
        _ if first.starts_with("GET /api/event?") => {
            assert!(!first.contains("reasoning") && first.contains("types=session.text.delta&"));
            write!(stream, "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n")?;
            let asked = || {
                let seen = seen.lock().unwrap();
                seen.requests.iter().filter(|(line, _)| line.ends_with("/prompt")).count()
            };
            // Whoever is greeted may ask at once.
            let before = asked();
            event(&mut stream, "server.connected", json!({}))?;
            while asked() == before {
                std::thread::sleep(Duration::from_millis(2));
            }
            let id = seen.lock().unwrap().session["id"].clone();
            let delta = |text: &str| json!({"sessionID": id, "delta": text});
            let delivered =
                |count: usize| json!({"sessionID": id, "inboxID": format!("msg_{count}")});
            // Someone else's secrets, before, between and after.
            event(
                &mut stream,
                "session.text.delta",
                json!({"sessionID": "ses_x", "delta": "SECRET"}),
            )?;
            piece(&mut stream, ": heartbeat\n\n")?;
            if manner.late {
                event(&mut stream, "session.inbox.delivered", delivered(before))?;
                event(&mut stream, "session.text.started", json!({"sessionID": id}))?;
                event(&mut stream, "session.text.delta", delta("OLD"))?;
                event(&mut stream, "session.execution.interrupted", json!({"sessionID": id}))?;
            }
            if manner.lost {
                let error = json!({"type": "unknown", "message": "Agent not found"});
                let data = json!({"sessionID": id, "error": error});
                event(&mut stream, "session.execution.failed", data)?;
                // The line stays open: only what was said can end the turn.
                std::thread::sleep(Duration::from_secs(30));
            }
            event(&mut stream, "session.inbox.delivered", delivered(before + 1))?;
            if manner.nosy {
                event(&mut stream, "permission.asked", json!({"sessionID": id, "id": "per_1"}))?;
                event(
                    &mut stream,
                    "form.created",
                    json!({"form": {"sessionID": id, "id": "frm_1"}}),
                )?;
            }
            if manner.fail {
                let error =
                    json!({"type": "provider.free-limit", "message": "Free usage limit reached."});
                return event(
                    &mut stream,
                    "session.execution.failed",
                    json!({"sessionID": id, "error": error}),
                );
            }
            if manner.helpful {
                event(&mut stream, "session.text.started", json!({"sessionID": id}))?;
                for part in ["Sure!\n@rem", "ind 20m call", " Ram\n\nAnything", " else?\n@focus"] {
                    event(&mut stream, "session.text.delta", delta(part))?;
                }
            } else if !manner.mute {
                event(&mut stream, "session.text.started", json!({"sessionID": id}))?;
                event(&mut stream, "session.text.delta", delta("Hi, "))?;
                event(&mut stream, "session.text.delta", delta("नमस्ते \"you\"\n"))?;
                let long = json!({"sessionID": "ses_x", "delta": "S".repeat(MAX_LINE * 2)});
                event(&mut stream, "session.text.delta", long)?;
                event(&mut stream, "session.text.started", json!({"sessionID": id}))?;
                event(&mut stream, "session.text.delta", delta("👋"))?;
            }
            if manner.cut {
                return Ok(());
            }
            if manner.endless {
                loop {
                    event(&mut stream, "session.text.delta", delta("."))?;
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
            event(&mut stream, "session.execution.succeeded", json!({"sessionID": id}))
        }
        _ => reply("200 OK", &json!({"data": {}})),
    }
}

impl Fake {
    fn new(name: &str, manner: Manner) -> Fake {
        let dir = std::env::temp_dir().join(format!("sidekick-chat-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let service = dir.join("service.json");
        let note = json!({"url": format!("http://{}", listener.local_addr().unwrap()), "password": "secret"});
        fs::write(&service, note.to_string()).unwrap();
        let seen: Arc<Mutex<Seen>> = Arc::default();
        let shared = seen.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let seen = shared.clone();
                std::thread::spawn(move || {
                    let _ = serve(stream, &seen, manner);
                });
            }
        });
        let places = Places {
            service,
            room: dir.join("room"),
            memory: dir.join("state/chat.json"),
            opencode: None,
        };
        Fake { places, dir, seen }
    }

    fn chat(&self, model: &str) -> (Chat, Receiver<Request>) {
        let (sender, requests) = channel();
        let post = Post::new(sender, UnixStream::pair().unwrap().0);
        (Chat::at(self.places.clone(), post, model).unwrap(), requests)
    }

    fn count(&self, what: &str) -> usize {
        self.seen.lock().unwrap().requests.iter().filter(|(line, _)| line.contains(what)).count()
    }
}

/// The whole answer to a turn, and how it ended.
fn answer(requests: &Receiver<Request>, number: u64) -> (String, Words) {
    let mut text = String::new();
    loop {
        match requests.recv_timeout(Duration::from_secs(20)).unwrap() {
            Request::Words(turn, words) => {
                assert_eq!(turn, number);
                match words {
                    Words::Piece(piece) => text += &piece,
                    end => return (text, end),
                }
            }
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn asks_and_hears_the_answer() {
    let fake = Fake::new("asks", Manner::default());
    let (chat, requests) = fake.chat("");
    chat.ask(1, "hello \"you\"", "");
    assert_eq!(answer(&requests, 1), ("Hi, नमस्ते \"you\"\n\n\n👋".into(), Words::Done));
    chat.ask(2, "again", "");
    assert_eq!(answer(&requests, 2).1, Words::Done);
    // The conversation goes on after a restart.
    drop(chat);
    let (chat, requests) = fake.chat("");
    chat.ask(1, "still there?", "");
    assert_eq!(answer(&requests, 1).1, Words::Done);
    assert_eq!(fake.seen.lock().unwrap().created, 1);
    // Until it is to be forgotten.
    chat.forget();
    chat.ask(2, "who are you?", "");
    assert_eq!(answer(&requests, 2).1, Words::Done);
    let seen = fake.seen.lock().unwrap();
    assert_eq!(seen.created, 2);
    let (_, prompt) = seen.requests.iter().find(|(line, _)| line.ends_with("/prompt")).unwrap();
    assert_eq!(serde_json::from_str::<Value>(prompt).unwrap(), json!({"text": "hello \"you\""}));
}

#[test]
fn orders_are_taken_out_of_the_answer() {
    let fake = Fake::new("orders", Manner { helpful: true, ..Manner::default() });
    let (chat, requests) = fake.chat("");
    chat.ask(1, "remind me of Ram", "Now: noon");
    let order = |verb: &str, rest: &str| Words::Order(verb.into(), rest.into());
    let mut got = Vec::new();
    while got.last() != Some(&Words::Done) {
        match requests.recv_timeout(Duration::from_secs(20)).unwrap() {
            Request::Words(1, words) => got.push(words),
            other => panic!("{other:?}"),
        }
    }
    let text: String = got
        .iter()
        .filter_map(|words| if let Words::Piece(text) = words { Some(text.as_str()) } else { None })
        .collect();
    assert_eq!(text, "Sure!\n\nAnything else?\n");
    got.retain(|words| matches!(words, Words::Order(..)));
    assert_eq!(got, [order("remind", "20m call Ram"), order("focus", "")]);
    let seen = fake.seen.lock().unwrap();
    let (_, prompt) = seen.requests.iter().find(|(line, _)| line.ends_with("/prompt")).unwrap();
    let prompt: Value = serde_json::from_str(prompt).unwrap();
    assert_eq!(prompt, json!({"text": "[Now: noon]\n\nremind me of Ram"}));
}

#[test]
fn a_new_person_begins_a_new_conversation() {
    let fake = Fake::new("person", Manner::default());
    let (chat, requests) = fake.chat("");
    chat.ask(1, "hello", "");
    assert_eq!(answer(&requests, 1).1, Words::Done);
    // As the version before kept it.
    fs::write(&fake.places.memory, json!({"session": "ses_1"}).to_string()).unwrap();
    chat.ask(2, "hello", "");
    assert_eq!(answer(&requests, 2).1, Words::Done);
    chat.ask(3, "hello", "");
    assert_eq!(answer(&requests, 3).1, Words::Done);
    assert_eq!(fake.seen.lock().unwrap().created, 2);
    // The server needs a while to notice: so it is told when she starts, not at the first question.
    drop(chat);
    let file = fake.places.room.join("opencode.json");
    fs::write(&file, "{}").unwrap();
    let _chat = fake.chat("");
    let until = Instant::now() + Duration::from_secs(10);
    while !fs::read_to_string(&file).unwrap_or_default().contains("right hand") {
        assert!(Instant::now() < until, "her role wasn't written");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn her_session_can_do_nothing_but_talk() {
    let fake = Fake::new("rules", Manner { nosy: true, ..Manner::default() });
    let (chat, requests) = fake.chat("some/model/name");
    chat.ask(1, "hello", "");
    assert_eq!(answer(&requests, 1).1, Words::Done);
    let seen = fake.seen.lock().unwrap();
    assert_eq!(seen.session["permissions"], only_talking());
    // The last rule that fits counts: nothing is ever allowed, and only reading may ask.
    let rules = only_talking();
    assert_eq!(rules[0], json!({"action": "*", "resource": "*", "effect": "deny"}));
    assert_eq!(rules[1], json!({"action": "read", "resource": "*", "effect": "ask"}));
    assert_eq!(rules.as_array().unwrap().len(), 2);
    assert_eq!(seen.session["agent"], AGENT);
    assert_eq!(seen.session["model"], json!({"providerID": "some", "id": "model/name"}));
    assert_eq!(seen.session["location"]["directory"], json!(fake.places.room));
    let config: Value =
        serde_json::from_slice(&fs::read(fake.places.room.join("opencode.json")).unwrap()).unwrap();
    assert_eq!(config["agents"][AGENT]["permissions"], only_talking());
    // Whatever asked got a no.
    let said_no = |line: &str, body: &str| {
        seen.requests.iter().any(|(l, b)| l.ends_with(line) && b.contains(body))
    };
    assert!(said_no("/permission/per_1/reply", "reject") && said_no("/form/frm_1", ""));
}

#[test]
fn says_nothing_where_the_rules_do_not_hold() {
    let fake = Fake::new("careless", Manner { careless: true, ..Manner::default() });
    let (chat, requests) = fake.chat("");
    chat.ask(1, "hello", "");
    let (text, end) = answer(&requests, 1);
    assert!(
        text.is_empty() && matches!(&end, Words::Failed(why) if why.contains("tools")),
        "{end:?}"
    );
    assert_eq!(fake.count("/prompt"), 0);

    // Someone loosened them later: that conversation is over.
    let fake = Fake::new("loosened", Manner::default());
    let (chat, requests) = fake.chat("");
    chat.ask(1, "hello", "");
    assert_eq!(answer(&requests, 1).1, Words::Done);
    let allowed = json!([{"action": "*", "resource": "*", "effect": "allow"}]);
    fake.seen.lock().unwrap().session["permissions"] = allowed;
    chat.ask(2, "hello", "");
    assert_eq!(answer(&requests, 2).1, Words::Done);
    assert_eq!(fake.seen.lock().unwrap().created, 2);
    // Reading without asking is too much as well.
    fake.seen.lock().unwrap().session["permissions"][1]["effect"] = json!("allow");
    chat.ask(3, "hello", "");
    assert_eq!(answer(&requests, 3).1, Words::Done);
    assert_eq!(fake.seen.lock().unwrap().created, 3);
}

#[test]
fn stops_when_told() {
    let fake = Fake::new("stops", Manner { endless: true, ..Manner::default() });
    let (chat, requests) = fake.chat("");
    chat.stop();
    chat.ask(1, "tell me everything", "");
    std::thread::sleep(Duration::from_millis(400));
    chat.stop();
    assert_eq!(answer(&requests, 1).1, Words::Stopped);
    assert!(std::mem::take(&mut fake.seen.lock().unwrap().interrupted));
    // She is closed in the middle of an answer.
    chat.ask(2, "and more", "");
    std::thread::sleep(Duration::from_millis(300));
    drop((chat, requests));
    std::thread::sleep(Duration::from_millis(500));
    assert!(fake.seen.lock().unwrap().interrupted);
}

#[test]
fn the_late_end_of_an_older_answer_is_not_hers() {
    let fake = Fake::new("late", Manner { late: true, ..Manner::default() });
    let (chat, requests) = fake.chat("");
    for turn in 1..=2 {
        chat.ask(turn, "hello", "");
        let (text, end) = answer(&requests, turn);
        assert_eq!(end, Words::Done);
        assert!(text.starts_with("Hi, ") && !text.contains("OLD"), "{text}");
    }
}

#[test]
fn a_question_can_fail_before_the_agent_has_it() {
    let fake = Fake::new("lost", Manner { lost: true, ..Manner::default() });
    let (chat, requests) = fake.chat("");
    chat.ask(1, "hello", "");
    assert_eq!(answer(&requests, 1).1, Words::Failed("Agent not found".into()));
    // It is over: there is nothing to stop.
    assert!(!fake.seen.lock().unwrap().interrupted);
}

#[test]
fn an_answer_nobody_hears_is_stopped() {
    let fake = Fake::new("cut", Manner { cut: true, ..Manner::default() });
    let (chat, requests) = fake.chat("");
    chat.ask(1, "hello", "");
    let (text, end) = answer(&requests, 1);
    assert!(text.starts_with("Hi, "), "{text}");
    assert_eq!(end, Words::Failed("OpenCode's server hung up".into()));
    assert!(fake.seen.lock().unwrap().interrupted);
}

#[test]
fn faults_are_told_in_words() {
    let fake = Fake::new("fails", Manner { fail: true, ..Manner::default() });
    let (chat, requests) = fake.chat("");
    chat.ask(1, "hello", "");
    assert!(matches!(answer(&requests, 1).1, Words::Failed(why) if why.contains("used up")));

    let fake = Fake::new("mute", Manner { mute: true, ..Manner::default() });
    let (chat, requests) = fake.chat("");
    chat.ask(1, "hello", "");
    assert_eq!(answer(&requests, 1), ("Found it.".into(), Words::Done));

    // No server, and no way to start one.
    fs::remove_file(&fake.places.service).unwrap();
    chat.ask(2, "hello", "");
    assert!(
        matches!(answer(&requests, 2).1, Words::Failed(why) if why.contains("isn't installed"))
    );
}

#[test]
fn starts_the_server_if_there_is_none() {
    let mut fake = Fake::new("starts", Manner::default());
    let (service, hidden) = (fake.places.service.clone(), fake.dir.join("hidden"));
    fs::rename(&service, &hidden).unwrap();
    let program = fake.dir.join("opencode");
    let script = format!(
        "#!/bin/sh\n[ \"$*\" = 'service start' ] && mv {} {}\n",
        hidden.display(),
        service.display()
    );
    fs::write(&program, script).unwrap();
    fs::set_permissions(&program, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    fake.places.opencode = Some(program);
    let (chat, requests) = fake.chat("");
    chat.ask(1, "hello", "");
    assert_eq!(answer(&requests, 1).1, Words::Done);
}

#[test]
fn the_password_stays_on_this_computer() {
    let file = std::env::temp_dir().join(format!("sidekick-service-{}", std::process::id()));
    let good = |url: &str| {
        fs::write(&file, json!({"url": url, "password": "secret"}).to_string()).unwrap();
        Server::find(&file).is_ok()
    };
    assert!(
        good("http://127.0.0.1:4096")
            && good("http://localhost:4096/")
            && good("http://[::1]:4096")
    );
    for url in [
        "http://192.168.1.5:4096",
        "https://example.com",
        "http://127.0.0.1.example.com:80",
        "http://0.0.0.0:1",
        "",
    ] {
        assert!(!good(url), "{url}");
    }
    fs::remove_file(file).unwrap();
}

#[test]
fn bodies_come_in_any_pieces() {
    let whole = b"4\r\nWiki\r\n6;x=y\r\npedia \r\nE\r\nin \r\n\r\nchunks.\r\n0\r\n\r\n";
    for size in 1..whole.len() {
        let (mut body, mut raw, mut text) = (Body::Size, Vec::new(), Vec::new());
        for part in whole.chunks(size) {
            raw.extend(part);
            body.decode(&mut raw, &mut text).unwrap();
        }
        assert_eq!((body, text.as_slice()), (Body::Left(0), &b"Wikipedia in \r\n\r\nchunks."[..]));
    }
    for bad in ["zz\r\n", "3\r\nabcdef", "ffffffffffffffff\r\n", &"1".repeat(2000)] {
        let (mut raw, mut text) = (bad.as_bytes().to_vec(), Vec::new());
        assert!(Body::Size.decode(&mut raw, &mut text).is_err(), "{bad:.10}");
    }
}

#[test]
fn writes_base64() {
    for (text, code) in
        [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg==")]
    {
        assert_eq!(base64(text.as_bytes()), code);
    }
}

#[test]
fn models_have_two_parts() {
    assert_eq!(parse_model(" ").unwrap(), None);
    let model = Model { provider: "a".into(), id: "b/c:free".into() };
    assert_eq!(parse_model("a/b/c:free").unwrap(), Some(model));
    assert!(
        parse_model("gpt").is_err() && parse_model("/x").is_err() && parse_model("x/").is_err()
    );
}

#[test]
fn a_greeting_that_comes_with_the_head_is_heard_at_once() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let server = Server { address: listener.local_addr().unwrap(), login: String::new() };
    let (done, wait) = channel::<()>();
    let greeter = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let _ = stream.read(&mut [0; 4096]).unwrap();
        let all = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n10\r\ndata: {\"type\":1}\r\n2\r\n\n\n\r\n";
        stream.write_all(all).unwrap();
        // Nothing more comes, but the line stays open.
        let _ = wait.recv();
    });
    let began = Instant::now();
    assert!(Events::open(&server).is_ok());
    assert!(began.elapsed() < Duration::from_secs(5), "after {:?}", began.elapsed());
    drop(done);
    greeter.join().unwrap();
}
