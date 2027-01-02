//! Settings: the config file, read and never written, then the command line.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::desktop::Request;

pub const MIN_HEIGHT: f64 = 96.0;
pub const MAX_HEIGHT: f64 = 320.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Activity {
    Calm,
    #[default]
    Normal,
    Lively,
}

#[derive(Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
struct File {
    height: Option<f64>,
    activity: Option<Activity>,
    nap_after_seconds: Option<f64>,
    hide_minutes: Option<f64>,
    night: Option<String>,
    agent_after_seconds: Option<f64>,
    pack: Option<PathBuf>,
    font: Option<String>,
    music: Option<bool>,
    music_ignore: Vec<String>,
    attention_minutes: Option<f64>,
    break_minutes: Option<f64>,
    battery: Option<bool>,
    disk: Option<bool>,
    github: Option<bool>,
    chat: Option<bool>,
    chat_model: Option<String>,
    voice: Option<bool>,
    voice_name: Option<u8>,
    voice_pitch: Option<f64>,
    voice_replies: Option<Replies>,
    voice_language: Option<String>,
}

const KEYS: [&str; 22] = [
    "height",
    "activity",
    "nap_after_seconds",
    "hide_minutes",
    "night",
    "agent_after_seconds",
    "pack",
    "font",
    "music",
    "music_ignore",
    "attention_minutes",
    "break_minutes",
    "battery",
    "disk",
    "github",
    "chat",
    "chat_model",
    "voice",
    "voice_name",
    "voice_pitch",
    "voice_replies",
    "voice_language",
];

/// The languages she can listen to and speak: those of the speaking model, which reads Nepali as if
/// it were Hindi.
pub const LANGUAGES: [&str; 32] = [
    "en", "ar", "bg", "cs", "da", "de", "el", "es", "et", "fi", "fr", "hi", "hr", "hu", "id", "it",
    "ja", "ko", "lt", "lv", "ne", "nl", "pl", "pt", "ro", "ru", "sk", "sl", "sv", "tr", "uk", "vi",
];

pub fn language(code: &str) -> Option<&'static str> {
    LANGUAGES.into_iter().find(|known| *known == code)
}

/// Which answers she reads aloud.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Replies {
    /// Those to spoken questions.
    #[default]
    Spoken,
    Always,
    Never,
}

impl Replies {
    /// Talk mode is a shortcut for "always" in the existing voice preference.
    pub fn toggle_talk_mode(self, configured: Replies) -> Replies {
        match self {
            Replies::Never | Replies::Spoken => Replies::Always,
            Replies::Always if configured == Replies::Never => Replies::Never,
            Replies::Always => Replies::Spoken,
        }
    }
}

/// The quiet hours, in minutes after midnight. They may run past midnight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Night {
    from: u32,
    to: u32,
}

impl Night {
    /// "22:00-07:00", or "off".
    fn parse(text: &str) -> Result<Option<Night>> {
        let text = text.trim();
        if text.eq_ignore_ascii_case("off") {
            return Ok(None);
        }
        let minutes = |time: &str| {
            let (hours, minutes) = time.trim().split_once(':')?;
            let (hours, minutes): (u32, u32) = (hours.parse().ok()?, minutes.parse().ok()?);
            (hours < 24 && minutes < 60).then_some(hours * 60 + minutes)
        };
        let times =
            text.split_once('-').and_then(|(from, to)| Some((minutes(from)?, minutes(to)?)));
        let Some((from, to)) = times else {
            bail!("night must look like \"22:00-07:00\", or be \"off\", not \"{text}\"");
        };
        Ok(Some(Night { from, to }))
    }

    /// Is it night at this minute of the day?
    pub fn contains(self, minute: u32) -> bool {
        if self.from <= self.to {
            (self.from..self.to).contains(&minute)
        } else {
            minute >= self.from || minute < self.to
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum Action {
    Run,
    Check,
    Version,
    Help,
}

#[derive(Debug, PartialEq)]
pub struct Config {
    pub action: Action,
    pub pack: Option<PathBuf>,
    pub height: f64,
    /// The height comes from the command line: for this run only.
    pub height_asked: bool,
    pub activity: Activity,
    pub backend: Request,
    pub nap_after: f64,
    pub may_nap: bool,
    pub hide_minutes: f64,
    pub night: Option<Night>,
    pub agent_after: f64,
    /// The font family of the bubble and the menu.
    pub font: String,
    /// She listens to music, except from players with one of these in their name.
    pub music: bool,
    pub music_ignore: Vec<String>,
    /// How long she does without attention. 0: for ever.
    pub attention_minutes: f64,
    /// How long the user is at it before she suggests a break. 0: she never does.
    pub break_minutes: f64,
    /// What she warns of.
    pub battery: bool,
    pub disk: bool,
    pub github: bool,
    /// She can be talked to, through OpenCode, with this model or its usual one.
    pub chat: bool,
    pub chat_model: String,
    /// She can listen and speak: which of her voices, and how many half tones higher.
    pub voice: bool,
    pub voice_name: u8,
    pub voice_pitch: f64,
    pub voice_replies: Replies,
    /// The language she listens to and speaks, one of `LANGUAGES`.
    pub voice_language: &'static str,
    pub seed: Option<u64>,
    pub still: bool,
    pub log: bool,
    pub allow_multiple: bool,
}

pub const HELP: &str = "\
A sidekick who lives along the bottom of the screen and works beside you.

Usage: sidekick [OPTIONS]
       sidekick COMMAND       talk to the one that is running

  --pack DIR           character folder
  --height PX          how tall she stands, 96 to 320 (default 160)
  --backend NAME       auto, wayland or x11 (default auto)
  --nap-after SECONDS  time away before she naps (default 600)
  --seed N             repeatable behaviour
  --still              never start walking, sitting or napping unasked
  --log                write one JSON object a line about what she does
  --allow-multiple     run even if another copy is running in this session
  --check [DIR]        validate a character folder and exit
  --version            show the version and the character's credit
  --help               show this text

Commands:
  say [--from NAME] [--key KEY] [--for SECONDS] [--mood glad|sad] TEXT...
                       she shows the text in a bubble; - reads it from stdin
  unsay KEY            take the note with that key back
  remind WHEN TEXT...  have her remind you: 20m, 1h30m, 15:30, tomorrow 9:00
  reminders            list them; forget NUMBER takes one back
  focus [MINUTES] [WHAT...]
                       she holds her notes and works along (default 25 minutes);
                       focus end ends it sooner
  status               she tells what is going on
  hide, show           send her away, call her back
  quiet [MINUTES|off]  hold notes for a while (default 60)
  chat [new]           open or close her chat box, or begin a new conversation
  ask TEXT...          ask her something
  talk                 speak to her; once more sends what you said
  voice install|remove|status
                       what she needs to listen and speak, on this computer
  quit                 close her
  hook claude|codex|opencode
                       for the coding agents' own hooks, see the README

Double-click her to talk to her, right-click for her menu, drag to carry her.
Settings: ~/.config/sidekick/config.toml (height, activity, nap_after_seconds,
hide_minutes, night, agent_after_seconds, font, music, music_ignore,
attention_minutes, break_minutes, battery, disk, github, chat, chat_model,
voice, voice_name, voice_pitch, voice_replies, voice_language, pack).
";

/// A folder from an XDG variable, or its default below the home folder.
pub fn xdg_dir(variable: &str, default: &str) -> Option<PathBuf> {
    let set = std::env::var_os(variable).map(PathBuf::from).filter(|path| path.is_absolute());
    set.or_else(|| Some(std::env::home_dir()?.join(default)))
}

impl Config {
    /// Reads the command line and the user's config file.
    /// The config file and the command line.
    pub fn load() -> Result<Config> {
        let args = std::env::args_os().skip(1).map(|arg| {
            arg.into_string().map_err(|arg| anyhow::anyhow!("not valid UTF-8: {}", arg.display()))
        });
        Config::with(args.collect::<Result<_>>()?)
    }

    /// The config file alone, for commands with a line of their own.
    pub fn of_file() -> Result<Config> {
        Config::with(Vec::new())
    }

    fn with(args: Vec<String>) -> Result<Config> {
        let path =
            xdg_dir("XDG_CONFIG_HOME", ".config").map(|dir| dir.join("sidekick/config.toml"));
        let text = match &path {
            Some(path) => match std::fs::read_to_string(path) {
                Ok(text) => text,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
                Err(error) => {
                    return Err(error).with_context(|| format!("cannot read {}", path.display()));
                }
            },
            None => String::new(),
        };
        let path = path.unwrap_or_default();
        let (file, unknown) =
            parse_file(&text).with_context(|| format!("in {}", path.display()))?;
        for key in unknown {
            eprintln!("sidekick: unknown key \"{key}\" in {}", path.display());
        }
        Config::build(file, path.parent().unwrap_or(Path::new("")), args)
    }

    fn build(file: File, config_dir: &Path, args: Vec<String>) -> Result<Config> {
        let mut config = Config {
            action: Action::Run,
            // A relative folder in the config is meant from the config's own folder.
            pack: file.pack.map(|pack| config_dir.join(expand_home(pack))),
            height: file.height.unwrap_or(160.0),
            height_asked: false,
            activity: file.activity.unwrap_or_default(),
            backend: Request::Auto,
            nap_after: file.nap_after_seconds.unwrap_or(600.0),
            may_nap: true,
            hide_minutes: file.hide_minutes.unwrap_or(60.0),
            night: Night::parse(file.night.as_deref().unwrap_or("22:00-07:00"))?,
            agent_after: file.agent_after_seconds.unwrap_or(30.0),
            font: file.font.unwrap_or_else(|| "Google Sans".into()),
            music: file.music.unwrap_or(true),
            music_ignore: file.music_ignore,
            // She is there for the user, not the other way round.
            attention_minutes: file.attention_minutes.unwrap_or(0.0),
            break_minutes: file.break_minutes.unwrap_or(90.0),
            battery: file.battery.unwrap_or(true),
            disk: file.disk.unwrap_or(true),
            // It uses the network and the user's login.
            github: file.github.unwrap_or(false),
            // What is said leaves the computer.
            chat: file.chat.unwrap_or(false),
            chat_model: file.chat_model.unwrap_or_default(),
            // It needs a download, and uses the microphone.
            voice: file.voice.unwrap_or(false),
            voice_name: file.voice_name.unwrap_or(1),
            voice_pitch: file.voice_pitch.unwrap_or(0.0),
            voice_replies: file.voice_replies.unwrap_or_default(),
            voice_language: match &file.voice_language {
                None => LANGUAGES[0],
                Some(code) => language(code).with_context(|| {
                    format!(
                        "voice_language must be one of {}, not \"{code}\"",
                        LANGUAGES.join(", ")
                    )
                })?,
            },
            seed: None,
            still: false,
            log: false,
            allow_multiple: false,
        };
        let mut nap_asked = false;
        let mut args = args.into_iter().peekable();
        while let Some(arg) = args.next() {
            let (name, mut inline) = match arg.split_once('=') {
                Some((name, value)) if name.starts_with("--") => (name, Some(value.to_owned())),
                _ => (arg.as_str(), None),
            };
            let mut value = || {
                inline
                    .take()
                    .or_else(|| args.next())
                    .with_context(|| format!("{name} needs a value"))
            };
            match name {
                "--pack" => config.pack = Some(value()?.into()),
                "--height" => {
                    config.height = number(name, &value()?)?;
                    config.height_asked = true;
                }
                "--backend" => {
                    config.backend = match value()?.as_str() {
                        "auto" => Request::Auto,
                        "wayland" => Request::Wayland,
                        "x11" => Request::X11,
                        other => bail!("--backend must be auto, wayland or x11, not \"{other}\""),
                    }
                }
                "--nap-after" => {
                    config.nap_after = number(name, &value()?)?;
                    nap_asked = true;
                }
                "--seed" => {
                    let text = value()?;
                    config.seed =
                        Some(text.parse().with_context(|| {
                            format!("--seed: \"{text}\" is not a whole number")
                        })?);
                }
                "--check" => {
                    config.action = Action::Check;
                    let dir =
                        inline.take().or_else(|| args.next_if(|next| !next.starts_with("--")));
                    if let Some(dir) = dir {
                        config.pack = Some(dir.into());
                    }
                }
                "--version" | "-V" => config.action = Action::Version,
                "--help" | "-h" => config.action = Action::Help,
                "--still" => config.still = true,
                "--log" => config.log = true,
                "--allow-multiple" => config.allow_multiple = true,
                _ => bail!("unknown option \"{arg}\" (see --help)"),
            }
            if inline.is_some() {
                bail!("{name} takes no value");
            }
        }
        config.may_nap = !config.still || nap_asked;
        let ranges = [
            ("height", config.height, MIN_HEIGHT, MAX_HEIGHT),
            ("the time before a nap", config.nap_after, 1.0, 1e6),
            ("hide_minutes", config.hide_minutes, 0.0, 1e6),
            ("agent_after_seconds", config.agent_after, 0.0, 1e6),
            ("attention_minutes", config.attention_minutes, 0.0, 1e6),
            ("break_minutes", config.break_minutes, 0.0, 1e6),
            ("voice_name", f64::from(config.voice_name), 1.0, 5.0),
            ("voice_pitch", config.voice_pitch, -6.0, 6.0),
        ];
        for (name, value, low, high) in ranges {
            if !(low..=high).contains(&value) {
                bail!("{name} must be between {low} and {high}, not {value}");
            }
        }
        Ok(config)
    }
}

fn number(name: &str, text: &str) -> Result<f64> {
    text.parse().with_context(|| format!("{name}: \"{text}\" is not a number"))
}

fn expand_home(path: PathBuf) -> PathBuf {
    match (path.strip_prefix("~"), std::env::home_dir()) {
        (Ok(rest), Some(home)) => home.join(rest),
        _ => path,
    }
}

/// The settings, and the keys nobody knows.
fn parse_file(text: &str) -> Result<(File, Vec<String>)> {
    let table: toml::Table = text.parse()?;
    let unknown = table.keys().filter(|key| !KEYS.contains(&key.as_str())).cloned().collect();
    Ok((table.try_into()?, unknown))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(file: &str, args: &[&str]) -> Result<Config> {
        let args = args.iter().map(ToString::to_string).collect();
        Config::build(parse_file(file)?.0, Path::new("/etc/x"), args)
    }

    #[test]
    fn everything_is_optional() {
        let config = build("", &[]).unwrap();
        assert_eq!((config.height, config.nap_after, config.hide_minutes), (160.0, 600.0, 60.0));
        assert_eq!((config.activity, config.may_nap), (Activity::Normal, true));
        assert_eq!(config.font, "Google Sans");
        assert_eq!(build("font = \"Inter\"", &[]).unwrap().font, "Inter");
    }

    #[test]
    fn the_command_line_wins() {
        let file = "height = 200\nnap_after_seconds = 30\nactivity = \"calm\"\npack = \"cat\"";
        let config = build(file, &["--height", "120", "--seed=5"]).unwrap();
        assert_eq!((config.height, config.nap_after, config.seed), (120.0, 30.0, Some(5)));
        assert_eq!(config.activity, Activity::Calm);
        assert_eq!(config.pack, Some("/etc/x/cat".into()));
        assert_eq!(build(file, &["--pack", "dog"]).unwrap().pack, Some("dog".into()));
    }

    #[test]
    fn unknown_keys_are_reported_and_bad_values_refused() {
        let (_, unknown) = parse_file("heigth = 5\nheight = 100").unwrap();
        assert_eq!(unknown, ["heigth"]);
        assert!(parse_file("height = \"tall\"").is_err());
        assert!(parse_file("activity = \"wild\"").is_err());
        for args in [
            &["--height", "5"][..],
            &["--height"],
            &["--backend", "kms"],
            &["--what"],
            &["--log=1"],
        ] {
            assert!(build("", args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn night_may_run_past_midnight() {
        let night = |text| Night::parse(text).unwrap().unwrap();
        let late = night("22:00-07:00");
        for (minute, dark) in [(1319, false), (1320, true), (0, true), (419, true), (420, false)] {
            assert_eq!(late.contains(minute), dark, "{minute}");
        }
        let early = night(" 0:30 - 6:00 ");
        assert!(early.contains(30) && !early.contains(29) && !early.contains(360));
        assert!(!night("5:00-5:00").contains(300));
        assert_eq!(Night::parse("off").unwrap(), None);
        for bad in ["", "22", "22:00", "24:00-1:00", "1:60-2:00", "a:b-c:d"] {
            assert!(build(&format!("night = \"{bad}\""), &[]).is_err(), "{bad}");
        }
        assert_eq!(build("", &[]).unwrap().night, Some(late));
    }

    #[test]
    fn warnings_are_on_but_for_those_that_use_the_network() {
        let config = build("", &[]).unwrap();
        assert!(config.battery && config.disk && !config.github);
        assert_eq!((config.attention_minutes, config.break_minutes), (0.0, 90.0));
        let text = "battery = false\ndisk = false\ngithub = true\nattention_minutes = 45\nbreak_minutes = 0";
        let config = build(text, &[]).unwrap();
        assert!(!config.battery && !config.disk && config.github);
        assert_eq!((config.attention_minutes, config.break_minutes), (45.0, 0.0));
        assert!(parse_file(text).unwrap().1.is_empty());
        assert!(build("attention_minutes = -1", &[]).is_err());
    }

    #[test]
    fn chat_has_to_be_switched_on() {
        let config = build("", &[]).unwrap();
        assert!(!config.chat && config.chat_model.is_empty());
        let config = build("chat = true\nchat_model = \"a/b\"", &[]).unwrap();
        assert!(config.chat && config.chat_model == "a/b");
        assert!(!config.voice && config.voice_replies == Replies::Spoken);
        let text = "voice = true\nvoice_name = 4\nvoice_pitch = 2.5\nvoice_replies = \"always\"";
        let config = build(text, &[]).unwrap();
        assert_eq!((config.voice, config.voice_name, config.voice_pitch), (true, 4, 2.5));
        assert_eq!(config.voice_replies, Replies::Always);
        assert_eq!(config.voice_language, "en");
        assert_eq!(build("voice_language = \"ne\"", &[]).unwrap().voice_language, "ne");
        for wrong in [
            "voice_name = 0",
            "voice_pitch = 20.0",
            "voice_replies = \"loud\"",
            "voice_language = \"xx\"",
        ] {
            assert!(build(wrong, &[]).is_err(), "{wrong}");
        }
    }

    #[test]
    fn music_is_on_unless_told_otherwise() {
        let config = build("", &[]).unwrap();
        assert!(config.music && config.music_ignore.is_empty());
        let config = build("music = false\nmusic_ignore = [\"firefox\", \"mpv\"]", &[]).unwrap();
        assert!(!config.music);
        assert_eq!(config.music_ignore, ["firefox", "mpv"]);
        assert!(parse_file("music = false\nmusic_ignore = []").unwrap().1.is_empty());
        for bad in ["music = \"loud\"", "music_ignore = \"mpv\"", "music_ignore = [1]"] {
            assert!(parse_file(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn check_takes_an_optional_folder() {
        let config = build("", &["--check", "--log"]).unwrap();
        assert_eq!((config.action, config.pack, config.log), (Action::Check, None, true));
        assert_eq!(build("", &["--check", "a"]).unwrap().pack, Some("a".into()));
    }

    #[test]
    fn still_naps_only_when_asked() {
        assert!(!build("", &["--still"]).unwrap().may_nap);
        assert!(build("", &["--still", "--nap-after", "5"]).unwrap().may_nap);
    }
}
