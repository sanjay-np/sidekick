//! The size chosen in her menu. The config file belongs to the user, so it is kept elsewhere.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::config::{MAX_HEIGHT, MIN_HEIGHT, xdg_dir};

#[derive(Debug, Deserialize, Serialize)]
struct Saved {
    height: f64,
    /// What the config said then. Once it says something else, that counts again.
    configured: f64,
}

fn file() -> Option<PathBuf> {
    xdg_dir("XDG_STATE_HOME", ".local/state").map(|dir| dir.join("sidekick/height.json"))
}

/// Her height: the one chosen in the menu, else the configured one.
pub fn height(configured: f64) -> f64 {
    file().and_then(|file| read(&file, configured)).unwrap_or(configured)
}

fn read(file: &Path, configured: f64) -> Option<f64> {
    let saved: Saved = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    let good = saved.configured == configured && (MIN_HEIGHT..=MAX_HEIGHT).contains(&saved.height);
    good.then_some(saved.height)
}

pub fn keep_height(height: f64, configured: f64) -> Result<()> {
    write(&file().context("no home folder")?, &Saved { height, configured })
}

fn write(file: &Path, saved: &Saved) -> Result<()> {
    let dir = file.parent().context("no folder")?;
    std::fs::create_dir_all(dir).with_context(|| format!("cannot make {}", dir.display()))?;
    // Never leave half a file behind.
    let new = file.with_extension("new");
    std::fs::write(&new, serde_json::to_vec(saved)?)
        .and_then(|()| std::fs::rename(&new, file))
        .with_context(|| format!("cannot write {}", file.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_setting_beats_the_saved_size() {
        let dir = std::env::temp_dir().join(format!("sidekick-saved-{}", std::process::id()));
        let file = dir.join("deep/height.json");
        assert_eq!(read(&file, 160.0), None);
        write(&file, &Saved { height: 200.0, configured: 160.0 }).unwrap();
        assert_eq!(read(&file, 160.0), Some(200.0));
        assert_eq!(read(&file, 140.0), None);
        write(&file, &Saved { height: 5000.0, configured: 160.0 }).unwrap();
        assert_eq!(read(&file, 160.0), None);
        std::fs::write(&file, "{").unwrap();
        assert_eq!(read(&file, 160.0), None);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
