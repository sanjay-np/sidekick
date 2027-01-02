use super::*;

/// 2 January 2027, 12:10 here.
fn noon() -> i64 {
    clock::moment(2027, 1, 2, 12, 10).unwrap()
}

fn on(month: u32, day: u32, hour: u32, minute: u32) -> i64 {
    clock::moment(2027, month, day, hour, minute).unwrap()
}

fn remind(words: &str) -> Result<Errand> {
    Errand::parse("remind", words, noon())
}

fn focus(words: &str) -> Result<Errand> {
    Errand::parse("focus", words, noon())
}

fn reminder(at: i64, text: &str) -> Errand {
    Errand::Remind { at, text: text.into() }
}

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("sidekick-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        Dir(dir)
    }

    fn file(&self) -> PathBuf {
        self.0.join("deep/errands.json")
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn understands_when() {
    for (words, at) in [
        ("20m tea", noon() + 1200),
        ("20 tea", noon() + 1200),
        ("20 minutes tea", noon() + 1200),
        ("in 20 min to tea", noon() + 1200),
        ("1h30m tea", noon() + 5400),
        ("1h30 tea", noon() + 5400),
        ("45s tea", noon() + 45),
        ("in 2 hours to tea", noon() + 7200),
        ("3pm tea", on(1, 2, 15, 0)),
        ("at 3 pm to tea", on(1, 2, 15, 0)),
        ("at 3:30 PM tea", on(1, 2, 15, 30)),
        ("12am tea", on(1, 3, 0, 0)),
        ("tomorrow at 9am tea", on(1, 3, 9, 0)),
        ("2d tea", noon() + 2 * 24 * 3600),
        ("15:30 tea", on(1, 2, 15, 30)),
        ("at 15:30 tea", on(1, 2, 15, 30)),
        ("9:05 tea", on(1, 3, 9, 5)),
        ("tomorrow 15:30 tea", on(1, 3, 15, 30)),
        ("2027-03-04 9:00 tea", on(3, 4, 9, 0)),
    ] {
        assert_eq!(remind(words).unwrap(), reminder(at, "tea"), "{words}");
    }
    // Only what leads over goes, and only once.
    assert_eq!(remind("5m in bed by ten").unwrap(), reminder(noon() + 300, "in bed by ten"));
    assert_eq!(remind("5m two\nlines").unwrap(), reminder(noon() + 300, "two lines"));
}

#[test]
fn says_what_it_does_not_understand() {
    for words in [
        "",
        "tea",
        "20m",
        "soon tea",
        "25:00 tea",
        "9:5 tea",
        "at 3 to call Ram",
        "13pm tea",
        "0am tea",
        "tomorrow tea",
        "0m tea",
        "2027-01-01 9:00 tea",
        "2027-02-30 9:00 tea",
        "2029-01-01 9:00 tea",
        "400d tea",
        "99999999999999999999m tea",
        "9999999999999999h tea",
        "-5m tea",
    ] {
        assert!(remind(words).is_err(), "{words}");
    }
    for words in ["0", "241", "5h", "30s", "99999999999999999999999 x"] {
        // The last one is no number any more, so it is what the session is about.
        assert_eq!(focus(words).is_err(), !words.ends_with('x'), "{words}");
    }
    assert!(Errand::parse("forget", "tea", 0).is_err() && Errand::parse("run", "rm", 0).is_err());
}

#[test]
fn understands_focus() {
    let session = |minutes, on: &str| Errand::Focus { minutes, on: on.into() };
    for (words, errand) in [
        ("", session(25, "")),
        ("50", session(50, "")),
        ("50 the report", session(50, "the report")),
        ("50 minutes on the report", session(50, "the report")),
        ("for 1 hour on the report", session(60, "the report")),
        ("1h30m the report", session(90, "the report")),
        ("the report", session(25, "the report")),
        ("end", Errand::EndFocus),
        ("off", Errand::EndFocus),
        ("end of year report", session(25, "end of year report")),
    ] {
        assert_eq!(focus(words).unwrap(), errand, "{words}");
    }
    assert_eq!(Errand::parse("forget", "#3", 0).unwrap(), Errand::Forget(3));
}

#[test]
fn a_plain_wish_needs_no_model() {
    let direct = |question| Errand::direct(question, noon());
    let wish = Some(reminder(noon() + 1200, "call Ram"));
    assert_eq!(direct("Remind me in 20 minutes to call Ram."), wish);
    assert_eq!(direct(" remind me in 20 min to call Ram"), wish);
    for question in [
        "Remind me at 3 to call Ram",
        "Remind me to call Ram",
        "Remind me",
        "Can you remind me in 20 minutes to call Ram?",
        "Remind me in 20 minutes to call Ram\nand write a poem",
        "रिमाइन्ड मी इन",
        "",
    ] {
        assert_eq!(direct(question), None, "{question}");
    }
}

#[test]
fn tells_reminders_in_time_and_once() {
    let mut errands = Errands::default();
    assert_eq!(errands.next(), None);
    let now = noon();
    errands.run(reminder(now + 600, "second"), now).unwrap();
    let done = errands.run(reminder(now + 300, "first"), now).unwrap();
    assert_eq!(done, "Reminder: 12:15 first");
    errands.run(reminder(now + 900, "third"), now).unwrap();
    assert_eq!(errands.run(Errand::Forget(3), now).unwrap(), "Reminder taken back: third");
    assert!(errands.run(Errand::Forget(3), now).is_err());
    assert_eq!(errands.tell(now), ["Next: 12:15 first, and 1 more"]);
    assert_eq!(errands.next(), Some(now + 300));
    assert!(errands.due(now + 299).is_empty());
    let notes = errands.due(now + 300);
    assert_eq!(notes.len(), 1);
    let note = &notes[0];
    assert_eq!((note.text.as_str(), note.seconds), ("first", Some(0.0)));
    assert_eq!((note.rank, note.key.as_deref()), (Rank::Wanted, Some("reminder:2")));
    assert!(errands.due(now + 301).is_empty(), "only once");
    assert_eq!(errands.next(), Some(now + 600));
    // The computer slept.
    assert_eq!(errands.due(now + 6000)[0].text, "second (for 12:20)");
    assert_eq!(errands.next(), None);
    assert!(errands.tell(now + 6000).is_empty());
    errands.seen("battery");
    assert_eq!(errands.reminders().len(), 2);
    errands.seen("reminder:2");
    errands.seen("reminder:2");
    assert_eq!(errands.reminders().len(), 1);
}

#[test]
fn a_reminder_nobody_saw_outlasts_a_restart() {
    let dir = Dir::new("errands");
    let now = noon();
    let mut errands = Errands::open(dir.file());
    errands.run(reminder(now + 60, "call Ram"), now).unwrap();
    errands.run(Errand::Focus { minutes: 10, on: String::new() }, now).unwrap();
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(fs::metadata(dir.file()).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(errands.due(now + 60).len(), 1);

    let mut errands = Errands::open(dir.file());
    assert_eq!(errands.focus().unwrap().left(now + 60), 540.0);
    assert_eq!(errands.due(now + 61)[0].text, "call Ram");
    errands.seen("reminder:1");
    let mut errands = Errands::open(dir.file());
    assert!(errands.due(now + 62).is_empty());
    // No number is used twice: she may still be asked to forget an old one.
    errands.run(reminder(now + 90, "tea"), now).unwrap();
    assert_eq!(errands.reminders()[0].number, 2);
    // A session that ended while she was away ended all the same.
    let mut errands = Errands::open(dir.file());
    assert_eq!(errands.due(now + 9000)[0].text, "10 minutes: done! Take a short break.");
    assert!(Errands::open(dir.file()).focus().is_none());

    fs::write(dir.file(), "{ broken").unwrap();
    assert!(Errands::open(dir.file()).reminders().is_empty());
    assert_eq!(fs::read_to_string(dir.file().with_extension("broken")).unwrap(), "{ broken");
}

#[test]
fn a_focus_session() {
    let mut errands = Errands::default();
    let now = noon();
    assert!(errands.run(Errand::EndFocus, now).is_err());
    let session = focus("25 the report").unwrap();
    assert_eq!(errands.run(session.clone(), now).unwrap(), "Focus until 12:35: the report");
    assert_eq!(errands.tell(now + 780), ["Focus on the report: 12 minutes left"]);
    assert_eq!(errands.run(Errand::EndFocus, now).unwrap(), "Focus ended");
    assert!(errands.due(now + 9000).is_empty(), "no praise for that");
    errands.run(session, now).unwrap();
    let notes = errands.due(now + 1500);
    assert_eq!(notes[0].text, "25 minutes on the report: done! Take a short break.");
    assert_eq!((notes[0].mood, errands.focus()), (Mood::Glad, None));
}

#[test]
fn there_is_an_end_to_what_she_keeps() {
    let mut errands = Errands::default();
    for _ in 0..MAX_REMINDERS {
        errands.run(reminder(noon() + 60, "tea"), noon()).unwrap();
    }
    assert!(errands.run(reminder(noon() + 60, "tea"), noon()).is_err());
    let Ok(Errand::Remind { text, .. }) = remind(&format!("5m {}", "é".repeat(5000))) else {
        panic!()
    };
    assert_eq!(text.chars().count(), MAX_WORDS);
}

/// What comes out of an answer that comes in pieces of this size: the text, and the orders.
fn sift(answer: &str, size: usize) -> (String, Vec<String>) {
    let mut sieve = Sieve::default();
    let letters: Vec<char> = answer.chars().collect();
    let pieces = letters.chunks(size).map(|piece| piece.iter().collect::<String>());
    let mut out: Vec<Sifted> = pieces.flat_map(|piece| sieve.push(&piece)).collect();
    out.extend(sieve.finish());
    let (mut text, mut orders) = (String::new(), Vec::new());
    for one in out {
        match one {
            Sifted::Text(piece) => text += &piece,
            Sifted::Order(verb, words) => orders.push(format!("{verb}|{words}")),
        }
    }
    (text, orders)
}

#[test]
fn takes_orders_out_of_an_answer() {
    for (answer, text, orders) in [
        ("Sure!\n@remind 20m call Ram", "Sure!\n", &["remind|20m call Ram"][..]),
        ("@focus\n@forget 3\nDone.", "Done.", &["focus|", "forget|3"]),
        ("Ok.\n\n`@remind 15:30 tea`\n", "Ok.\n\n", &["remind|15:30 tea"]),
        ("- **@Focus 25 the report**\nGo!", "Go!", &["focus|25 the report"]),
        // None of these is one.
        ("Write to me@remind.org\n@reminder x\n@ home", "", &[]),
        ("@remindful\n  - one\n\n- two *three*\n@", "", &[]),
        ("Say @remind 5m x to me.", "", &[]),
    ] {
        for size in [1, 2, 3, 7, 1000] {
            let (got, found) = sift(answer, size);
            let want = if orders.is_empty() { answer } else { text };
            assert_eq!(
                (got.as_str(), found),
                (want, orders.iter().map(ToString::to_string).collect()),
                "{size}"
            );
        }
    }
}

#[test]
fn text_comes_through_without_waiting() {
    let mut sieve = Sieve::default();
    assert_eq!(sieve.push("Hel"), [Sifted::Text("Hel".into())]);
    assert_eq!(sieve.push("lo\n"), [Sifted::Text("lo\n".into())]);
    assert!(sieve.push("@rem").is_empty());
    assert_eq!(sieve.push("ember"), [Sifted::Text("@remember".into())]);
}
