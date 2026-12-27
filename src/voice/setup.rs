//! `sidekick voice install`, `remove` and `status`: what she needs to listen and speak.
//!
//! Four files come from the release pages of sherpa-onnx. Their checksums are built in, so nothing
//! else is ever unpacked or run. All of it is prepared in a folder beside the real one and renamed
//! at the end: what is there is complete.

use std::fs;
use std::io::{ErrorKind, IsTerminal};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

use anyhow::{Context, Result, bail, ensure};
use rustix::fs::{FlockOperation, flock};

use crate::config::xdg_dir;

const USAGE: &str = "\
What Sidekick needs to listen and speak, all on this computer:

  sidekick voice install   download it (286 MB; 322 MB when installed)
  sidekick voice remove    delete it
  sidekick voice status    tell whether it is there (exit code 1 if not)
";

const PAGE: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download";
/// A folder with files that were downloaded before. Their checksums count as always.
const ARCHIVES: &str = "SIDEKICK_VOICE_ARCHIVES";
/// Room for the downloads and what is in them, at the same time.
const ROOM: u64 = 700_000_000;

/// Something to download.
struct Part {
    what: &'static str,
    /// Below `PAGE`.
    tag: &'static str,
    file: &'static str,
    bytes: u64,
    sha256: &'static str,
    /// Where its files go.
    folder: &'static str,
    /// The files in the archive that are kept. Empty: it is no archive, but the file itself.
    keep: &'static [&'static str],
}

const PARTS: [Part; 4] = [
    Part {
        what: "the runtime, sherpa-onnx 2.0.4",
        tag: "v2.0.4",
        file: "sherpa-onnx-v2.0.4-linux-x64-shared.tar.bz2",
        bytes: 45_551_496,
        sha256: "941e4d2617bd6cc7a57c0b5db13d1066cecaf1972c500e885bbfd754d441f4d0",
        folder: "lib",
        keep: &["lib/libsherpa-onnx-c-api.so", "lib/libonnxruntime.so"],
    },
    Part {
        what: "for listening, Moonshine base",
        tag: "asr-models",
        file: "sherpa-onnx-moonshine-base-en-quantized-2026-02-27.tar.bz2",
        bytes: 111_266_225,
        sha256: "43232c1d13013d37317163baec3135bd771a186a4356f28c889bab453bb0e891",
        folder: "listen",
        keep: &["encoder_model.ort", "decoder_model_merged.ort", "tokens.txt", "LICENSE"],
    },
    Part {
        what: "for speaking, Supertonic 3",
        tag: "tts-models",
        file: "sherpa-onnx-supertonic-3-tts-int8-2026-05-11.tar.bz2",
        bytes: 128_774_318,
        sha256: "82fa96f91c4ef8abaae3a14a3f4153facf88bed821d1f7331cec2700f432c427",
        folder: "speak",
        keep: &[
            "duration_predictor.int8.onnx",
            "text_encoder.int8.onnx",
            "vector_estimator.int8.onnx",
            "vocoder.int8.onnx",
            "tts.json",
            "unicode_indexer.bin",
            "voice.bin",
            "LICENSE",
        ],
    },
    Part {
        what: "for noticing pauses, Silero VAD",
        tag: "asr-models",
        file: "silero_vad.onnx",
        bytes: 643_854,
        sha256: "9e2449e1087496d8d4caba907f23e0bd3f78d91fa552479bb9c23ac09cbb1fd6",
        folder: "pauses",
        keep: &[],
    },
];

/// Goes into the folder, too. Its first line tells which set of files this is.
const ABOUT: &str = "about.txt";

fn about() -> String {
    let mut text = String::from("Sidekick voice files, set 1\n\nDownloaded from:\n");
    for Part { tag, file, .. } in &PARTS {
        text.push_str(&format!("{PAGE}/{tag}/{file}\n"));
    }
    text + "
lib      sherpa-onnx, Apache License 2.0, https://github.com/k2-fsa/sherpa-onnx
         with ONNX Runtime, MIT License, https://github.com/microsoft/onnxruntime
listen   Moonshine base, see listen/LICENSE, https://github.com/moonshine-ai/moonshine
speak    Supertonic 3, see speak/LICENSE for the code; the model itself is under OpenRAIL-M,
         which forbids harmful uses, https://huggingface.co/Supertone/supertonic-3
pauses   Silero VAD, MIT License, https://github.com/snakers4/silero-vad

Remove everything with: sidekick voice remove
"
}

/// Where all of it lives.
pub fn folder() -> Option<PathBuf> {
    xdg_dir("XDG_DATA_HOME", ".local/share").map(|dir| dir.join("sidekick/voice"))
}

pub fn is_installed() -> bool {
    folder().is_some_and(|folder| is_whole(&folder))
}

/// The files of this set, all of them.
fn is_whole(folder: &Path) -> bool {
    let first = |text: &str| text.lines().next().map(str::to_owned);
    fs::read_to_string(folder.join(ABOUT)).is_ok_and(|text| first(&text) == first(&about()))
        && PARTS.iter().all(|part| {
            let name = |path: &&str| path.rsplit('/').next().unwrap_or_default().to_owned();
            let mut names: Vec<String> = part.keep.iter().map(name).collect();
            if names.is_empty() {
                names.push(part.file.to_owned());
            }
            names.iter().all(|name| folder.join(part.folder).join(name).is_file())
        })
}

/// Runs `sidekick voice ...`.
pub fn cli(args: &[String]) -> ExitCode {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let done = match args.as_slice() {
        ["install"] => install(),
        ["remove"] => remove(),
        ["status"] => status(),
        ["--help" | "-h"] => {
            print!("{USAGE}");
            Ok(ExitCode::SUCCESS)
        }
        _ => {
            eprint!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    done.unwrap_or_else(|error| {
        eprintln!("sidekick: {error:#}");
        ExitCode::FAILURE
    })
}

fn status() -> Result<ExitCode> {
    let folder = folder().context("no home folder")?;
    if !is_whole(&folder) {
        println!("Her voice isn't installed. `sidekick voice install` downloads it.");
        return Ok(ExitCode::FAILURE);
    }
    println!("Her voice is installed: {}, {}", folder.display(), megabytes(size(&folder)));
    for (task, programs) in
        [("record", &["pw-record", "parec"][..]), ("play", &["pw-play", "pw-cat", "pacat"])]
    {
        if !programs.iter().any(|program| find(program)) {
            println!("Nothing here can {task} sound: she needs {}.", programs.join(" or "));
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn remove() -> Result<ExitCode> {
    let folder = folder().context("no home folder")?;
    let there = folder.exists();
    let _lock = lock(&folder)?;
    delete(&beside(&folder))?;
    delete(&folder)?;
    println!("{}", if there { "Her voice is removed." } else { "Her voice wasn't installed." });
    Ok(ExitCode::SUCCESS)
}

fn install() -> Result<ExitCode> {
    ensure!(
        cfg!(all(target_arch = "x86_64", target_env = "gnu")),
        "Her voice is only there for 64-bit Intel and AMD computers with glibc so far"
    );
    let folder = folder().context("no home folder")?;
    if is_whole(&folder) {
        println!("Her voice is installed already: {}", folder.display());
        return Ok(ExitCode::SUCCESS);
    }
    let archives = std::env::var_os(ARCHIVES).map(PathBuf::from);
    let needed = ["curl", "tar", "bzip2", "sha256sum"];
    let missing: Vec<&str> = needed.into_iter().filter(|name| !find(name)).collect();
    ensure!(missing.is_empty(), "please install {} first", missing.join(" and "));

    let _lock = lock(&folder)?;
    // An installation that was interrupted may have left something.
    let new = Fresh::make(beside(&folder))?;
    let room = rustix::fs::statvfs(&new.0).map(|disk| disk.f_bavail * disk.f_frsize);
    if let Ok(room) = room {
        ensure!(
            room >= ROOM,
            "{} are needed on the disk, {} are free",
            megabytes(ROOM),
            megabytes(room)
        );
    }
    let all = megabytes(PARTS.iter().map(|part| part.bytes).sum());
    match &archives {
        Some(archives) => println!("Her voice: {} files from {}", PARTS.len(), archives.display()),
        None => println!("Her voice: {} files, {all} to download from {PAGE}", PARTS.len()),
    }
    for (number, part) in PARTS.iter().enumerate() {
        println!("{} of {}: {}, {}", number + 1, PARTS.len(), part.what, megabytes(part.bytes));
        fetch(part, &new.0, archives.as_deref()).with_context(|| part.file.to_owned())?;
    }
    fs::write(new.0.join(ABOUT), about())?;
    ensure!(is_whole(&new.0), "something is missing in what was downloaded");
    // An older set makes room only now.
    delete(&folder)?;
    fs::rename(&new.0, &folder).context("it can't be put in its place")?;
    println!("Done: {}, {}", folder.display(), megabytes(size(&folder)));
    println!("`voice = true` in her settings switches it on.");
    Ok(ExitCode::SUCCESS)
}

/// Gets one part, checks it and puts its files where they belong.
fn fetch(part: &Part, new: &Path, archives: Option<&Path>) -> Result<()> {
    let own = new.join(part.file);
    let file = match archives {
        Some(archives) => archives.join(part.file),
        None => {
            download(part, &own)?;
            own.clone()
        }
    };
    let found = checksum(&file)?;
    ensure!(found == part.sha256, "this isn't the right file: its checksum is {found}");
    let folder = new.join(part.folder);
    fs::create_dir(&folder)?;
    if part.keep.is_empty() {
        fs::copy(&file, folder.join(part.file))?;
    } else {
        let heap = Fresh::make(new.join("heap"))?;
        unpack(part, &file, &heap.0)?;
        for name in part.keep {
            let from = heap.0.join(top(part)).join(name);
            ensure!(
                fs::symlink_metadata(&from).is_ok_and(|about| about.is_file()),
                "{name} is missing"
            );
            fs::rename(&from, folder.join(Path::new(name).file_name().context("no name")?))?;
        }
    }
    if archives.is_none() {
        fs::remove_file(&own)?;
    }
    Ok(())
}

/// The folder that everything in an archive is in.
fn top(part: &Part) -> &str {
    part.file.trim_end_matches(".tar.bz2")
}

fn download(part: &Part, to: &Path) -> Result<()> {
    let mut curl = Command::new("curl");
    // Only from there, and only encrypted. The user's own settings for curl don't count.
    curl.args([
        "--disable",
        "--fail",
        "--location",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
    ])
    .args(["--connect-timeout", "30", "--speed-time", "60", "--speed-limit", "1000"])
    .args(["--retry", "3", "--max-filesize", &part.bytes.to_string()])
    .arg(if std::io::stderr().is_terminal() { "--progress-bar" } else { "--no-progress-meter" })
    .arg("--output")
    .arg(to)
    .arg(format!("{PAGE}/{}/{}", part.tag, part.file))
    .stdin(Stdio::null());
    let status = curl.status().context("curl can't be started")?;
    ensure!(status.success(), "the download failed");
    Ok(())
}

fn checksum(file: &Path) -> Result<String> {
    let input = fs::File::open(file).with_context(|| format!("cannot read {}", file.display()))?;
    let output = Command::new("sha256sum").stdin(input).stderr(Stdio::inherit()).output();
    let output = output.context("sha256sum can't be started")?;
    ensure!(output.status.success(), "sha256sum failed");
    let text = String::from_utf8_lossy(&output.stdout);
    Ok(text.split_whitespace().next().unwrap_or_default().to_owned())
}

fn unpack(part: &Part, archive: &Path, to: &Path) -> Result<()> {
    let mut tar = Command::new("tar");
    tar.arg("-xjf").arg(archive).arg("-C").arg(to).stdin(Stdio::null());
    tar.args(part.keep.iter().map(|name| format!("{}/{name}", top(part))));
    let status = tar.status().context("tar can't be started")?;
    ensure!(status.success(), "it can't be unpacked");
    Ok(())
}

/// The folder in which everything is prepared.
fn beside(folder: &Path) -> PathBuf {
    folder.with_extension("new")
}

/// An empty folder that vanishes again, unless it was renamed.
struct Fresh(PathBuf);

impl Fresh {
    fn make(path: PathBuf) -> Result<Fresh> {
        delete(&path)?;
        fs::create_dir(&path).with_context(|| format!("cannot make {}", path.display()))?;
        Ok(Fresh(path))
    }
}

impl Drop for Fresh {
    fn drop(&mut self) {
        let _ = delete(&self.0);
    }
}

/// Only one at a time may install or remove. Makes the folder around `folder`, too.
fn lock(folder: &Path) -> Result<fs::File> {
    let parent = folder.parent().context("no folder")?;
    fs::create_dir_all(parent).with_context(|| format!("cannot make {}", parent.display()))?;
    // The folder itself, so that no lock file stays behind.
    let handle = fs::File::open(parent)?;
    match flock(&handle, FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => Ok(handle),
        Err(rustix::io::Errno::WOULDBLOCK) => bail!("her voice is being installed right now"),
        Err(error) => Err(error).with_context(|| format!("cannot lock {}", parent.display())),
    }
}

fn delete(folder: &Path) -> Result<()> {
    match fs::remove_dir_all(folder) {
        Err(error) if error.kind() != ErrorKind::NotFound => {
            Err(error).with_context(|| format!("cannot delete {}", folder.display()))
        }
        _ => Ok(()),
    }
}

fn find(program: &str) -> bool {
    let search = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&search).any(|dir| dir.join(program).is_file())
}

/// The bytes of all files in a folder.
fn size(folder: &Path) -> u64 {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    entries
        .map(|entry| match entry.metadata() {
            Ok(about) if about.is_dir() => size(&entry.path()),
            Ok(about) => about.len(),
            Err(_) => 0,
        })
        .sum()
}

fn megabytes(bytes: u64) -> String {
    match bytes {
        0..10_000_000 => format!("{:.1} MB", bytes as f64 / 1e6),
        _ => format!("{} MB", (bytes as f64 / 1e6).round()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("sidekick-voice-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn fill(folder: &Path) {
        for part in &PARTS {
            let dir = folder.join(part.folder);
            fs::create_dir_all(&dir).unwrap();
            for name in part.keep.iter().chain(part.keep.is_empty().then_some(&part.file)) {
                fs::write(dir.join(Path::new(name).file_name().unwrap()), "x").unwrap();
            }
        }
        fs::write(folder.join(ABOUT), about()).unwrap();
    }

    #[test]
    fn only_a_whole_set_counts() {
        let dir = scratch("whole");
        assert!(!is_whole(&dir));
        fill(&dir);
        assert!(is_whole(&dir));
        assert_eq!(size(&dir), 15 + about().len() as u64);
        fs::remove_file(dir.join("lib/libonnxruntime.so")).unwrap();
        assert!(!is_whole(&dir));
        fill(&dir);
        fs::write(dir.join(ABOUT), "Sidekick voice files, set 0\n").unwrap();
        assert!(!is_whole(&dir));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_wrong_file_is_never_unpacked() {
        let dir = scratch("wrong");
        let archives = dir.join("archives");
        fs::create_dir(&archives).unwrap();
        for part in &PARTS {
            fs::write(archives.join(part.file), "not it").unwrap();
            let new = Fresh::make(dir.join("new")).unwrap();
            let error = fetch(part, &new.0, Some(&archives)).unwrap_err();
            assert!(error.to_string().contains("checksum"), "{error}");
            assert_eq!(fs::read_dir(&new.0).unwrap().count(), 0);
        }
        assert!(!dir.join("new").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    #[ignore = "uses the network"]
    fn the_smallest_part_can_be_downloaded() {
        let dir = scratch("download");
        fetch(&PARTS[3], &dir, None).unwrap();
        assert_eq!(size(&dir), PARTS[3].bytes);
        assert!(dir.join("pauses/silero_vad.onnx").is_file());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_checksum_is_the_usual_one() {
        let dir = scratch("sum");
        fs::write(dir.join("abc"), "abc").unwrap();
        let sum = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(checksum(&dir.join("abc")).unwrap(), sum);
        assert!(checksum(&dir.join("none")).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn sizes_are_told_in_megabytes() {
        assert_eq!(megabytes(643_854), "0.6 MB");
        assert_eq!(megabytes(128_774_318), "129 MB");
        let all: u64 = PARTS.iter().map(|part| part.bytes).sum();
        assert_eq!(megabytes(all), "286 MB");
    }
}
