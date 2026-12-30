//! Cuts text that comes in pieces into sentences that can be read aloud.

/// The longest sentence, in characters. A longer one is cut at a space.
const MAX: usize = 200;

/// They belong to a name or a number: the sentence goes on after their full stop.
const NEVER_LAST: [&str; 24] = [
    "mr", "mrs", "ms", "dr", "prof", "st", "mt", "jr", "sr", "gen", "col", "lt", "sgt", "capt",
    "rev", "hon", "vs", "approx", "ca", "cf", "e.g", "i.e", "al", "incl",
];
/// The same, but only before a number.
const BEFORE_NUMBERS: [&str; 21] = [
    "no", "nos", "nr", "p", "pp", "fig", "vol", "ch", "sec", "jan", "feb", "mar", "apr", "jun",
    "jul", "aug", "sep", "sept", "oct", "nov", "dec",
];
const FACES: [&str; 16] = [
    ":)", ":-)", ";)", ";-)", ":(", ":-(", ":D", ":-D", ":P", ":p", ":3", "^^", "^_^", "xD", "XD",
    "<3",
];

/// What came and isn't a whole sentence yet.
#[derive(Debug, Default)]
pub struct Sentences {
    rest: Vec<char>,
}

impl Sentences {
    /// Adds a piece. Returns the sentences that are whole now, ready to be read aloud.
    pub fn push(&mut self, piece: &str) -> Vec<String> {
        self.rest.extend(piece.chars());
        let mut whole = Vec::new();
        while let Some(end) = end(&self.rest) {
            let sentence: String = self.rest.drain(..end).collect();
            whole.extend(speakable(&sentence));
        }
        whole
    }

    /// Nothing more comes: what is left is the last sentence.
    pub fn finish(&mut self) -> Option<String> {
        speakable(&std::mem::take(&mut self.rest).into_iter().collect::<String>())
    }
}

/// How many characters the first sentence has, or None if more has to come to know that.
fn end(text: &[char]) -> Option<usize> {
    match stop(text) {
        Some(end) if end <= MAX => Some(end),
        _ if text.len() > MAX => cut(text),
        _ => None,
    }
}

/// Where the first sentence stops.
fn stop(text: &[char]) -> Option<usize> {
    let skip = |mut at: usize, what: &dyn Fn(char) -> bool| {
        while text.get(at).is_some_and(|c| what(*c)) {
            at += 1;
        }
        at
    };
    let mut at = 0;
    while let Some(&c) = text.get(at) {
        let start = at;
        at += 1;
        match c {
            '\n' => return Some(at),
            // Nothing else ends with these, and often no space follows.
            '।' | '॥' | '。' | '！' | '？' | '؟' => return Some(skip(at, &closes)),
            '.' | '!' | '?' | '…' => {
                let marks = skip(at, &|c| matches!(c, '.' | '!' | '?' | '…'));
                at = skip(marks, &closes);
                // The next character tells more: this may be the middle of "3.5" or of an address.
                let next = *text.get(at)?;
                if !next.is_whitespace() {
                    continue;
                }
                if text[start..marks].iter().any(|c| matches!(c, '!' | '?')) {
                    return Some(at);
                }
                let after = skip(at, &|c| c.is_whitespace() && c != '\n');
                let next = *text.get(after)?;
                let goes_on = next.is_lowercase()
                    || (marks == start + 1 && c == '.' && is_short(&text[..start], next));
                if next == '\n' || !goes_on {
                    return Some(at);
                }
            }
            _ => {}
        }
    }
    None
}

fn closes(c: char) -> bool {
    matches!(c, '"' | '\'' | '”' | '’' | '»' | ')' | ']' | '}' | '*' | '_' | '`')
}

/// Does the full stop after `text` belong to an abbreviation or a number in a list?
fn is_short(text: &[char], next: char) -> bool {
    let start = text.iter().rposition(|c| c.is_whitespace()).map_or(0, |space| space + 1);
    let word: String = text[start..].iter().collect();
    let word = word.trim_start_matches(|c: char| !c.is_alphanumeric());
    if word.is_empty() {
        return false;
    }
    if word.chars().all(|c| c.is_ascii_digit()) {
        return text[..start].iter().all(|c| c.is_whitespace());
    }
    // "J. R. Smith", "the U.S. Army". But "So do I." is a sentence.
    let letters = || word.split('.').all(|part| part.chars().count() == 1);
    if letters() && word.chars().all(|c| c == '.' || c.is_uppercase()) && word != "I" {
        return true;
    }
    let word = word.to_lowercase();
    NEVER_LAST.contains(&word.as_str())
        || (next.is_ascii_digit() && BEFORE_NUMBERS.contains(&word.as_str()))
}

/// Where to cut a sentence that is too long: after a comma or the like, or at a space.
fn cut(text: &[char]) -> Option<usize> {
    let spaces = || (1..=MAX).rev().filter(|at| text[*at].is_whitespace());
    let pause = |at: &usize| *at > MAX / 2 && matches!(text[at - 1], ',' | ';' | ':' | '–' | '—');
    if let Some(at) = spaces().find(pause).or_else(|| spaces().next()) {
        return Some(at);
    }
    // An address is worth waiting for: only its end is missing.
    let begin = text.iter().position(|c| !c.is_whitespace())?;
    let start: String = text[begin..].iter().take(12).collect();
    if is_address(&start) {
        text[begin..].iter().position(|c| c.is_whitespace()).map(|end| begin + end)
    } else {
        Some(MAX)
    }
}

fn is_address(word: &str) -> bool {
    let word = word.trim_start_matches(['(', '<', '[', '"', '\'', '*']);
    ["http://", "https://", "www."].iter().any(|start| word.starts_with(start))
}

/// The sentence without what can't be read aloud. None if nothing is left.
fn speakable(sentence: &str) -> Option<String> {
    let mut text = sentence.trim();
    // The beginning or the end of a block of code.
    if text.starts_with("```") || text.starts_with("~~~") {
        return None;
    }
    // Marks of headings, lists and quotations.
    while let Some((mark, rest)) = text.split_once(' ')
        && (matches!(mark, "-" | "*" | "+" | "•" | "–" | ">")
            || (!mark.is_empty() && mark.chars().all(|c| c == '#')))
    {
        text = rest.trim_start();
    }
    let text = without_links(text);
    let words = text.split_whitespace().filter(|word| !FACES.contains(word)).map(|word| {
        if !is_address(word) {
            return word.to_owned();
        }
        let open = word.len() - word.trim_start_matches(['(', '"', '\'']).len();
        let close = word.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', '"', '\'']).len();
        format!("{}a link{}", &word[..open], &word[close..])
    });
    let text: Vec<char> = words.collect::<Vec<_>>().join(" ").chars().collect();

    let mut said = String::new();
    let mut picture = false;
    for (at, &c) in text.iter().enumerate() {
        // Joins two pictures, but also letters in some scripts.
        let part = picture && matches!(c, '\u{200d}' | '\u{fe0f}');
        picture = part || is_picture(c);
        if picture || matches!(c, '`' | '\u{fe0e}' | '\u{fe0f}') {
            continue;
        }
        match c {
            '*' => {
                let near = |mut side: Box<dyn Iterator<Item = &char> + '_>| {
                    side.find(|c| **c != ' ').is_some_and(char::is_ascii_digit)
                };
                let (before, after) = (text[..at].iter().rev(), text[at + 1..].iter());
                if near(Box::new(before)) && near(Box::new(after)) {
                    said.push_str(" times ");
                }
            }
            '_' | '|' | '~' => said.push(' '),
            _ if c.is_control() => {}
            _ => said.push(c),
        }
    }
    let mut text = String::new();
    for word in said.split_whitespace() {
        // Whatever stood before this mark is gone.
        let alone = word.chars().all(|c| matches!(c, '.' | ',' | '!' | '?' | ';' | ':'));
        if !text.is_empty() && !alone {
            text.push(' ');
        }
        text.push_str(word);
    }
    text.chars().any(char::is_alphanumeric).then_some(text)
}

/// `[text](address)` becomes `text`.
fn without_links(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('[') {
        let link = rest[start..].split_once("](").and_then(|(words, after)| {
            let (_, after) = after.split_once(')')?;
            (!words[1..].contains(['[', ']'])).then_some((&words[1..], after))
        });
        let Some((words, after)) = link else {
            out.push_str(&rest[..=start]);
            rest = &rest[start + 1..];
            continue;
        };
        // An exclamation mark right before it makes it a picture.
        let before = &rest[..start];
        out.push_str(before.strip_suffix('!').unwrap_or(before));
        out.push_str(words);
        rest = after;
    }
    out + rest
}

/// Emoji, arrows, stars and the like.
fn is_picture(c: char) -> bool {
    matches!(u32::from(c),
        0x2190..=0x21ff | 0x2300..=0x23ff | 0x25a0..=0x27bf | 0x2900..=0x297f | 0x2b00..=0x2bff
        | 0x20e3 | 0x1f000..=0x1faff | 0xe0020..=0xe007f)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sentences of a text that comes in one piece.
    fn split(text: &str) -> Vec<String> {
        let mut sentences = Sentences::default();
        let mut all = sentences.push(text);
        all.extend(sentences.finish());
        assert_eq!(sentences.finish(), None);
        all
    }

    #[test]
    fn sentences_end_at_their_marks() {
        let text = "Hi! How are you?  I'm fine. \"Really?\" Yes (really.) Good… Bye";
        let all = ["Hi!", "How are you?", "I'm fine.", "\"Really?\"", "Yes (really.)", "Good…"];
        assert_eq!(split(text), [&all[..], &["Bye"]].concat());
        assert_eq!(
            split("What?! No way!!! Wait... what? Well... Okay."),
            ["What?!", "No way!!!", "Wait... what?", "Well...", "Okay."]
        );
        assert_eq!(split("One\nTwo\n\n- three\n"), ["One", "Two", "three"]);
        assert_eq!(split("so do I. Then we go."), ["so do I.", "Then we go."]);
        assert!(split("").is_empty() && split(" \n . \n ").is_empty());
    }

    #[test]
    fn it_does_not_matter_how_the_text_is_cut() {
        let text = "Hello, Dr. Who! Pi is 3.14, i.e. about 3. See https://a.b/c?d. Fine?! \
                    नमस्ते। कस्तो छ? The end";
        let whole = split(text);
        assert_eq!(whole.len(), 7, "{whole:?}");
        let chars: Vec<char> = text.chars().collect();
        for size in 1..12 {
            let mut sentences = Sentences::default();
            let pieces = chars.chunks(size).map(|piece| piece.iter().collect::<String>());
            let mut all: Vec<String> = pieces.flat_map(|piece| sentences.push(&piece)).collect();
            all.extend(sentences.finish());
            assert_eq!(all, whole, "{size}");
        }
    }

    #[test]
    fn a_sentence_comes_as_soon_as_it_is_sure() {
        let mut sentences = Sentences::default();
        assert!(sentences.push("Yes").is_empty());
        assert!(sentences.push("!").is_empty());
        assert_eq!(sentences.push(" "), ["Yes!"]);
        assert!(sentences.push("It costs 3.").is_empty());
        assert!(sentences.push("50 or so. ").is_empty());
        assert_eq!(sentences.push("O"), ["It costs 3.50 or so."]);
        assert_eq!(sentences.push("K।"), ["OK।"]);
        assert_eq!(sentences.finish(), None);
    }

    #[test]
    fn abbreviations_and_numbers_do_not_end_a_sentence() {
        for text in [
            "Ask Dr. Smith or Mrs. Jones.",
            "Use fruit, e.g. Apples, or cake, i.e. Sugar.",
            "It is 3.5 or .5 or 1,000.25 percent.",
            "The U.S. Army and J. R. R. Tolkien.",
            "Version 2.0.4 of main.rs is out.",
            "See No. 5 and Fig. 2 from Dec. 24.",
            "It was approx. 5 km vs. 7.",
            "1. Wash it.",
            "Milk, eggs etc. are there.",
        ] {
            assert_eq!(split(text), [text]);
        }
        assert_eq!(
            split("No. That was in 2024. Then it ended at 5 p.m. So what."),
            ["No.", "That was in 2024.", "Then it ended at 5 p.m.", "So what."]
        );
    }

    #[test]
    fn long_text_is_cut_at_a_space() {
        let text = "word ".repeat(100);
        let all = split(&text);
        assert_eq!(all.len(), 3);
        assert!(all[..2].iter().all(|part| (190..=MAX).contains(&part.chars().count())));
        assert_eq!(all.join(" "), text.trim());
        // At a comma, if there is one not too early.
        let text = format!("{}one, {}", "word ".repeat(30), "word ".repeat(30));
        assert!(split(&text)[0].ends_with("one,"));
        // Without any space it has to be anywhere, and a stop comes too late to help.
        let all = split(&format!("{}. A", "é".repeat(450)));
        assert_eq!(
            all.iter().map(|part| part.chars().count()).collect::<Vec<_>>(),
            [200, 200, 51, 1]
        );
        let all = split(&format!("Look: https://a.b/{} there.", "x/".repeat(400)));
        assert_eq!(all, ["Look:", "a link", "there."]);
    }

    #[test]
    fn dandas_end_sentences() {
        assert_eq!(split("كيف حالك؟ أنا بخير."), ["كيف حالك؟", "أنا بخير."]);
        assert_eq!(split("म ठीक छु। तिमी? राम्रो॥अनि"), ["म ठीक छु।", "तिमी?", "राम्रो॥", "अनि"]);
        // The joiner is a part of the word here.
        assert_eq!(split("गर्\u{200d}यो"), ["गर्\u{200d}यो"]);
    }

    #[test]
    fn what_cannot_be_read_is_left_out() {
        for (text, said) in [
            ("**Great** job 🎉!", "Great job!"),
            ("Run `cargo test` 👩\u{200d}💻 now ❤\u{fe0f}", "Run cargo test now"),
            ("See https://example.org/a_b?c=d.", "See a link."),
            ("It's here (www.example.org), okay?", "It's here (a link), okay?"),
            ("Read [the *book*](https://rust-lang.org) first", "Read the book first"),
            ("![A cat](cat.png) [sic] a[1] (b)", "A cat [sic] a[1] (b)"),
            ("## A title", "A title"),
            ("> - quoted item", "quoted item"),
            ("2 * 3*4 is 24", "2 times 3 times 4 is 24"),
            ("my_file_name and __bold__", "my file name and bold"),
            ("Hi :) there <3", "Hi there"),
            ("C# is not C++, 5 < 6 & 50 % #1", "C# is not C++, 5 < 6 & 50 % #1"),
            ("A\u{7}B\tC", "AB C"),
        ] {
            assert_eq!(split(text), [said], "{text}");
        }
        assert_eq!(split("```rust\nlet x = 1;\n```\nDone"), ["let x = 1;", "Done"]);
        assert!(split("🎉🎉 :) --- *** 👍🏽 1\u{fe0f}\u{20e3}").len() == 1);
        assert!(split("🎉 *** … ---").is_empty());
    }
}
