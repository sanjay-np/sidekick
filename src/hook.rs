//! Activity reports from Codex, Claude Code and OpenCode.
//!
//! The agents run this command while they work, so it must never be in their way: it prints
//! nothing, for they read what a hook prints, it always succeeds, for a hook that fails can stop
//! them, and it gives up quickly. It passes on what happened, the session and the name of the
//! folder. It never even keeps what was typed, answered or run.

use std::io::{BufReader, Read};
use std::path::Path;
use std::process::ExitCode;
use std::sync::mpsc;
use std::time::Duration;

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

use crate::message::{AtWork, Mood, Note, Request};
use crate::{chat, control};

/// The longest an agent has to wait for us.
const LIMIT: Duration = Duration::from_millis(120);
/// How many sessions she keeps in mind. Not every session says goodbye.
const SESSIONS: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Agent {
    Claude,
    Codex,
    OpenCode,
}

impl Agent {
    fn name(self) -> &'static str {
        match self {
            Agent::Claude => "Claude",
            Agent::Codex => "Codex",
            Agent::OpenCode => "OpenCode",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Event {
    /// A turn began, or goes on after work in the background.
    Start,
    /// It asks for permission. Nothing is said yet: most are answered at once.
    Asks,
    /// Its request for permission is still waiting.
    Needs,
    /// It waits for something else.
    Waits,
    /// Whatever this one asked has been answered.
    Answered,
    Done,
    /// The turn ended with an error.
    Failed,
    /// The user stopped the turn.
    Stopped,
    /// The session is over.
    End,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Report {
    pub agent: Agent,
    pub event: Event,
    pub session: String,
    /// Which subagent of the session it is about, if not the main one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// The name of the project's folder, not its path.
    pub folder: String,
}

/// Runs `sidekick hook ...`.
pub fn run(args: &[String]) -> ExitCode {
    let read: fn(&mut dyn Read) -> Result<Option<Report>> = match args {
        [agent] if agent == "claude" => read_claude,
        [agent] if agent == "codex" => read_codex,
        [agent] if agent == "opencode" => read_opencode,
        _ => {
            eprintln!("sidekick: usage: sidekick hook claude|codex|opencode");
            // Not 2, as for other wrong commands: from a hook that would stop Claude.
            return ExitCode::from(1);
        }
    };
    let (done, wait) = mpsc::channel();
    // Reading and connecting can hang. Then this thread is left behind when the process ends.
    let worker = std::thread::Builder::new().stack_size(256 << 10).spawn(move || {
        let mut input = BufReader::new(std::io::stdin().lock());
        if let Ok(Some(report)) = read(&mut input) {
            let _ = control::report(report);
        }
        let _ = done.send(());
    });
    if worker.is_ok() {
        let _ = wait.recv_timeout(LIMIT);
    }
    ExitCode::SUCCESS
}

/// Reads one JSON object and nothing after it: the agent may keep the pipe open.
fn read_object<T: for<'a> Deserialize<'a>>(input: &mut dyn Read) -> Result<T> {
    Ok(T::deserialize(&mut serde_json::Deserializer::from_reader(input))?)
}

fn read_claude(input: &mut dyn Read) -> Result<Option<Report>> {
    let input: Claude = read_object(input)?;
    // Claude may have changed to another folder since; the project stays.
    let project = std::env::var("CLAUDE_PROJECT_DIR").ok().filter(|dir| !dir.is_empty());
    Ok(input.event().map(|event| Report {
        agent: Agent::Claude,
        event,
        folder: folder_name(project.as_deref().unwrap_or(&input.cwd)),
        session: input.session_id,
        by: input.agent_id,
    }))
}

/// Codex sends a permission request directly, without a later notification.
fn read_codex(input: &mut dyn Read) -> Result<Option<Report>> {
    #[derive(Deserialize)]
    struct Input {
        hook_event_name: String,
        session_id: String,
        cwd: String,
    }
    let Input { hook_event_name, session_id, cwd } = read_object(input)?;
    let event = match hook_event_name.as_str() {
        "UserPromptSubmit" => Event::Start,
        "PermissionRequest" => Event::Needs,
        "PostToolUse" => Event::Answered,
        "Stop" => Event::Done,
        "Interrupt" => Event::Stopped,
        "SessionEnd" => Event::End,
        _ => return Ok(None),
    };
    Ok(Some(Report {
        agent: Agent::Codex,
        event,
        session: session_id,
        by: None,
        folder: folder_name(&cwd),
    }))
}

/// What packaging/opencode-sidekick.js sends.
fn read_opencode(input: &mut dyn Read) -> Result<Option<Report>> {
    #[derive(Deserialize)]
    struct Input {
        event: Event,
        session: String,
        folder: String,
    }
    let Input { event, session, folder } = read_object(input)?;
    // Talking with her is no work she has to report.
    if chat::room().is_some_and(|room| Path::new(&folder) == room) {
        return Ok(None);
    }
    let folder = folder_name(&folder);
    // The plugin does the counting itself: there a subagent is a session of its own.
    Ok(Some(Report { agent: Agent::OpenCode, event, session, by: None, folder }))
}

fn folder_name(path: &str) -> String {
    Path::new(path).file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The few fields we need of what Claude Code gives its hooks; the rest is skipped unread.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Claude {
    hook_event_name: String,
    session_id: String,
    cwd: String,
    notification_type: String,
    /// Set when the event comes from a subagent.
    agent_id: Option<String>,
    background_tasks: Option<Vec<Task>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Task {
    r#type: String,
}

impl Claude {
    fn event(&self) -> Option<Event> {
        let own = self.agent_id.is_none();
        Some(match self.hook_event_name.as_str() {
            "UserPromptSubmit" if own => Event::Start,
            // It says who asks, which the notification doesn't.
            "PermissionRequest" => Event::Asks,
            "Notification" => match self.notification_type.as_str() {
                "permission_prompt" => Event::Needs,
                "elicitation_dialog" | "elicitation_url_dialog" | "quota_auto_resume_stale" => {
                    Event::Waits
                }
                _ => return None,
            },
            "PostToolBatch" => Event::Answered,
            // Subagents still at work will wake Claude up again: only then is it finished.
            "Stop" if own && !self.has_subagents() => Event::Done,
            "StopFailure" if own => Event::Failed,
            "Interrupt" if own => Event::Stopped,
            "SessionEnd" => Event::End,
            _ => return None,
        })
    }

    fn has_subagents(&self) -> bool {
        let tasks = self.background_tasks.as_deref().unwrap_or_default();
        // Others, such as a development server in a shell, may never end.
        tasks.iter().any(|task| matches!(task.r#type.as_str(), "subagent" | "workflow"))
    }
}

#[derive(Debug)]
struct Session {
    agent: Agent,
    id: String,
    /// When the turn began, while there is one.
    began: Option<f64>,
    /// Who waits for permission: several subagents can at once.
    asking: Vec<Option<String>>,
    /// She has said so.
    told: bool,
    folder: String,
    /// When it was last heard of.
    heard: f64,
}

/// Follows the agents' turns and decides what she says about them.
#[derive(Debug)]
pub struct Turns {
    /// Shorter turns, in seconds, are not worth a word: the user is still watching.
    after: f64,
    /// The one heard of last is at the end.
    sessions: Vec<Session>,
}

impl Turns {
    pub fn new(after: Duration) -> Turns {
        Turns { after: after.as_secs_f64(), sessions: Vec::new() }
    }

    pub fn report(&mut self, report: Report, now: f64) -> Result<Option<Request>> {
        let Report { agent, event, session: id, by, folder } = report;
        if id.is_empty() {
            bail!("session is empty");
        }
        let known = self.sessions.iter().position(|old| old.agent == agent && old.id == id);
        let mut session = match known {
            Some(place) => self.sessions.remove(place),
            None => Session {
                agent,
                id,
                began: None,
                asking: Vec::new(),
                told: false,
                folder: String::new(),
                heard: now,
            },
        };
        session.heard = now;
        session.folder.clone_from(&folder);
        let key = control::name(&format!("{}:{}", agent.name().to_lowercase(), session.id));
        let say = |what: &str, seconds, mood| {
            let place = if folder.is_empty() { String::new() } else { format!(" in {folder}") };
            Some(Request::Say(Note {
                text: format!("{} {what}{place}", agent.name()),
                from: Some(agent.name().to_owned()),
                key: Some(key.clone()),
                seconds,
                mood,
                ..Note::default()
            }))
        };
        let mut news = None;
        match event {
            // Not always the user: Claude also starts a turn when something in the background is
            // done. So this is no reason to take back that it has finished.
            Event::Start => {
                session.began.get_or_insert(now);
                session.asking.retain(Option::is_some);
            }
            Event::Asks => {
                if !session.asking.contains(&by) && session.asking.len() < SESSIONS {
                    session.asking.push(by);
                }
            }
            Event::Needs => news = say("needs your OK", Some(0.0), Mood::Plain),
            Event::Waits => news = say("is waiting for you", Some(0.0), Mood::Plain),
            // The others may still be asking.
            Event::Answered => session.asking.retain(|other| *other != by),
            Event::Stopped => {
                session.began = None;
                session.asking.retain(Option::is_some);
            }
            Event::Done | Event::Failed => {
                session.asking.clear();
                if session.began.take().is_some_and(|began| now - began >= self.after) {
                    news = if event == Event::Done {
                        say("has finished", None, Mood::Glad)
                    } else {
                        say("stopped with an error", None, Mood::Sad)
                    };
                }
            }
            Event::End => {
                session.began = None;
                session.asking.clear();
            }
        }
        let asks = matches!(event, Event::Needs | Event::Waits);
        // Any news takes the place of the question.
        let settled = session.told && session.asking.is_empty() && !asks;
        session.told = asks || session.told && !settled;
        if session.began.is_some() || session.told || !session.asking.is_empty() {
            self.sessions.push(session);
            if self.sessions.len() > SESSIONS {
                self.sessions.remove(0);
            }
        }
        Ok(news.or_else(|| settled.then_some(Request::Unsay(key))))
    }

    /// Who is in the middle of a turn, or waits for the user.
    pub fn at_work(&self, now: f64) -> Vec<AtWork> {
        let busy = self.sessions.iter().filter(|session| session.began.is_some() || session.told);
        let tell = |session: &Session| AtWork {
            agent: session.agent.name(),
            folder: session.folder.clone(),
            working: session.began.map(|began| now - began),
            silent: now - session.heard,
            waits: session.told,
        };
        busy.map(tell).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turns() -> Turns {
        Turns::new(Duration::from_secs(30))
    }

    fn tell(turns: &mut Turns, event: Event, session: &str, now: f64) -> Option<Request> {
        tell_by(turns, event, session, None, now)
    }

    fn tell_by(
        turns: &mut Turns,
        event: Event,
        session: &str,
        by: Option<&str>,
        now: f64,
    ) -> Option<Request> {
        let report = Report {
            agent: Agent::Claude,
            event,
            session: session.into(),
            by: by.map(str::to_owned),
            folder: "sidekick".into(),
        };
        turns.report(report, now).unwrap()
    }

    fn note(text: &str, seconds: Option<f64>) -> Option<Request> {
        Some(Request::Say(Note {
            text: text.into(),
            from: Some("Claude".into()),
            key: Some("claude:a".into()),
            seconds,
            mood: match text {
                _ if text.contains("finished") => Mood::Glad,
                _ if text.contains("error") => Mood::Sad,
                _ => Mood::Plain,
            },
            ..Note::default()
        }))
    }

    fn unsay() -> Option<Request> {
        Some(Request::Unsay("claude:a".into()))
    }

    #[test]
    fn only_long_turns_are_worth_a_word() {
        let mut turns = turns();
        assert_eq!(tell(&mut turns, Event::Start, "a", 0.0), None);
        assert_eq!(tell(&mut turns, Event::Done, "a", 29.0), None);
        assert_eq!(tell(&mut turns, Event::Start, "a", 100.0), None);
        // Another message during the turn doesn't make it shorter.
        assert_eq!(tell(&mut turns, Event::Start, "a", 125.0), None);
        let finished = note("Claude has finished in sidekick", None);
        assert_eq!(tell(&mut turns, Event::Done, "a", 130.0), finished);
        // No turn that we know of.
        assert_eq!(tell(&mut turns, Event::Done, "a", 500.0), None);
        // Perhaps a turn of its own: the user may not have seen the news yet.
        assert_eq!(tell(&mut turns, Event::Start, "a", 501.0), None);
        let failed = note("Claude stopped with an error in sidekick", None);
        assert_eq!(tell(&mut turns, Event::Failed, "a", 600.0), failed);
    }

    #[test]
    fn a_question_goes_away_with_the_answer() {
        let needs = note("Claude needs your OK in sidekick", Some(0.0));
        for event in [Event::Answered, Event::Done, Event::Failed, Event::Stopped, Event::End] {
            let mut turns = turns();
            tell(&mut turns, Event::Start, "a", 0.0);
            assert_eq!(tell(&mut turns, event, "b", 1.0), None);
            assert_eq!(tell(&mut turns, Event::Needs, "a", 2.0), needs);
            assert_eq!(tell(&mut turns, event, "b", 3.0), None);
            assert_eq!(tell(&mut turns, event, "a", 4.0), unsay(), "{event:?}");
            assert_eq!(tell(&mut turns, event, "a", 5.0), None, "{event:?}");
        }
        let mut turns = turns();
        let waits = note("Claude is waiting for you in sidekick", Some(0.0));
        assert_eq!(tell(&mut turns, Event::Waits, "a", 0.0), waits);
        assert_eq!(tell(&mut turns, Event::Start, "a", 1.0), unsay());
        // The news takes the question's place.
        tell(&mut turns, Event::Needs, "a", 50.0);
        let finished = note("Claude has finished in sidekick", None);
        assert_eq!(tell(&mut turns, Event::Done, "a", 60.0), finished);
        // Closing the session doesn't take the news back.
        assert_eq!(tell(&mut turns, Event::End, "a", 61.0), None);
    }

    #[test]
    fn subagents_at_work_do_not_answer_for_others() {
        let mut turns = turns();
        let needs = note("Claude needs your OK in sidekick", Some(0.0));
        tell(&mut turns, Event::Start, "a", 0.0);
        assert_eq!(tell_by(&mut turns, Event::Asks, "a", Some("x"), 1.0), None);
        assert_eq!(tell_by(&mut turns, Event::Asks, "a", Some("y"), 2.0), None);
        assert_eq!(tell(&mut turns, Event::Needs, "a", 7.0), needs);
        assert_eq!(tell_by(&mut turns, Event::Answered, "a", Some("z"), 8.0), None);
        assert_eq!(tell(&mut turns, Event::Answered, "a", 8.0), None);
        // One of them reports to the main agent, which starts a turn.
        assert_eq!(tell(&mut turns, Event::Start, "a", 9.0), None);
        assert_eq!(tell_by(&mut turns, Event::Answered, "a", Some("x"), 10.0), None);
        assert_eq!(tell_by(&mut turns, Event::Answered, "a", Some("y"), 11.0), unsay());
        // The main agent asks and gets a new message instead of an answer.
        tell(&mut turns, Event::Asks, "a", 12.0);
        tell(&mut turns, Event::Needs, "a", 18.0);
        assert_eq!(tell(&mut turns, Event::Start, "a", 19.0), unsay());
        // Answered before she was told: nothing to take back.
        tell(&mut turns, Event::Asks, "a", 20.0);
        assert_eq!(tell(&mut turns, Event::Answered, "a", 21.0), None);
    }

    #[test]
    fn stopped_turns_do_not_count() {
        let mut turns = turns();
        tell(&mut turns, Event::Start, "a", 0.0);
        tell(&mut turns, Event::Stopped, "a", 5.0);
        tell(&mut turns, Event::Start, "a", 1000.0);
        assert_eq!(tell(&mut turns, Event::Done, "a", 1005.0), None);
    }

    #[test]
    fn sessions_are_forgotten() {
        let mut turns = turns();
        tell(&mut turns, Event::Start, "a", 0.0);
        tell(&mut turns, Event::End, "a", 1.0);
        assert!(turns.sessions.is_empty());
        tell(&mut turns, Event::Start, "a", 0.0);
        tell(&mut turns, Event::Done, "a", 1.0);
        assert!(turns.sessions.is_empty());
        for id in 0..SESSIONS + 5 {
            tell(&mut turns, Event::Start, &id.to_string(), 0.0);
            tell(&mut turns, Event::Start, "a", 0.0);
        }
        assert_eq!(turns.sessions.len(), SESSIONS);
        assert!(tell(&mut turns, Event::Done, "a", 99.0).is_some());
        assert!(tell(&mut turns, Event::Done, "0", 99.0).is_none());
    }

    #[test]
    fn knows_who_is_at_work() {
        let mut turns = turns();
        assert!(turns.at_work(0.0).is_empty());
        tell(&mut turns, Event::Start, "a", 0.0);
        tell(&mut turns, Event::Asks, "b", 5.0);
        let work = |working, silent, waits| AtWork {
            agent: "Claude",
            folder: "sidekick".into(),
            working,
            silent,
            waits,
        };
        assert_eq!(turns.at_work(9.0), [work(Some(9.0), 9.0, false)], "most get their OK at once");
        tell(&mut turns, Event::Needs, "b", 10.0);
        tell(&mut turns, Event::Answered, "a", 11.0);
        let both = [work(None, 2.0, true), work(Some(12.0), 1.0, false)];
        assert_eq!(turns.at_work(12.0), both);
        tell(&mut turns, Event::Answered, "b", 13.0);
        tell(&mut turns, Event::Done, "a", 14.0);
        assert!(turns.at_work(15.0).is_empty());
    }

    #[test]
    fn agents_are_told_apart() {
        let mut turns = turns();
        let report = |agent, event, folder: &str| Report {
            agent,
            event,
            session: "a".into(),
            by: None,
            folder: folder.into(),
        };
        turns.report(report(Agent::Claude, Event::Start, "x"), 0.0).unwrap();
        let done = report(Agent::OpenCode, Event::Done, "x");
        assert_eq!(turns.report(done, 99.0).unwrap(), None);
        let needs = report(Agent::OpenCode, Event::Needs, "");
        let Ok(Some(Request::Say(note))) = turns.report(needs, 99.0) else { panic!() };
        assert_eq!(note.text, "OpenCode needs your OK");
        assert_eq!(note.key.as_deref(), Some("opencode:a"));
        let nobody = Report { session: String::new(), ..report(Agent::Claude, Event::Start, "x") };
        assert!(turns.report(nobody, 0.0).is_err());
    }

    #[test]
    fn codex_reports_only_activity_and_clears_requests() {
        let mut turns = turns();
        let mut send = |event: &str, now| {
            let input = serde_json::json!({
                "hook_event_name": event, "session_id": "thread", "turn_id": "turn",
                "cwd": "/private/sidekick/", "prompt": "secret", "tool_input": {"command": "secret"},
                "tool_response": "secret", "last_assistant_message": "secret"
            }).to_string();
            let report = read_codex(&mut input.as_bytes()).unwrap()?;
            assert_eq!(report.agent, Agent::Codex);
            assert_eq!(report.folder, "sidekick");
            assert!(!serde_json::to_string(&report).unwrap().contains("secret"));
            turns.report(report, now).unwrap()
        };
        assert_eq!(send("UserPromptSubmit", 0.0), None);
        let Some(Request::Say(note)) = send("PermissionRequest", 2.0) else { panic!() };
        assert_eq!(note.text, "Codex needs your OK in sidekick");
        let cleared = Some(Request::Unsay("codex:thread".into()));
        assert_eq!(send("PostToolUse", 3.0), cleared);
        assert_eq!(send("SubagentStop", 33.0), None);
        let Some(Request::Say(note)) = send("Stop", 34.0) else { panic!() };
        assert_eq!(note.text, "Codex has finished in sidekick");
        assert_eq!(note.mood, Mood::Glad);
        for end in ["Interrupt", "SessionEnd"] {
            send("UserPromptSubmit", 40.0);
            send("PermissionRequest", 41.0);
            assert_eq!(send(end, 80.0), cleared);
            assert_eq!(send("Stop", 81.0), None);
        }
    }

    fn claude(fields: &str) -> Option<Event> {
        let text = format!(
            r#"{{"session_id":"a","transcript_path":"/x","cwd":"/home/me/proj",{fields}}} trailing"#
        );
        read_object::<Claude>(&mut text.as_bytes()).unwrap().event()
    }

    #[test]
    fn the_events_of_claude_code() {
        for (fields, event) in [
            (r#""hook_event_name":"UserPromptSubmit","prompt":"secret""#, Some(Event::Start)),
            (r#""hook_event_name":"UserPromptSubmit","agent_id":"b""#, None),
            (r#""hook_event_name":"PermissionRequest","tool_name":"Bash""#, Some(Event::Asks)),
            (
                r#""hook_event_name":"Notification","notification_type":"permission_prompt""#,
                Some(Event::Needs),
            ),
            (
                r#""hook_event_name":"Notification","notification_type":"elicitation_dialog""#,
                Some(Event::Waits),
            ),
            (r#""hook_event_name":"Notification","notification_type":"idle_prompt""#, None),
            (
                r#""hook_event_name":"PostToolBatch","tool_calls":[{"a":[{}]}]"#,
                Some(Event::Answered),
            ),
            (r#""hook_event_name":"Stop""#, Some(Event::Done)),
            (r#""hook_event_name":"Stop","background_tasks":[]"#, Some(Event::Done)),
            (
                r#""hook_event_name":"Stop","background_tasks":[{"type":"shell"}]"#,
                Some(Event::Done),
            ),
            (r#""hook_event_name":"Stop","background_tasks":[{"type":"subagent"}]"#, None),
            (r#""hook_event_name":"SubagentStop","agent_id":"b""#, None),
            (r#""hook_event_name":"StopFailure","error":"rate_limit""#, Some(Event::Failed)),
            (r#""hook_event_name":"Interrupt","source":"user""#, Some(Event::Stopped)),
            (r#""hook_event_name":"SessionEnd","reason":"other""#, Some(Event::End)),
            (r#""hook_event_name":"PreToolUse""#, None),
        ] {
            assert_eq!(claude(fields), event, "{fields}");
        }
    }

    #[test]
    fn our_own_plugin_is_understood() {
        let mut input: &[u8] = br#"{"event":"needs","session":"ses_1","folder":"/home/me/proj"}"#;
        let report = Report {
            agent: Agent::OpenCode,
            event: Event::Needs,
            session: "ses_1".into(),
            by: None,
            folder: "proj".into(),
        };
        assert_eq!(read_opencode(&mut input).unwrap(), Some(report));
        assert!(
            read_opencode(&mut &br#"{"event":"party","session":"a","folder":""}"#[..]).is_err()
        );
        assert_eq!(folder_name("/"), "");
    }
}
