//! What she does for the user: reminders and focus sessions. She keeps them herself, in a file, so that
//! they outlast a restart. Nothing here needs the network.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};

use crate::clock;
use crate::config::xdg_dir;
use crate::control::clean;
use crate::message::{Mood, Note, Rank};

/// The longest text of an errand, in characters.
const MAX_WORDS: usize = 200;
const MAX_REMINDERS: usize = 50;
/// The furthest a reminder can be away.
const MAX_AHEAD: i64 = 366 * 24 * 3600;
/// Minutes of a focus session if nobody says how long, and the most there can be.
pub const FOCUS: u32 = 25;
const MAX_FOCUS: u32 = 240;
/// Told so many seconds late, a reminder says when it was due.
const LATE: i64 = 120;

/// Something she is asked to do: in the chat, by a command or in her menu.
#[derive(Clone, Debug, PartialEq)]
pub enum Errand {
    /// At this time, seconds since 1970.
    Remind {
        at: i64,
        text: String,
    },
    /// Forget the reminder with this number.
    Forget(u32),
    Focus {
        minutes: u32,
        on: String,
    },
    EndFocus,
}

impl Errand {
    pub const VERBS: [&str; 3] = ["remind", "forget", "focus"];

    /// Reads "remind", "20m call Ram". What is wrong is said in words for the user.
    pub fn parse(verb: &str, words: &str, now: i64) -> Result<Errand> {
        let words = clean(&words.replace('\n', " "), 2 * MAX_WORDS);
        match verb {
            "remind" => {
                let (at, text) = read_time(&words, now)?;
                let text = without(text, &["to"]);
                ensure!(!text.is_empty(), "what shall I remind you of?");
                ensure!(at > now, "{} is over already", clock::tell(at, now));
                ensure!(at - now <= MAX_AHEAD, "that is more than a year away");
                Ok(Errand::Remind { at, text: clean(text, MAX_WORDS) })
            }
            "forget" => {
                let number = words.trim_start_matches('#').parse().ok();
                Ok(Errand::Forget(number.context("forget needs the number of a reminder")?))
            }
            "focus" => {
                let (first, rest) = split(&words);
                if matches!(first, "end" | "off" | "stop") && rest.is_empty() {
                    return Ok(Errand::EndFocus);
                }
                let (minutes, on) = match read_span(without(&words, &["for"])) {
                    Some((seconds, on)) => (seconds.div_euclid(60), on),
                    None => (i64::from(FOCUS), words.as_str()),
                };
                let minutes = u32::try_from(minutes).ok();
                let minutes = minutes.filter(|minutes| (1..=MAX_FOCUS).contains(minutes));
                let minutes =
                    minutes.with_context(|| format!("focus lasts 1 to {MAX_FOCUS} minutes"))?;
                Ok(Errand::Focus { minutes, on: clean(without(on, &["on"]), MAX_WORDS) })
            }
            _ => bail!("\"{verb}\" is nothing I can do"),
        }
    }

    /// "Remind me in 20 minutes to call Ram": plain enough to do it without asking the model.
    pub fn direct(question: &str, now: i64) -> Option<Errand> {
        let (head, words) = question.trim().split_at_checked("remind me ".len())?;
        let words = words.trim_end_matches(['.', '!']);
        let plain = head.eq_ignore_ascii_case("remind me ") && !words.contains('\n');
        plain.then(|| Errand::parse("remind", words, now).ok())?
    }
}

/// The first word, and the rest.
fn split(text: &str) -> (&str, &str) {
    let text = text.trim();
    text.split_once(' ').map_or((text, ""), |(first, rest)| (first, rest.trim_start()))
}

/// Skips a first word that only leads over: "in 20m to call Ram".
fn without<'a>(text: &'a str, words: &[&str]) -> &'a str {
    let (first, rest) = split(text);
    if words.contains(&first) && !rest.is_empty() { rest } else { text }
}

/// Seconds in a unit of time.
fn unit(name: &str) -> Option<i64> {
    Some(match name.to_ascii_lowercase().as_str() {
        "s" | "sec" | "secs" | "second" | "seconds" => 1,
        "m" | "min" | "mins" | "minute" | "minutes" => 60,
        "h" | "hr" | "hrs" | "hour" | "hours" => 3600,
        "d" | "day" | "days" => 24 * 3600,
        _ => return None,
    })
}

/// Seconds in "20", "20m", "20 minutes", "1h30m" or "2 hours", and what follows. A bare number is
/// minutes.
fn read_span(words: &str) -> Option<(i64, &str)> {
    let (first, rest) = split(words);
    if let Ok(number) = first.parse::<u32>() {
        let (next, after) = split(rest);
        let (unit, rest) = unit(next).map_or((60, rest), |unit| (unit, after));
        return Some((i64::from(number) * unit, rest));
    }
    let (mut sum, mut number) = (0_i64, None::<i64>);
    for c in first.chars() {
        if let Some(digit) = c.to_digit(10) {
            let so_far = number.unwrap_or(0).checked_mul(10)?;
            number = Some(so_far.checked_add(i64::from(digit))?);
        } else {
            let unit = unit(c.encode_utf8(&mut [0; 4]))?;
            sum = sum.checked_add(number.take()?.checked_mul(unit)?)?;
        }
    }
    // The "30" in "1h30".
    let sum = sum.checked_add(number.unwrap_or(0).checked_mul(60)?)?;
    (!first.is_empty()).then_some((sum, rest))
}

/// The hour and minute in "9:05", "21:30", "3pm" or "3:30 pm", and what follows.
fn read_hour(words: &str) -> Option<((u32, u32), &str)> {
    let (first, mut rest) = split(words);
    let first = first.to_ascii_lowercase();
    let half = |word: &str| match word {
        "am" | "a.m." => Some(0),
        "pm" | "p.m." => Some(12),
        _ => None,
    };
    let digits = first.trim_end_matches(|c: char| !c.is_ascii_digit());
    let mut later = half(&first[digits.len()..]);
    if later.is_none() {
        if digits.len() < first.len() {
            return None;
        }
        let (next, after) = split(rest);
        later = half(&next.to_ascii_lowercase());
        if later.is_some() {
            rest = after;
        }
    }
    let (hour, minute) = match digits.split_once(':') {
        Some((hour, minute)) if minute.len() == 2 => (hour, minute),
        // "3" alone could be anything.
        None if later.is_some() => (digits, "00"),
        _ => return None,
    };
    let good = |part: &str| part.len() <= 2 && part.bytes().all(|byte| byte.is_ascii_digit());
    if !good(hour) || !good(minute) {
        return None;
    }
    let (hour, minute): (u32, u32) = (hour.parse().ok()?, minute.parse().ok()?);
    let hour = match later {
        Some(later) => (1..=12).contains(&hour).then_some(hour % 12 + later)?,
        None => hour,
    };
    (hour < 24 && minute < 60).then_some(((hour, minute), rest))
}

/// "2027-01-04".
fn read_date(word: &str) -> Option<(i32, u32, u32)> {
    let mut parts = word.split('-');
    let (year, month, day) = (parts.next()?, parts.next()?, parts.next()?);
    (year.len() == 4 && parts.next().is_none())
        .then(|| Some((year.parse().ok()?, month.parse().ok()?, day.parse().ok()?)))?
}

/// When, and what is left of the text.
fn read_time(words: &str, now: i64) -> Result<(i64, &str)> {
    let how = "say when first: 20m, 1h30m, 15:30, 3pm, tomorrow 9:00 or 2027-01-04 9:00";
    let hour = without(words, &["at"]);
    // "At 3" doesn't mean in three minutes.
    let at = hour.len() < words.len();
    if let Some(((hour, minute), rest)) = read_hour(hour) {
        return Ok((clock::next(hour, minute, now).context(how)?, rest));
    }
    if let Some((span, rest)) = read_span(without(words, &["in"])).filter(|_| !at) {
        return Ok((now.checked_add(span).context(how)?, rest));
    }
    let (first, rest) = split(words);
    let ((hour, minute), text) = read_hour(without(rest, &["at"])).context(how)?;
    if first.eq_ignore_ascii_case("tomorrow") {
        return Ok((clock::in_days(1, hour, minute, now).context(how)?, text));
    }
    let (year, month, day) = read_date(first).context(how)?;
    let time = clock::moment(year, month, day, hour, minute);
    Ok((time.with_context(|| format!("there is no {first}"))?, text))
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Reminder {
    pub number: u32,
    at: i64,
    text: String,
}

impl Reminder {
    /// "15:30 call Ram".
    pub fn tell(&self, now: i64) -> String {
        format!("{} {}", clock::tell(self.at, now), self.text)
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Focus {
    until: i64,
    minutes: u32,
    on: String,
}

impl Focus {
    /// Seconds left.
    pub fn left(&self, now: i64) -> f64 {
        (self.until - now).max(0) as f64
    }

    /// "Focus on the report: 12 minutes left".
    pub fn tell(&self, now: i64) -> String {
        let on = if self.on.is_empty() { String::new() } else { format!(" on {}", self.on) };
        format!("Focus{on}: {} left", clock::span(self.left(now)))
    }
}

/// What the file holds.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
struct Kept {
    /// The number of the newest reminder there ever was: none is used twice.
    last: u32,
    /// The next one first.
    reminders: Vec<Reminder>,
    focus: Option<Focus>,
}

/// All she has been asked to do and hasn't done yet.
#[derive(Debug, Default)]
pub struct Errands {
    /// None: she forgets them when she ends.
    file: Option<PathBuf>,
    kept: Kept,
    /// Reminders that are due and were passed on, but that the user hasn't seen yet. They stay in the
    /// file, so that she tells them again if she is closed before.
    told: Vec<u32>,
}

/// The key of its note.
pub fn key(reminder: u32) -> String {
    format!("reminder:{reminder}")
}

fn usual_file() -> Option<PathBuf> {
    xdg_dir("XDG_STATE_HOME", ".local/state").map(|dir| dir.join("sidekick/errands.json"))
}

impl Errands {
    /// Those in the user's file. Only one Sidekick at a time may have it.
    pub fn usual() -> Errands {
        usual_file().map(Errands::open).unwrap_or_default()
    }

    fn open(file: PathBuf) -> Errands {
        let kept = match fs::read(&file) {
            Ok(text) => serde_json::from_slice(&text).unwrap_or_else(|error| {
                // Better not to write over what may still be saved by hand.
                let aside = file.with_extension("broken");
                eprintln!("sidekick: {} can't be read: {error}", file.display());
                let _ = fs::rename(&file, aside);
                Kept::default()
            }),
            Err(_) => Kept::default(),
        };
        Errands { file: Some(file), kept, told: Vec::new() }
    }

    pub fn reminders(&self) -> &[Reminder] {
        &self.kept.reminders
    }

    pub fn focus(&self) -> Option<&Focus> {
        self.kept.focus.as_ref()
    }

    /// Does it, and says what was done, in words for the user.
    pub fn run(&mut self, errand: Errand, now: i64) -> Result<String> {
        let mut kept = self.kept.clone();
        let done = match errand {
            Errand::Remind { at, text } => {
                ensure!(
                    kept.reminders.len() < MAX_REMINDERS,
                    "I can't keep more than {MAX_REMINDERS} reminders"
                );
                kept.last = kept.last.wrapping_add(1).max(1);
                let reminder = Reminder { number: kept.last, at, text };
                let done = format!("Reminder: {}", reminder.tell(now));
                let place = kept.reminders.partition_point(|other| other.at <= at);
                kept.reminders.insert(place, reminder);
                done
            }
            Errand::Forget(number) => {
                let place = kept.reminders.iter().position(|old| old.number == number);
                let place = place.with_context(|| format!("there is no reminder {number}"))?;
                format!("Reminder taken back: {}", kept.reminders.remove(place).text)
            }
            Errand::Focus { minutes, on } => {
                let until = now + i64::from(minutes) * 60;
                let about = if on.is_empty() { String::new() } else { format!(": {on}") };
                kept.focus = Some(Focus { until, minutes, on });
                format!("Focus until {}{about}", clock::tell(until, now))
            }
            Errand::EndFocus => {
                ensure!(kept.focus.take().is_some(), "there is no focus session to end");
                "Focus ended".into()
            }
        };
        self.keep(kept)?;
        Ok(done)
    }

    /// What is due now, as notes to tell. Each comes once.
    pub fn due(&mut self, now: i64) -> Vec<Note> {
        let mut notes = Vec::new();
        if let Some(focus) = self.kept.focus.take_if(|focus| focus.until <= now) {
            let on = if focus.on.is_empty() { String::new() } else { format!(" on {}", focus.on) };
            let time = clock::span(f64::from(focus.minutes) * 60.0);
            notes.push(Note {
                text: format!("{time}{on}: done! Take a short break."),
                from: Some("Focus".into()),
                key: Some("focus".into()),
                mood: Mood::Glad,
                // Before what was held until now.
                rank: Rank::Wanted,
                ..Note::default()
            });
            if let Err(error) = self.keep(self.kept.clone()) {
                eprintln!("sidekick: {error:#}");
            }
        }
        for Reminder { number, at, text } in &self.kept.reminders {
            if *at > now || self.told.contains(number) {
                continue;
            }
            self.told.push(*number);
            let late = now - at > LATE;
            let was =
                if late { format!(" (for {})", clock::tell(*at, now)) } else { String::new() };
            notes.push(Note {
                text: format!("{text}{was}"),
                from: Some("Reminder".into()),
                key: Some(key(*number)),
                // It stays until the user has seen it.
                seconds: Some(0.0),
                rank: Rank::Wanted,
                ..Note::default()
            });
        }
        notes
    }

    /// The user clicked the note with this key away. If it was a reminder, that one is done with.
    pub fn seen(&mut self, note: &str) {
        let Some(number) = self.told.iter().copied().find(|number| key(*number) == note) else {
            return;
        };
        self.told.retain(|told| *told != number);
        let mut kept = self.kept.clone();
        kept.reminders.retain(|reminder| reminder.number != number);
        if let Err(error) = self.keep(kept.clone()) {
            eprintln!("sidekick: {error:#}");
            self.kept = kept;
        }
    }

    fn upcoming(&self) -> impl Iterator<Item = &Reminder> {
        self.kept.reminders.iter().filter(|one| !self.told.contains(&one.number))
    }

    /// When something is due next.
    pub fn next(&self) -> Option<i64> {
        let focus = self.kept.focus.as_ref().map(|focus| focus.until);
        self.upcoming().next().map(|next| next.at).into_iter().chain(focus).min()
    }

    /// For the user: what is going on, a line each.
    pub fn tell(&self, now: i64) -> Vec<String> {
        let mut lines: Vec<String> =
            self.focus().map(|focus| focus.tell(now)).into_iter().collect();
        let mut upcoming = self.upcoming();
        if let Some(next) = upcoming.next() {
            let more = match upcoming.count() {
                0 => String::new(),
                more => format!(", and {more} more"),
            };
            lines.push(format!("Next: {}{more}", next.tell(now)));
        }
        lines
    }

    fn keep(&mut self, kept: Kept) -> Result<()> {
        if let Some(file) = &self.file {
            write(file, &kept).context("I can't write that down")?;
        }
        self.kept = kept;
        Ok(())
    }
}

/// Would that lead to nothing? Said before a command is sent, for she gives no answer to that.
pub fn check(errand: &Errand) -> Result<()> {
    let errands = Errands::usual();
    match errand {
        Errand::Forget(number) => {
            let known = errands.reminders().iter().any(|one| one.number == *number);
            ensure!(known, "there is no reminder {number}; `sidekick reminders` lists them");
        }
        Errand::EndFocus => ensure!(errands.focus().is_some(), "there is no focus session to end"),
        Errand::Remind { .. } | Errand::Focus { .. } => {}
    }
    Ok(())
}

/// What a command line sees of them, without asking her.
pub fn list(now: i64) -> String {
    let errands = Errands::usual();
    let mut lines: Vec<String> = errands.focus().map(|focus| focus.tell(now)).into_iter().collect();
    lines.extend(
        errands.reminders().iter().map(|one| format!("{:>3}  {}", one.number, one.tell(now))),
    );
    if lines.is_empty() { "nothing to remember".into() } else { lines.join("\n") }
}

fn write(file: &Path, kept: &Kept) -> Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let dir = file.parent().context("no folder")?;
    fs::create_dir_all(dir).with_context(|| format!("cannot make {}", dir.display()))?;
    // Never leave half a file behind, and let nobody else read it.
    let new = file.with_extension("new");
    let _ = fs::remove_file(&new);
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&new)
        .and_then(|mut to| to.write_all(&serde_json::to_vec(kept)?))
        .and_then(|()| fs::rename(&new, file))
        .with_context(|| format!("cannot write {}", file.display()))
}

/// Lines in her answers that are orders to herself begin with this.
const SIGN: char = '@';

/// Takes her orders to herself out of an answer while it is still coming.
///
/// The model writes them as lines of their own, such as "@remind 20m call Ram". What may become one is
/// held back until its line ends.
#[derive(Debug, Default)]
pub struct Sieve {
    line: String,
    /// This line is none: pass it on as it comes.
    plain: bool,
}

/// What comes out of it.
#[derive(Clone, Debug, PartialEq)]
pub enum Sifted {
    Text(String),
    /// The verb and the rest of the line.
    Order(String, String),
}

impl Sieve {
    pub fn push(&mut self, piece: &str) -> Vec<Sifted> {
        let mut out = Vec::new();
        for part in piece.split_inclusive('\n') {
            let ends = part.ends_with('\n');
            if self.plain {
                say(&mut out, part);
            } else {
                self.line.push_str(part);
                if ends {
                    self.end_line(&mut out);
                } else if !may_be_order(&self.line) {
                    say(&mut out, &std::mem::take(&mut self.line));
                    self.plain = true;
                }
            }
            if ends {
                self.plain = false;
            }
        }
        out
    }

    /// The answer is complete.
    pub fn finish(&mut self) -> Vec<Sifted> {
        let mut out = Vec::new();
        self.end_line(&mut out);
        self.plain = false;
        out
    }

    fn end_line(&mut self, out: &mut Vec<Sifted>) {
        let line = std::mem::take(&mut self.line);
        match read_order(&line) {
            Some((verb, words)) => out.push(Sifted::Order(verb, words)),
            None => say(out, &line),
        }
    }
}

fn say(out: &mut Vec<Sifted>, text: &str) {
    match out.last_mut() {
        _ if text.is_empty() => {}
        Some(Sifted::Text(before)) => before.push_str(text),
        _ => out.push(Sifted::Text(text.to_owned())),
    }
}

/// Models like to dress up what they write.
fn bare(line: &str) -> &str {
    line.trim_matches(|c: char| c.is_whitespace() || matches!(c, '`' | '*' | '-'))
}

fn read_order(line: &str) -> Option<(String, String)> {
    let (verb, words) = split(bare(line).strip_prefix(SIGN)?);
    let verb = verb.to_ascii_lowercase();
    Errand::VERBS.contains(&verb.as_str()).then(|| (verb, words.to_owned()))
}

/// Could this beginning of a line still become an order?
fn may_be_order(line: &str) -> bool {
    let line = line.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '`' | '*' | '-'));
    let Some(rest) = line.strip_prefix(SIGN) else { return line.is_empty() };
    let (verb, known) = match rest.split_once(' ') {
        Some((verb, _)) => (verb, true),
        None => (rest, false),
    };
    let verb = verb.to_ascii_lowercase();
    Errand::VERBS.iter().any(|one| if known { *one == verb } else { one.starts_with(&verb) })
}

#[cfg(test)]
#[path = "errands_tests.rs"]
mod tests;
