//! What the other parts tell the main loop.

use std::io::Write;
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::mpsc::Sender;

use serde::{Deserialize, Serialize};

use crate::errands::Errand;

/// Longest text a note keeps, in characters.
pub const MAX_TEXT: usize = 400;
/// Longest name of who sent it, and longest key.
pub const MAX_NAME: usize = 60;

/// How she takes what she tells.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mood {
    #[default]
    Plain,
    Glad,
    Sad,
}

/// What a note may come through.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rank {
    /// It waits while the user focuses or doesn't want to be disturbed.
    #[default]
    Usual,
    /// The user wants to hear it at its time: it comes through a focus session, and is never dropped.
    Wanted,
    /// The user has just asked for it: it comes at once.
    Asked,
}

/// Something she tells the user in a bubble.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Note {
    pub text: String,
    /// Who says so: a small heading.
    pub from: Option<String>,
    /// A later note with the same key takes this one's place.
    pub key: Option<String>,
    /// How long to show it. None: as long as it takes to read. 0: until it is clicked away.
    pub seconds: Option<f64>,
    pub mood: Mood,
    pub rank: Rank,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    Say(Note),
    /// Take back the note with this key, shown or still waiting.
    Unsay(String),
    Hide,
    Show,
    /// Hold all notes for so many seconds. None: stop holding them.
    Quiet(Option<f64>),
    /// The screen was locked or unlocked.
    Locked(bool),
    /// The desktop prefers dark colors.
    DarkMode(bool),
    /// Music began to play, or no player plays any more.
    Music(bool),
    /// Open her chat box, or close it.
    Chat,
    /// Open it and ask this.
    Ask(String),
    /// Begin a new conversation.
    NewChat,
    /// What comes of the question with this number.
    Words(u64, Words),
    /// Something she is to do for the user.
    Errand(Errand),
    /// Tell what is going on.
    Status,
    /// Which coding agents are in the middle of something.
    Agents(Vec<AtWork>),
    /// Listen to the user, or send what was said so far.
    Talk,
    /// What her ears and her voice are doing.
    Voice(Heard),
    Quit,
}

/// A coding agent in the middle of a turn.
#[derive(Clone, Debug, PartialEq)]
pub struct AtWork {
    pub agent: &'static str,
    /// The name of the project's folder.
    pub folder: String,
    /// Seconds since the turn began, if it did, and since the agent was last heard of.
    pub working: Option<f64>,
    pub silent: f64,
    /// It can't go on without the user.
    pub waits: bool,
}

/// Her answer, as it comes.
#[derive(Clone, Debug, PartialEq)]
pub enum Words {
    Piece(String),
    /// In her answer she told herself to do something: the verb, and the rest. See `errands.rs`.
    Order(String, String),
    Done,
    Stopped,
    /// Why there is none.
    Failed(String),
}

/// News from the voice helper.
#[derive(Clone, Debug, PartialEq)]
pub enum Heard {
    /// The microphone is open now.
    Listening,
    /// How loud it is, 0 to 1.
    Level(f32),
    /// The microphone is closed, and she makes out what was said.
    Thinking,
    /// What was said. Empty if it was nothing.
    Text(String),
    /// She began to speak, or has said all.
    Speaking(bool),
    /// In words for the user.
    Failed(String),
}

/// Sends requests to the main loop, from any thread.
#[derive(Clone, Debug)]
pub struct Post {
    sender: Sender<Request>,
    wake: Arc<UnixStream>,
}

impl Post {
    /// `wake` is the writing end of what the main loop sleeps on.
    pub fn new(sender: Sender<Request>, wake: UnixStream) -> Post {
        Post { sender, wake: Arc::new(wake) }
    }

    /// False if the main loop has ended.
    pub fn send(&self, request: Request) -> bool {
        // The pipe is only full when a wake-up is already due.
        self.sender.send(request).is_ok() && {
            let _ = (&*self.wake).write(&[0]);
            true
        }
    }
}
