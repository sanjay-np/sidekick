//! Which letters belong to which language: to choose how a text is spoken, and to notice when the
//! listening model takes a language for another one.

use anyhow::Result;

use super::worker::Listen;

/// Fewer right letters than this, and she listens again.
const ENOUGH: f64 = 0.9;
/// And with fewer than this at best, it is no answer.
const SENSE: f64 = 0.6;
/// Played so much faster, the model often gets it right. Measured with 163 short recordings in Nepali
/// and Hindi: 30 came out in wrong letters at first, 9 after these three.
const SPEEDS: [f64; 3] = [0.95, 1.2, 0.8];

type Letters = fn(char) -> bool;

fn latin(c: char) -> bool {
    matches!(c, 'a'..='z' | 'A'..='Z' | '\u{c0}'..='\u{24f}' | '\u{1e00}'..='\u{1eff}')
}

fn devanagari(c: char) -> bool {
    matches!(c, '\u{900}'..='\u{97f}')
}

/// The letters a language is written with. None: Latin ones.
fn own_letters(language: &str) -> Option<Letters> {
    Some(match language {
        "hi" | "ne" => devanagari,
        "ar" => |c| matches!(c, '\u{600}'..='\u{6ff}' | '\u{750}'..='\u{77f}'),
        "bg" | "ru" | "uk" => |c| matches!(c, '\u{400}'..='\u{52f}'),
        "el" => |c| matches!(c, '\u{370}'..='\u{3ff}' | '\u{1f00}'..='\u{1fff}'),
        "ja" => |c| matches!(c, '\u{3005}' | '\u{3040}'..='\u{30ff}' | '\u{4e00}'..='\u{9fff}'),
        "ko" => |c| matches!(c, '\u{1100}'..='\u{11ff}' | '\u{ac00}'..='\u{d7af}'),
        _ => return None,
    })
}

fn count(text: &str, letters: Letters) -> usize {
    // Not the marks between letters: not all of them count as alphabetic.
    text.chars().filter(|c| c.is_alphabetic() && letters(*c)).count()
}

/// The language to read this text in, when `usual` is set: she may be answered in another one. The
/// model doesn't know Nepali, but it reads its letters as Hindi.
pub fn spoken(text: &str, usual: &'static str) -> &'static str {
    let foreign = count(text, latin);
    match own_letters(usual) {
        _ if count(text, devanagari) > foreign => "hi",
        Some(letters) if foreign > count(text, letters) => "en",
        _ if usual == "ne" => "hi",
        _ => usual,
    }
}

/// How much of a text is written in the letters of this language, from 0 to 1. English words are
/// good in any language, but not letters of both kinds mixed.
fn fits(text: &str, language: &str) -> f64 {
    let all = count(text, char::is_alphabetic).max(1);
    let own = own_letters(language).map_or(0, |letters| count(text, letters));
    own.max(count(text, latin)) as f64 / all as f64
}

/// Listens with a model that finds out the language by itself, and sometimes gets it wrong: a short
/// Hindi question may come out in Arabic letters. Then it hears the same sound again, a little
/// faster or slower.
pub struct Careful<L> {
    pub listener: L,
    pub language: &'static str,
}

impl<L: Listen> Listen for Careful<L> {
    fn words(&mut self, samples: &[f32]) -> Result<String> {
        let mut best = self.listener.words(samples)?;
        if best.trim().is_empty() {
            return Ok(best);
        }
        let mut good = fits(&best, self.language);
        for speed in SPEEDS {
            if good >= ENOUGH {
                break;
            }
            let again = self.listener.words(&faster(samples, speed))?;
            let better = fits(&again, self.language);
            if better > good {
                (best, good) = (again, better);
            }
        }
        Ok(if good >= SENSE { best } else { String::new() })
    }
}

/// The same sound, played faster, or slower below 1.
fn faster(samples: &[f32], speed: f64) -> Vec<f32> {
    let count = (samples.len().saturating_sub(1) as f64 / speed) as usize;
    let at = |index: usize| {
        let place = index as f64 * speed;
        let (before, between) = (place as usize, place.fract() as f32);
        samples[before] * (1.0 - between) + samples[before + 1] * between
    };
    (0..count).map(at).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_choose_the_language() {
        assert_eq!(spoken("Hello, 5 friends", "en"), "en");
        assert_eq!(spoken("नमस्ते, OK?", "en"), "hi");
        assert_eq!(spoken("123", "en"), "en");
        assert_eq!(spoken("नमस्ते", "ne"), "hi");
        assert_eq!(spoken("123", "ne"), "hi");
        assert_eq!(spoken("Hello", "ne"), "en");
        assert_eq!(spoken("¿Qué tal?", "es"), "es");
        assert_eq!(spoken("元気ですか、OK?", "ja"), "ja");
        assert_eq!(spoken("It says 元気.", "ja"), "en");
    }

    #[test]
    fn mixed_letters_do_not_fit() {
        assert_eq!(fits("आज मौसम कस्तो छ", "ne"), 1.0);
        assert_eq!(fits("open the door", "ne"), 1.0);
        assert!(fits("نمستے आज مौسم کسچ", "ne") < 0.6);
        assert!(fits("kriसmaस iसाi धरमकसावे", "ne") < 0.9);
        assert_eq!(fits("ça va très bien", "fr"), 1.0);
        assert_eq!(fits("મિલેન", "es"), 0.0);
        assert_eq!(fits("12", "ja"), 0.0);
    }

    /// Hears these one after the other.
    struct Hears(Vec<&'static str>, usize);

    impl Listen for Hears {
        fn words(&mut self, _: &[f32]) -> Result<String> {
            self.1 += 1;
            Ok(self.0.remove(0).to_owned())
        }
    }

    #[test]
    fn she_listens_again_when_the_letters_are_wrong() {
        let hear = |answers: &[&'static str]| {
            let mut careful = Careful { listener: Hears(answers.to_vec(), 0), language: "ne" };
            let words = careful.words(&[0.0; 100]).unwrap();
            (words, careful.listener.1)
        };
        assert_eq!(hear(&["आज"]), ("आज".into(), 1));
        assert_eq!(hear(&[""]), (String::new(), 1));
        assert_eq!(hear(&["اج", "आج", "आज"]), ("आज".into(), 3));
        // Not perfect, but the best there is.
        assert_eq!(hear(&["اज", "आजकलآ", "اج", "اज"]), ("आजकलآ".into(), 4));
        assert_eq!(hear(&["اج", "اج", "اज", "اج"]), (String::new(), 4));
    }

    #[test]
    fn faster_is_shorter() {
        let sound: Vec<f32> = (0..1000).map(|at| at as f32).collect();
        let fast = faster(&sound, 1.1);
        assert_eq!(fast.len(), 908);
        assert!((fast[100] - 110.0).abs() < 0.01);
        assert_eq!(faster(&sound, 0.9).len(), 1110);
        assert!(faster(&[], 1.1).is_empty() && faster(&[1.0], 0.9).is_empty());
    }
}
