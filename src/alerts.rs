//! What she warns of: an empty battery, a full disk, and failed runs on GitHub.
//!
//! Battery and disk are read from the system itself, so no service is needed. GitHub is asked
//! through the user's own `gh`, which knows the login: she never sees it.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use serde::Deserialize;

use crate::control;
use crate::message::{MAX_TEXT, Mood, Note, Post, Request};

const LOOK: Duration = Duration::from_secs(60);
/// While a warning is out: it should go soon after the user did something about it.
const LOOK_AGAIN: Duration = Duration::from_secs(5);
/// GitHub allows one question a minute.
const ASK: Duration = Duration::from_secs(300);
/// The longest pause when it doesn't answer.
const ASK_LATER: Duration = Duration::from_secs(3600);

/// Percent of charge.
const LOW: f64 = 20.0;
const VERY_LOW: f64 = 10.0;
/// A disk is nearly full with less than this share free, but never with more than so many bytes.
const FREE_SHARE: f64 = 0.05;
const FREE_BYTES: f64 = 20e9;
/// This much more has to be free before it counts as solved.
const SOLVED: f64 = 1.25;
/// Most failed runs told at once.
const MAX_RUNS: usize = 5;

/// Starts to look after what is wanted.
pub fn watch(post: &Post, battery: bool, disk: bool, github: bool) {
    let start = |name: &str, work: Box<dyn FnOnce() + Send>| {
        // Without a thread there are no warnings, which is no reason to stop.
        let _ = std::thread::Builder::new().name(name.into()).stack_size(512 << 10).spawn(work);
    };
    if battery || disk {
        let post = post.clone();
        start("alerts", Box::new(move || look_after(&post, battery, disk)));
    }
    if github {
        let post = post.clone();
        start("github", Box::new(move || follow_github(&post, OsStr::new("gh"))));
    }
}

fn look_after(post: &Post, battery: bool, disk: bool) {
    let supplies = Path::new("/sys/class/power_supply");
    let mut places = vec![PathBuf::from("/")];
    places.extend(std::env::home_dir());
    let (mut charge, mut space) = (Charge::default(), Space::default());
    loop {
        let news = [
            battery.then(|| charge.look(read_battery(supplies))).flatten(),
            disk.then(|| space.look(&read_disks(&places))).flatten(),
        ];
        for request in news.into_iter().flatten() {
            if !post.send(request) {
                return;
            }
        }
        let out = charge.told != Level::Good || space.told;
        std::thread::sleep(if out { LOOK_AGAIN } else { LOOK });
    }
}

fn warning(key: &str, from: &str, text: String, stays: bool) -> Request {
    let seconds = stays.then_some(0.0);
    let (from, key) = (Some(from.into()), Some(key.into()));
    Request::Say(Note { text, from, key, seconds, ..Note::default() })
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Battery {
    percent: f64,
    /// It runs down: no charger is connected.
    draining: bool,
}

/// All batteries of the computer as one. None if it has none.
fn read_battery(supplies: &Path) -> Option<Battery> {
    let (mut charge, mut size) = (0.0, 0.0);
    let (mut draining, mut charging) = (false, false);
    for supply in std::fs::read_dir(supplies).ok()?.flatten() {
        let read = |name: &str| {
            let text = std::fs::read_to_string(supply.path().join(name)).ok()?;
            Some(text.trim().to_owned())
        };
        let number = |name: &str| read(name)?.parse::<f64>().ok().filter(|n| *n > 0.0);
        // Mice and headsets have batteries too, but those have the scope "Device".
        if read("type").as_deref() != Some("Battery")
            || read("scope").as_deref() == Some("Device")
            || read("present").as_deref() == Some("0")
        {
            continue;
        }
        let Some(percent) = read("capacity").and_then(|text| text.parse::<f64>().ok()) else {
            continue;
        };
        let weight = number("energy_full").or_else(|| number("charge_full")).unwrap_or(1.0);
        charge += percent.clamp(0.0, 100.0) * weight;
        size += weight;
        match read("status").as_deref() {
            Some("Discharging") => draining = true,
            Some("Charging") => charging = true,
            _ => {}
        }
    }
    // With two batteries, one may fill the other.
    (size > 0.0).then_some(Battery { percent: charge / size, draining: draining && !charging })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, PartialOrd)]
enum Level {
    #[default]
    Good,
    Low,
    VeryLow,
}

/// What was told about the battery.
#[derive(Default)]
struct Charge {
    told: Level,
}

impl Charge {
    fn look(&mut self, battery: Option<Battery>) -> Option<Request> {
        let level = match battery {
            Some(Battery { percent, draining: true }) if percent <= VERY_LOW => Level::VeryLow,
            Some(Battery { percent, draining: true }) if percent <= LOW => Level::Low,
            // Measured charge goes up and down a little.
            Some(Battery { draining: true, .. }) => self.told,
            _ => Level::Good,
        };
        if level == Level::Good && self.told != Level::Good {
            self.told = level;
            return Some(Request::Unsay("battery".into()));
        }
        if level <= self.told {
            return None;
        }
        self.told = level;
        let percent = battery?.percent.round();
        let stays = level == Level::VeryLow;
        let text = if stays {
            format!("Only {percent}% battery left. Please plug in the charger!")
        } else {
            format!("The battery is down to {percent}%. Time to plug in the charger.")
        };
        Some(warning("battery", "Battery", text, stays))
    }
}

/// Room on a disk, in bytes.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Room {
    free: f64,
    size: f64,
}

impl Room {
    /// Below 1 it is nearly full.
    fn left(self) -> f64 {
        self.free / (self.size * FREE_SHARE).min(FREE_BYTES)
    }
}

/// The disks these folders are on, as far as they can be written to.
fn read_disks(places: &[PathBuf]) -> Vec<Room> {
    use rustix::fs::{StatVfsMountFlags, statvfs};
    let read = |place: &PathBuf| {
        let disk = statvfs(place).ok()?;
        let writable = !disk.f_flag.contains(StatVfsMountFlags::RDONLY);
        // Some have no fixed size, and say 0.
        (writable && disk.f_blocks > 0).then(|| {
            let block = disk.f_frsize as f64;
            Room { free: disk.f_bavail as f64 * block, size: disk.f_blocks as f64 * block }
        })
    };
    places.iter().filter_map(read).collect()
}

/// Whether she has told that a disk is nearly full.
#[derive(Default)]
struct Space {
    told: bool,
}

impl Space {
    /// The fullest disk counts.
    fn look(&mut self, disks: &[Room]) -> Option<Request> {
        let worst = disks.iter().min_by(|a, b| a.left().total_cmp(&b.left()))?;
        if self.told {
            self.told = worst.left() < SOLVED;
            return (!self.told).then(|| Request::Unsay("disk".into()));
        }
        self.told = worst.left() < 1.0;
        self.told.then(|| {
            let text = format!("Your disk is nearly full: only {} free.", bytes(worst.free));
            warning("disk", "Disk", text, true)
        })
    }
}

fn bytes(count: f64) -> String {
    match count {
        1e10.. => format!("{:.0} GB", count / 1e9),
        1e9.. => format!("{:.1} GB", count / 1e9),
        _ => format!("{:.0} MB", count / 1e6),
    }
}

/// A finished run, as GitHub's own notifications tell of it.
#[derive(Clone, Debug, Deserialize, PartialEq)]
struct Run {
    id: String,
    /// The same notification comes back with a later time.
    updated_at: String,
    title: String,
    /// With its owner, and without.
    repo: String,
    name: String,
}

fn follow_github(post: &Post, gh: &OsStr) {
    let mut known = Known::default();
    let mut pause = ASK;
    loop {
        match ask_github(gh) {
            Ok(runs) => {
                pause = ASK;
                for note in known.news(runs) {
                    if !post.send(Request::Say(note)) {
                        return;
                    }
                }
            }
            Err(error) => {
                // Not installed: that won't change soon.
                if let Some(error) = error.downcast_ref::<std::io::Error>()
                    && error.kind() == std::io::ErrorKind::NotFound
                {
                    eprintln!("sidekick: no news from GitHub: `gh` or `timeout` is not installed");
                    return;
                }
                // Offline or logged out. Once is enough in the journal.
                if pause == ASK {
                    eprintln!("sidekick: no news from GitHub for now: {error:#}");
                }
                pause = (pause * 2).min(ASK_LATER);
            }
        }
        std::thread::sleep(pause);
    }
}

/// The unread notifications about workflow runs. Reading them this way leaves them unread.
fn ask_github(gh: &OsStr) -> Result<Vec<Run>> {
    let pick = "[.[] | select(.subject.type == \"CheckSuite\") | {id, updated_at, \
                title: .subject.title, repo: .repository.full_name, name: .repository.name}]";
    let answer = Command::new("timeout")
        .arg("60")
        .arg(gh)
        .args(["api", "--hostname", "github.com", "--jq", pick, "notifications?per_page=50"])
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .stdin(Stdio::null())
        .output()?;
    if answer.status.code() == Some(127) {
        // This is how `timeout` says that there is no such program.
        return Err(std::io::Error::from(std::io::ErrorKind::NotFound).into());
    }
    if !answer.status.success() {
        let why = String::from_utf8_lossy(&answer.stderr);
        ensure!(false, "gh: {}", control::name(why.lines().next().unwrap_or("no answer")));
    }
    serde_json::from_slice(&answer.stdout).context("gh gave an answer that can't be read")
}

/// Which notifications she has seen. None before the first answer.
#[derive(Default)]
struct Known(Option<HashSet<(String, String)>>);

impl Known {
    /// What to tell. The first answer only shows what was there before her.
    fn news(&mut self, runs: Vec<Run>) -> Vec<Note> {
        let seen = runs.iter().map(|run| (run.id.clone(), run.updated_at.clone())).collect();
        let Some(old) = self.0.replace(seen) else { return Vec::new() };
        let mut fresh: Vec<Run> = runs
            .into_iter()
            .filter(|run| run.title.to_lowercase().contains("failed"))
            .filter(|run| !old.contains(&(run.id.clone(), run.updated_at.clone())))
            .collect();
        // The times are of one form and in one zone, so they sort as text. Oldest first.
        fresh.sort_by(|a, b| a.updated_at.cmp(&b.updated_at));
        // One note a project: the latest.
        let mut latest: HashMap<&str, usize> = HashMap::new();
        for (index, run) in fresh.iter().enumerate() {
            latest.insert(&run.repo, index);
        }
        let mut picked: Vec<usize> = latest.into_values().collect();
        picked.sort_unstable();
        let first = picked.len().saturating_sub(MAX_RUNS);
        picked[first..].iter().map(|index| run_note(&fresh[*index])).collect()
    }
}

/// Titles come from outside: they are cleaned as any other text.
fn run_note(run: &Run) -> Note {
    Note {
        text: control::clean(&run.title, MAX_TEXT),
        from: Some(control::name(&run.name)),
        key: Some(control::name(&format!("github:{}", run.repo))),
        mood: Mood::Sad,
        ..Note::default()
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    /// A folder of our own that goes away with the test.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Folder {
            let name = format!("sidekick-alerts-{name}-{}", std::process::id());
            let path = std::env::temp_dir().join(name);
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Folder(path)
        }

        fn supply(&self, name: &str, files: &[(&str, &str)]) {
            let dir = self.0.join(name);
            fs::create_dir_all(&dir).unwrap();
            for (file, text) in files {
                fs::write(dir.join(file), format!("{text}\n")).unwrap();
            }
        }

        /// A pretended `gh`.
        fn program(&self, script: &str) -> PathBuf {
            let path = self.0.join("gh");
            fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
            path
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn at(percent: f64, draining: bool) -> Option<Battery> {
        Some(Battery { percent, draining })
    }

    fn text(request: Option<Request>) -> String {
        match request {
            Some(Request::Say(note)) => note.text,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn reads_the_battery_of_the_computer() {
        let folder = Folder::new("battery");
        assert_eq!(read_battery(&folder.0), None);
        assert_eq!(read_battery(&folder.0.join("missing")), None);
        folder.supply("AC0", &[("type", "Mains"), ("online", "0")]);
        folder.supply(
            "mouse",
            &[
                ("type", "Battery"),
                ("scope", "Device"),
                ("capacity", "3"),
                ("status", "Discharging"),
            ],
        );
        folder.supply("BAT9", &[("type", "Battery"), ("present", "0"), ("capacity", "0")]);
        folder.supply("BAT8", &[("type", "Battery"), ("capacity", "broken")]);
        assert_eq!(read_battery(&folder.0), None);

        let full = ("energy_full", "30000000");
        let battery = [("type", "Battery"), ("present", "1"), ("capacity", "40"), full];
        folder.supply("BAT0", &battery);
        for (status, draining) in
            [("Discharging", true), ("Charging", false), ("Full", false), ("Not charging", false)]
        {
            folder.supply("BAT0", &[("status", status)]);
            assert_eq!(read_battery(&folder.0), at(40.0, draining), "{status}");
        }
        // The large one counts for more, and may be filled by the small one.
        folder.supply("BAT0", &[("status", "Discharging")]);
        folder.supply("BAT1", &[("type", "Battery"), ("capacity", "80"), ("status", "Unknown")]);
        folder.supply("BAT1", &[("energy_full", "10000000")]);
        assert_eq!(read_battery(&folder.0), at(50.0, true));
        folder.supply("BAT1", &[("status", "Charging")]);
        assert_eq!(read_battery(&folder.0), at(50.0, false));
    }

    #[test]
    fn warns_once_at_each_level() {
        let mut charge = Charge::default();
        assert_eq!(charge.look(None), None);
        assert_eq!(charge.look(at(5.0, false)), None);
        assert_eq!(charge.look(at(21.0, true)), None);
        assert!(text(charge.look(at(20.0, true))).contains("20%"));
        for percent in [19.0, 21.0, 20.0, 11.0] {
            assert_eq!(charge.look(at(percent, true)), None);
        }
        let last = charge.look(at(9.6, true));
        assert!(matches!(&last, Some(Request::Say(note)) if note.seconds == Some(0.0)));
        assert!(text(last).contains("10%"));
        assert_eq!(charge.look(at(11.0, true)), None);
        assert_eq!(charge.look(at(5.0, true)), None);
        // The charger comes, and goes again too early.
        assert_eq!(charge.look(at(5.0, false)), Some(Request::Unsay("battery".into())));
        assert_eq!(charge.look(at(6.0, false)), None);
        assert!(text(charge.look(at(6.0, true))).contains("6%"));
    }

    #[test]
    fn warns_of_a_full_disk_until_there_is_room() {
        let big = |free| Room { free, size: 2e12 };
        let small = |free| Room { free, size: 100e9 };
        let mut space = Space::default();
        assert_eq!(space.look(&[]), None);
        assert_eq!(space.look(&[big(21e9), small(5.1e9)]), None);
        assert!(text(space.look(&[big(21e9), small(4.9e9)])).contains("4.9 GB"));
        assert_eq!(space.look(&[big(21e9), small(1e9)]), None);
        assert_eq!(space.look(&[big(30e9), small(6e9)]), None, "only a little better");
        assert_eq!(space.look(&[big(30e9), small(7e9)]), Some(Request::Unsay("disk".into())));
        assert!(text(space.look(&[big(19e9), small(50e9)])).contains("19 GB"));
        assert_eq!(bytes(0.0), "0 MB");
        assert_eq!(bytes(345.6e6), "346 MB");
    }

    #[test]
    fn reads_real_disks() {
        let disks = read_disks(&[std::env::temp_dir(), "/does/not/exist".into(), "/proc".into()]);
        assert_eq!(disks.len(), 1);
        assert!(disks[0].size > 0.0 && disks[0].free <= disks[0].size);
    }

    fn run(id: u32, time: u32, repo: &str, title: &str) -> Run {
        Run {
            id: id.to_string(),
            updated_at: format!("2026-12-27T10:{time:02}:00Z"),
            title: title.into(),
            repo: repo.into(),
            name: repo.rsplit('/').next().unwrap().into(),
        }
    }

    fn texts(notes: &[Note]) -> Vec<&str> {
        notes.iter().map(|note| note.text.as_str()).collect()
    }

    #[test]
    fn tells_of_new_failed_runs_only() {
        let failed = "CI workflow run failed for main branch";
        let mut known = Known::default();
        assert!(known.news(vec![run(1, 0, "me/old", failed)]).is_empty(), "it was there before");
        assert!(known.news(vec![run(1, 0, "me/old", failed)]).is_empty());
        let notes = known.news(vec![
            run(3, 5, "me/app", failed),
            run(2, 3, "me/app", "earlier: failed"),
            run(4, 4, "me/web", "CI workflow run succeeded for main branch"),
            run(1, 0, "me/old", failed),
        ]);
        assert_eq!(texts(&notes), [failed]);
        assert_eq!(notes[0].from.as_deref(), Some("app"));
        assert_eq!(notes[0].key.as_deref(), Some("github:me/app"));
        // The same notification with a later time is a new failure.
        assert_eq!(known.news(vec![run(3, 9, "me/app", failed)]).len(), 1);
        assert!(known.news(vec![]).is_empty());
        let many = (0..20).map(|i| run(100 + i, i, &format!("me/{i}"), failed)).collect();
        let notes = known.news(many);
        assert_eq!(notes.len(), MAX_RUNS);
        assert_eq!(notes[MAX_RUNS - 1].from.as_deref(), Some("19"));
    }

    #[test]
    fn titles_are_only_text() {
        let note =
            run_note(&run(1, 0, "me/app", &format!("\u{1b}[31mfailed\u{7}{}", "x".repeat(999))));
        assert!(note.text.starts_with("[31mfailed") && note.text.chars().count() <= MAX_TEXT);
    }

    #[test]
    fn asks_the_users_gh() {
        let folder = Folder::new("gh");
        let answer = r#"[{"id":"7","updated_at":"2026-12-27T10:00:00Z","title":"CI failed","repo":"me/app","name":"app"}]"#;
        let gh =
            folder.program(&format!("echo \"$@\" > {}/asked\necho '{answer}'", folder.0.display()));
        let runs = ask_github(gh.as_os_str()).unwrap();
        assert_eq!((runs.len(), runs[0].name.as_str()), (1, "app"));
        let asked = fs::read_to_string(folder.0.join("asked")).unwrap();
        assert!(asked.starts_with("api ") && asked.contains("notifications?"), "{asked}");
        // Only reading: any of these would change something there.
        for word in ["-X", "--method", "-f ", "-F ", "--input", "PUT", "PATCH"] {
            assert!(!asked.contains(word), "{asked}");
        }

        let gh = folder.program("echo 'gh: not logged in' >&2; exit 4");
        assert!(format!("{:#}", ask_github(gh.as_os_str()).unwrap_err()).contains("not logged in"));
        let gh = folder.program("echo '<html>'");
        assert!(ask_github(gh.as_os_str()).is_err());
        let missing = ask_github(OsStr::new("/does/not/exist/gh")).unwrap_err();
        assert!(missing.downcast_ref::<std::io::Error>().is_some());
    }

    /// Asks the real GitHub with the user's login: `cargo test -- --ignored real_github`.
    #[test]
    #[ignore = "needs the network and a login"]
    fn real_github() {
        println!("{} runs", ask_github(OsStr::new("gh")).unwrap().len());
    }
}
