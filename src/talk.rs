//! Her chat box, but for its looks: what was asked and answered, and the line being typed.

use crate::chat::{MAX_ANSWER, MAX_QUESTION};
use crate::desktop::Key;
use crate::message::{Heard, Words};

/// The text being typed. The caret is between two characters, as a byte position.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Draft {
    pub text: String,
    pub caret: usize,
}

/// Marks and joiners belong to the character before them: one step, one letter on the screen.
/// This covers accents, the signs of Devanagari and its relatives, and emoji.
fn joins(before: Option<char>, c: char) -> bool {
    let mark = matches!(u32::from(c),
        0x300..=0x36f | 0x483..=0x489 | 0x591..=0x5bd | 0x610..=0x61a | 0x64b..=0x65f
        | 0x900..=0x903 | 0x93a..=0x93c | 0x93e..=0x94f | 0x951..=0x957 | 0x962 | 0x963
        | 0x981..=0x983 | 0x9bc | 0x9be..=0x9cd | 0x9d7 | 0xa01..=0xa03 | 0xa3c..=0xa4d
        | 0xa81..=0xa83 | 0xabc | 0xabe..=0xacd | 0xb82 | 0xbbe..=0xbcd | 0xc00..=0xc04
        | 0xc3e..=0xc56 | 0xe31 | 0xe34..=0xe3a | 0xe47..=0xe4e
        | 0x200c | 0x200d | 0x20d0..=0x20f0 | 0xfe00..=0xfe0f | 0x1f3fb..=0x1f3ff | 0xe0020..=0xe007f);
    mark || before == Some('\u{200d}')
}

impl Draft {
    fn next(&self) -> usize {
        let mut before = None;
        for (at, c) in self.text[self.caret..].char_indices() {
            if at > 0 && !joins(before, c) {
                return self.caret + at;
            }
            before = Some(c);
        }
        self.text.len()
    }

    fn previous(&self) -> usize {
        let mut at = self.caret;
        let head = &self.text[..self.caret];
        for (start, c) in head.char_indices().rev() {
            at = start;
            if !joins(head[..start].chars().next_back(), c) {
                break;
            }
        }
        at
    }

    /// The start of the word before the caret.
    fn word_left(&self) -> usize {
        let head = self.text[..self.caret].trim_end();
        head.rfind(char::is_whitespace)
            .map_or(0, |at| at + head[at..].chars().next().map_or(1, char::len_utf8))
    }

    /// The end of the word after it.
    fn word_right(&self) -> usize {
        let tail = &self.text[self.caret..];
        let blank = tail.len() - tail.trim_start().len();
        let word = tail[blank..].find(char::is_whitespace).unwrap_or(tail.len() - blank);
        self.caret + blank + word
    }

    /// The start and end of the line the caret is in.
    fn line(&self) -> (usize, usize) {
        let start = self.text[..self.caret].rfind('\n').map_or(0, |at| at + 1);
        let end = self.text[self.caret..].find('\n').map_or(self.text.len(), |at| self.caret + at);
        (start, end)
    }

    fn insert(&mut self, c: char) {
        if self.text.chars().count() < MAX_QUESTION {
            self.text.insert(self.caret, c);
            self.caret += c.len_utf8();
        }
    }

    fn cut(&mut self, from: usize, to: usize) {
        self.text.replace_range(from..to, "");
        self.caret = from;
    }
}

/// What the main loop has to do about a key.
#[derive(Clone, Debug, PartialEq)]
pub enum Wish {
    Nothing,
    /// Ask this, as the turn with this number.
    Ask(u64, String),
    /// Stop the answer that is coming.
    Stop,
    Close,
    /// Open the microphone, send what was said, or forget it.
    Listen,
    Finish,
    Cancel,
    /// Stop reading aloud.
    Hush,
    /// Scroll the answer by so many lines, and by so many of its pages. Up is negative.
    Lines(f64),
    Pages(f64),
}

/// How it stands with the last question.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Turn {
    /// None was asked in this conversation.
    #[default]
    None,
    /// The answer hasn't begun, or is coming.
    Thinking,
    Answering,
    Done,
    Failed,
}

impl Turn {
    pub fn name(self) -> &'static str {
        match self {
            Turn::None => "none",
            Turn::Thinking => "thinking",
            Turn::Answering => "answering",
            Turn::Done => "done",
            Turn::Failed => "failed",
        }
    }
}

/// What the microphone is doing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Ear {
    #[default]
    Off,
    /// It is about to open.
    Opening,
    Open,
    /// It is closed again, and she makes out what was said.
    Thinking,
}

impl Ear {
    pub fn name(self) -> &'static str {
        match self {
            Ear::Off => "off",
            Ear::Opening => "opening",
            Ear::Open => "open",
            Ear::Thinking => "thinking",
        }
    }
}

/// How many of the last sound levels are kept, to be drawn.
pub const LEVELS: usize = 24;

#[derive(Debug, Default)]
pub struct Talk {
    pub open: bool,
    /// She has the keyboard.
    pub focused: bool,
    pub draft: Draft,
    /// What an input method is still composing at the caret, and where the caret is in it.
    pub unfinished: (String, usize),
    pub question: String,
    /// Her answer, or why there is none.
    pub answer: String,
    pub turn: Turn,
    /// When the last question was asked.
    pub asked: f64,
    /// She can listen.
    pub voice: bool,
    pub ear: Ear,
    /// How loud it was lately, 0 to 1, the newest last.
    pub levels: [f32; LEVELS],
    /// She listened, and nobody said anything.
    pub missed: bool,
    /// She is reading aloud.
    pub speaking: bool,
    /// The last question was spoken.
    pub spoken: bool,
    number: u64,
    /// More of the answer came than she keeps.
    full: bool,
}

impl Talk {
    /// `voice`: she can listen.
    pub fn new(voice: bool) -> Talk {
        Talk { voice, ..Talk::default() }
    }

    /// The line as it is shown, with what an input method is composing: the text, the caret, and
    /// where the unfinished part is.
    pub fn line(&self) -> (String, usize, (usize, usize)) {
        let (part, inside) = &self.unfinished;
        let at = self.draft.caret;
        let mut text = self.draft.text.clone();
        text.insert_str(at, part);
        let inside = if part.is_char_boundary(*inside) { *inside } else { part.len() };
        (text, at + inside, (at, at + part.len()))
    }

    /// Is she still busy with the last question?
    pub fn is_busy(&self) -> bool {
        matches!(self.turn, Turn::Thinking | Turn::Answering)
    }

    pub fn ask(&mut self, text: &str, now: f64) -> Wish {
        let text = text.trim();
        if text.is_empty() || self.is_busy() {
            return Wish::Nothing;
        }
        self.number += 1;
        self.question = text.to_owned();
        self.answer.clear();
        self.full = false;
        self.turn = Turn::Thinking;
        self.asked = now;
        self.spoken = false;
        self.missed = false;
        Wish::Ask(self.number, self.question.clone())
    }

    /// A new conversation. The draft stays.
    pub fn forget(&mut self) {
        self.number += 1;
        self.question.clear();
        self.answer.clear();
        self.turn = Turn::None;
    }

    /// Is this about the question she is busy with?
    pub fn awaits(&self, number: u64) -> bool {
        number == self.number && self.is_busy()
    }

    /// The button with the microphone, or its key.
    pub fn microphone(&mut self) -> Wish {
        self.missed = false;
        match self.ear {
            Ear::Off => {
                self.ear = Ear::Opening;
                self.levels = [0.0; LEVELS];
                Wish::Listen
            }
            Ear::Opening => {
                self.ear = Ear::Off;
                Wish::Cancel
            }
            Ear::Open => {
                self.ear = Ear::Thinking;
                Wish::Finish
            }
            Ear::Thinking => Wish::Nothing,
        }
    }

    /// News from the voice helper. Some may still come after the user thought better of it.
    pub fn listen(&mut self, heard: Heard, now: f64) -> Wish {
        match heard {
            Heard::Listening if self.ear == Ear::Opening => self.ear = Ear::Open,
            Heard::Level(level) if self.ear == Ear::Open => {
                self.levels.rotate_left(1);
                self.levels[LEVELS - 1] = level.clamp(0.0, 1.0);
            }
            Heard::Thinking if self.ear != Ear::Off => self.ear = Ear::Thinking,
            Heard::Text(text) if self.ear != Ear::Off => {
                self.ear = Ear::Off;
                self.missed = text.trim().is_empty();
                let wish = self.ask(&text, now);
                self.spoken = wish != Wish::Nothing;
                if !self.spoken && !self.missed {
                    // She is still busy with something else: let the user send it.
                    let blank = !self.draft.text.is_empty() && !self.draft.text.ends_with(' ');
                    self.draft.caret = self.draft.text.len();
                    let more = blank.then_some(' ').into_iter().chain(text.trim().chars());
                    more.for_each(|c| self.draft.insert(c));
                }
                return wish;
            }
            Heard::Speaking(on) => self.speaking = on,
            Heard::Failed(why) => {
                self.ear = Ear::Off;
                self.speaking = false;
                if !self.is_busy() {
                    self.turn = Turn::Failed;
                    self.answer = why;
                }
            }
            _ => {}
        }
        Wish::Nothing
    }

    /// Something of the answer came. True if it is complete now, or never will be.
    pub fn hear(&mut self, number: u64, words: Words) -> bool {
        // Of a question that doesn't count any more.
        if number != self.number || !self.is_busy() {
            return false;
        }
        match words {
            Words::Piece(piece) => {
                self.turn = Turn::Answering;
                if self.full {
                    return false;
                }
                let good = piece.chars().map(|c| if c == '\t' { ' ' } else { c });
                self.answer.extend(good.filter(|c| !c.is_control() || *c == '\n'));
                if self.answer.is_empty() || self.answer.trim_start().len() < self.answer.len() {
                    self.answer = self.answer.trim_start().to_owned();
                }
                if let Some((end, _)) = self.answer.char_indices().nth(MAX_ANSWER) {
                    self.answer.truncate(end);
                    self.answer.push('…');
                    self.full = true;
                }
                return false;
            }
            // The main loop obeys it, and then calls `did`.
            Words::Order(..) => return false,
            Words::Done => {
                self.turn = Turn::Done;
                self.answer.truncate(self.answer.trim_end().len());
            }
            Words::Stopped => {
                self.turn = Turn::Done;
                if !self.answer.is_empty() {
                    self.answer = format!("{} …", self.answer.trim_end());
                }
            }
            Words::Failed(why) => {
                self.turn = Turn::Failed;
                self.answer = why;
            }
        }
        true
    }

    /// Writes the beginning of a question for the user to finish, if nothing is there yet.
    pub fn begin(&mut self, text: &str) {
        if self.draft.text.is_empty() {
            self.draft = Draft { text: text.to_owned(), caret: text.len() };
        }
    }

    /// Shows that she did something, in a line of its own in her answer.
    pub fn did(&mut self, what: &str) {
        self.turn = Turn::Answering;
        self.answer.truncate(self.answer.trim_end().len());
        if !self.answer.is_empty() {
            self.answer.push('\n');
        }
        self.answer.push_str(what);
        self.answer.push('\n');
    }

    /// The same for a question that she could answer herself, without the model.
    pub fn did_at_once(&mut self, what: &str) {
        self.did(what);
        self.hear(self.number, Words::Done);
    }

    pub fn key(&mut self, key: Key, now: f64) -> Wish {
        match (self.ear, key) {
            (Ear::Off, _) => {}
            (_, Key::Escape) => {
                self.ear = Ear::Off;
                return Wish::Cancel;
            }
            (Ear::Open, Key::Enter) => return self.microphone(),
            // The line can't be seen now.
            _ => return Wish::Nothing,
        }
        self.missed = false;
        let busy = self.is_busy();
        let draft = &mut self.draft;
        match key {
            Key::Char(c) if !c.is_control() => draft.insert(c),
            Key::Char(_) => {}
            Key::NewLine => draft.insert('\n'),
            Key::Enter => {
                let text = draft.text.clone();
                let wish = self.ask(&text, now);
                if wish != Wish::Nothing {
                    self.draft = Draft::default();
                }
                return wish;
            }
            Key::Escape if busy => return Wish::Stop,
            Key::Escape if self.speaking => return Wish::Hush,
            Key::Escape => return Wish::Close,
            Key::Backspace => draft.cut(draft.previous(), draft.caret),
            Key::BackWord => draft.cut(draft.word_left(), draft.caret),
            Key::Delete => draft.cut(draft.caret, draft.next()),
            Key::DeleteWord => draft.cut(draft.caret, draft.word_right()),
            Key::Left => draft.caret = draft.previous(),
            Key::Right => draft.caret = draft.next(),
            Key::WordLeft => draft.caret = draft.word_left(),
            Key::WordRight => draft.caret = draft.word_right(),
            Key::Home => draft.caret = draft.line().0,
            Key::End => draft.caret = draft.line().1,
            Key::ClearAll => *draft = Draft::default(),
            // Its text comes as letters.
            Key::Paste => {}
            Key::Up => return Wish::Lines(-1.0),
            Key::Down => return Wish::Lines(1.0),
            Key::PageUp => return Wish::Pages(-1.0),
            Key::PageDown => return Wish::Pages(1.0),
        }
        Wish::Nothing
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(text: &str) -> Talk {
        let mut talk = Talk::default();
        for c in text.chars() {
            assert_eq!(talk.key(Key::Char(c), 0.0), Wish::Nothing);
        }
        talk
    }

    fn keys(talk: &mut Talk, keys: &[Key]) -> String {
        for key in keys {
            talk.key(*key, 0.0);
        }
        let Draft { text, caret } = &talk.draft;
        format!("{}|{}", &text[..*caret], &text[*caret..])
    }

    #[test]
    fn edits_a_line() {
        let mut talk = typed("hello big world");
        assert_eq!(keys(&mut talk, &[Key::Left, Key::Backspace]), "hello big wor|d");
        assert_eq!(keys(&mut talk, &[Key::WordLeft]), "hello big |word");
        assert_eq!(keys(&mut talk, &[Key::BackWord]), "hello |word");
        assert_eq!(keys(&mut talk, &[Key::Home, Key::WordRight]), "hello| word");
        assert_eq!(keys(&mut talk, &[Key::DeleteWord, Key::Char('!')]), "hello!|");
        assert_eq!(keys(&mut talk, &[Key::Right, Key::Delete]), "hello!|");
        assert_eq!(keys(&mut talk, &[Key::Home, Key::Left, Key::Backspace]), "|hello!");
        assert_eq!(keys(&mut talk, &[Key::Delete, Key::Char('\u{7}')]), "|ello!");
        assert_eq!(keys(&mut talk, &[Key::End, Key::NewLine, Key::Char('x')]), "ello!\nx|");
        assert_eq!(keys(&mut talk, &[Key::Home]), "ello!\n|x");
        assert_eq!(keys(&mut talk, &[Key::ClearAll]), "|");
    }

    #[test]
    fn shows_what_is_being_composed_in_its_place() {
        let mut talk = typed("ab");
        keys(&mut talk, &[Key::Left]);
        assert_eq!(talk.line(), ("ab".into(), 1, (1, 1)));
        talk.unfinished = ("にほ".into(), 3);
        assert_eq!(talk.line(), ("aにほb".into(), 4, (1, 7)));
        talk.unfinished.1 = 4;
        assert_eq!(talk.line().1, 7, "not in the middle of a letter");
        assert_eq!(talk.draft.text, "ab", "nothing is typed before it is finished");
    }

    #[test]
    fn steps_over_whole_letters() {
        // Each of these is one letter on the screen.
        for letter in ["é", "e\u{301}", "नि", "र्", "👍🏽", "👩\u{200d}💻", "❤\u{fe0f}"]
        {
            let mut talk = typed(&format!("a{letter}b"));
            keys(&mut talk, &[Key::Left, Key::Left]);
            assert_eq!(talk.draft.caret, 1, "{letter}");
            keys(&mut talk, &[Key::Right]);
            assert_eq!(talk.draft.caret, 1 + letter.len(), "{letter}");
            assert_eq!(keys(&mut talk, &[Key::Backspace]), "a|b", "{letter}");
        }
    }

    #[test]
    fn any_keys_do_no_harm() {
        let all = [
            Key::Char('न'),
            Key::Char('\u{93f}'),
            Key::Char('\u{200d}'),
            Key::Char('😀'),
            Key::Char(' '),
            Key::Char('a'),
            Key::NewLine,
            Key::Backspace,
            Key::BackWord,
            Key::Delete,
            Key::DeleteWord,
            Key::Left,
            Key::Right,
            Key::WordLeft,
            Key::WordRight,
            Key::Home,
            Key::End,
            Key::ClearAll,
        ];
        let mut rng = crate::brain::Rng::new(7);
        let mut talk = Talk::default();
        for _ in 0..200_000 {
            let index = rng.between(0.0, all.len() as f64) as usize;
            // Clearing all would keep it short for ever.
            if all[index] != Key::ClearAll || rng.chance(0.01) {
                talk.key(all[index], 0.0);
            }
            assert!(talk.draft.text.is_char_boundary(talk.draft.caret));
        }
    }

    #[test]
    fn a_spoken_question() {
        let mut talk = typed("draft");
        assert_eq!(talk.microphone(), Wish::Listen);
        assert_eq!(talk.listen(Heard::Level(0.5), 0.0), Wish::Nothing);
        assert_eq!(talk.levels, [0.0; LEVELS], "not open yet");
        talk.listen(Heard::Listening, 0.0);
        talk.listen(Heard::Level(0.5), 0.0);
        talk.listen(Heard::Level(7.0), 0.0);
        assert_eq!((talk.ear, &talk.levels[LEVELS - 2..]), (Ear::Open, &[0.5, 1.0][..]));
        assert_eq!(talk.key(Key::Char('x'), 0.0), Wish::Nothing);
        assert_eq!(talk.key(Key::Enter, 0.0), Wish::Finish);
        talk.listen(Heard::Thinking, 0.0);
        assert_eq!(talk.microphone(), Wish::Nothing);
        let wish = talk.listen(Heard::Text(" Who are you? ".into()), 3.0);
        assert_eq!(wish, Wish::Ask(1, "Who are you?".into()));
        assert!(talk.spoken && talk.ear == Ear::Off && talk.awaits(1) && !talk.awaits(2));
        assert_eq!(talk.draft.text, "draft");

        // She is still answering: what is said goes into the line.
        talk.microphone();
        talk.listen(Heard::Listening, 0.0);
        assert_eq!(talk.listen(Heard::Text("And you?".into()), 0.0), Wish::Nothing);
        assert_eq!(talk.draft.text, "draft And you?");
        talk.hear(1, Words::Done);
        talk.listen(Heard::Speaking(true), 0.0);
        assert_eq!(talk.key(Key::Escape, 0.0), Wish::Hush);
        talk.listen(Heard::Speaking(false), 0.0);
        assert_eq!(talk.key(Key::Escape, 0.0), Wish::Close);
        // A typed question is not a spoken one.
        assert_eq!(talk.key(Key::Enter, 0.0), Wish::Ask(2, "draft And you?".into()));
        assert!(!talk.spoken);
    }

    #[test]
    fn listening_can_come_to_nothing() {
        let mut talk = Talk::default();
        talk.microphone();
        assert_eq!(talk.microphone(), Wish::Cancel, "before it is open");
        // Too late: it was cancelled.
        talk.listen(Heard::Listening, 0.0);
        talk.listen(Heard::Thinking, 0.0);
        assert_eq!(talk.listen(Heard::Text("hello".into()), 0.0), Wish::Nothing);
        assert_eq!((talk.ear, talk.turn, talk.missed), (Ear::Off, Turn::None, false));
        talk.microphone();
        talk.listen(Heard::Listening, 0.0);
        assert_eq!(talk.key(Key::Escape, 0.0), Wish::Cancel);
        talk.microphone();
        talk.listen(Heard::Listening, 0.0);
        assert_eq!(talk.listen(Heard::Text(String::new()), 0.0), Wish::Nothing);
        assert!(talk.missed && talk.ear == Ear::Off);
        talk.microphone();
        assert!(!talk.missed);
        talk.listen(Heard::Failed("No microphone.".into()), 0.0);
        assert_eq!((talk.ear, talk.turn), (Ear::Off, Turn::Failed));
        assert_eq!(talk.answer, "No microphone.");
    }

    #[test]
    fn a_question_and_its_answer() {
        let mut talk = typed("  hi there ");
        assert_eq!(talk.key(Key::Enter, 5.0), Wish::Ask(1, "hi there".into()));
        assert_eq!((talk.turn, talk.draft.text.as_str(), talk.asked), (Turn::Thinking, "", 5.0));
        // One can type on, but not send yet.
        talk.key(Key::Char('x'), 0.0);
        assert_eq!(talk.key(Key::Enter, 6.0), Wish::Nothing);
        assert_eq!(talk.draft.text, "x");
        assert!(!talk.hear(1, Words::Piece("\n Hel".into())));
        assert!(!talk.hear(7, Words::Piece("nonsense".into())));
        assert!(!talk.hear(1, Words::Piece("lo\u{1b}!\tYou".into())));
        assert_eq!((talk.turn, talk.answer.as_str()), (Turn::Answering, "Hello! You"));
        assert!(talk.hear(1, Words::Done));
        assert!(!talk.hear(1, Words::Done), "only once");
        assert_eq!(talk.key(Key::Escape, 0.0), Wish::Close);
        assert_eq!(talk.draft.text, "x", "the draft stays");
    }

    #[test]
    fn shows_what_she_did() {
        let mut talk = typed("remind me");
        talk.key(Key::Enter, 0.0);
        talk.hear(1, Words::Piece("Sure!\n\n".into()));
        assert!(!talk.hear(1, Words::Order("remind".into(), "20m tea".into())));
        talk.did("Reminder: 15:30 tea");
        talk.hear(1, Words::Piece("\nWhat else?".into()));
        assert!(talk.hear(1, Words::Done));
        assert_eq!(talk.answer, "Sure!\nReminder: 15:30 tea\n\nWhat else?");
        talk.ask("remind me in 5m to eat", 0.0);
        talk.did_at_once("Reminder: 15:10 eat");
        assert_eq!((talk.turn, talk.answer.as_str()), (Turn::Done, "Reminder: 15:10 eat"));
    }

    #[test]
    fn stopping_failing_and_forgetting() {
        let mut talk = typed("a");
        talk.key(Key::Enter, 0.0);
        talk.hear(1, Words::Piece("One, two".into()));
        assert_eq!(talk.key(Key::Escape, 0.0), Wish::Stop);
        assert!(talk.hear(1, Words::Stopped));
        assert_eq!(talk.answer, "One, two …");
        assert_eq!(talk.ask("b", 0.0), Wish::Ask(2, "b".into()));
        assert!(talk.hear(2, Words::Failed("no network".into())));
        assert_eq!((talk.turn, talk.answer.as_str()), (Turn::Failed, "no network"));
        talk.ask("c", 0.0);
        talk.forget();
        assert!(!talk.hear(3, Words::Piece("late".into())));
        assert_eq!((talk.turn, talk.answer.as_str(), talk.question.as_str()), (Turn::None, "", ""));
        assert_eq!(talk.ask("   ", 0.0), Wish::Nothing);
    }

    #[test]
    fn nothing_grows_without_end() {
        let mut talk = typed(&"x".repeat(MAX_QUESTION + 50));
        assert_eq!(talk.draft.text.len(), MAX_QUESTION);
        talk.key(Key::Enter, 0.0);
        for _ in 0..100 {
            talk.hear(1, Words::Piece("é".repeat(1000)));
        }
        assert_eq!(talk.answer.chars().count(), MAX_ANSWER + 1);
    }
}
