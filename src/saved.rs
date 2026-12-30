//! What was chosen in her menu. The config file belongs to the user, so it is kept elsewhere.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::config::xdg_dir;

#[derive(Debug, Deserialize, Serialize)]
struct Saved<T> {
    /// The first version kept only her height.
    #[serde(alias = "height")]
    chosen: T,
    /// What the config said then. Once it says something else, that counts again.
    configured: T,
}

/// Each setting has a file of its own.
fn file(name: &str) -> Option<PathBuf> {
    xdg_dir("XDG_STATE_HOME", ".local/state").map(|dir| dir.join(format!("sidekick/{name}.json")))
}

/// What was chosen in the menu and is still good, else what is configured.
pub fn get<T>(name: &str, configured: T, good: impl Fn(&T) -> bool) -> T
where
    T: DeserializeOwned + PartialEq,
{
    file(name).and_then(|file| read(&file, &configured)).filter(good).unwrap_or(configured)
}

fn read<T: DeserializeOwned + PartialEq>(file: &Path, configured: &T) -> Option<T> {
    let saved: Saved<T> = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    (saved.configured == *configured).then_some(saved.chosen)
}

pub fn keep<T: Serialize>(name: &str, chosen: T, configured: T) -> Result<()> {
    write(&file(name).context("no home folder")?, &Saved { chosen, configured })
}

fn write<T: Serialize>(file: &Path, saved: &Saved<T>) -> Result<()> {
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
    use crate::config::Activity;

    #[test]
    fn a_new_setting_beats_the_saved_one() {
        let dir = std::env::temp_dir().join(format!("sidekick-saved-{}", std::process::id()));
        let file = dir.join("deep/height.json");
        assert_eq!(read(&file, &160.0), None);
        write(&file, &Saved { chosen: 200.0, configured: 160.0 }).unwrap();
        assert_eq!(read(&file, &160.0), Some(200.0));
        assert_eq!(read(&file, &140.0), None);
        // As the first version wrote it.
        std::fs::write(&file, r#"{"height":180.0,"configured":160.0}"#).unwrap();
        assert_eq!(read(&file, &160.0), Some(180.0));
        std::fs::write(&file, "{").unwrap();
        assert_eq!(read(&file, &160.0), None);
        let saved = Saved { chosen: Activity::Lively, configured: Activity::Normal };
        write(&file, &saved).unwrap();
        assert_eq!(read(&file, &Activity::Normal), Some(Activity::Lively));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
