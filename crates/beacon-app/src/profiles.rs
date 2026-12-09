//! Profiles: whole sets of settings saved under a name. A profile is a
//! copy of the settings file, kept in a `profiles` folder beside it;
//! loading one puts it in the settings file's place.

use std::path::{Path, PathBuf};

/// What the settings were before the last profile was loaded.
pub const LAST: &str = "Last settings";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    /// Whether the settings are now exactly what this profile holds.
    pub in_use: bool,
}

/// Where the profiles of the settings file `config` are kept. A settings
/// file that is itself a profile shares the folder it is in.
pub fn dir_for(config: &Path) -> PathBuf {
    let parent = config.parent().unwrap_or(Path::new("."));
    if parent.file_name().is_some_and(|name| name == "profiles") { parent.to_path_buf() } else { parent.join("profiles") }
}

/// Why `name` cannot be a profile's name, if it cannot.
pub fn name_problem(name: &str) -> Option<&'static str> {
    if name.trim().is_empty() {
        Some("Give the profile a name.")
    } else if name.chars().count() > 60 {
        Some("A profile's name can be 60 characters at most.")
    } else if name.starts_with('.') || name.ends_with('.') || name.chars().any(|c| c.is_control() || "<>:\"/\\|?*".contains(c)) {
        Some("A profile's name cannot hold < > : \" / \\ | ? * or start or end with a dot.")
    } else {
        None
    }
}

fn file(dir: &Path, name: &str) -> Result<PathBuf, String> {
    match name_problem(name) {
        Some(problem) => Err(problem.to_string()),
        None => Ok(dir.join(format!("{}.toml", name.trim()))),
    }
}

/// The settings file's text; nothing when there is no file yet.
fn current(config: &Path) -> Result<String, String> {
    match std::fs::read_to_string(config) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!("Cannot read {}: {e}", config.display())),
    }
}

/// The profiles there are, by name, with the kept last settings at the end.
pub fn list(config: &Path) -> Vec<Profile> {
    let dir = dir_for(config);
    let now = current(config).ok();
    let Ok(entries) = std::fs::read_dir(&dir) else { return Vec::new() };
    let mut all: Vec<Profile> = entries
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let name = path.file_stem()?.to_str()?.to_string();
            let is_toml = path.extension().is_some_and(|x| x.eq_ignore_ascii_case("toml"));
            (is_toml && name_problem(&name).is_none()).then(|| Profile { in_use: now.is_some() && std::fs::read_to_string(&path).ok() == now, name })
        })
        .collect();
    all.sort_by_key(|p| (p.name == LAST, p.name.to_lowercase()));
    all
}

/// Keep the settings as they are now under `name`, over any profile of that name.
pub fn save(config: &Path, name: &str) -> Result<(), String> {
    let dir = dir_for(config);
    let to = file(&dir, name)?;
    let text = current(config)?;
    std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&to, text)).map_err(|e| format!("Cannot save {}: {e}", to.display()))
}

/// Make the profile `name` the settings. What the settings were is kept
/// as the profile [`LAST`]. `check` says what is wrong with a settings
/// text, so that a broken profile is not loaded. Returns the new text.
pub fn load(config: &Path, name: &str, check: impl Fn(&str) -> Result<(), String>) -> Result<String, String> {
    let dir = dir_for(config);
    let from = file(&dir, name)?;
    let text = std::fs::read_to_string(&from).map_err(|e| format!("Cannot read the profile {name}: {e}"))?;
    check(&text).map_err(|e| format!("The profile {name} has a mistake and was not loaded:\n{e}"))?;
    let before = current(config)?;
    if before != text {
        // The way back; loading it swaps the two.
        let _ = std::fs::write(dir.join(format!("{LAST}.toml")), &before);
    }
    if let Some(parent) = config.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    std::fs::write(config, &text).map_err(|e| format!("Cannot save {}: {e}", config.display()))?;
    Ok(text)
}

pub fn delete(config: &Path, name: &str) -> Result<(), String> {
    let at = file(&dir_for(config), name)?;
    std::fs::remove_file(&at).map_err(|e| format!("Cannot delete {}: {e}", at.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_are_saved_loaded_and_deleted() {
        let home = std::env::temp_dir().join(format!("beacon-profiles-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let config = home.join("config.toml");
        let names = |config: &Path| list(config).into_iter().map(|p| (p.name, p.in_use)).collect::<Vec<_>>();
        let ok = |_: &str| Ok(());
        assert!(names(&config).is_empty());

        // With no settings file yet, a profile holds the defaults.
        save(&config, "Plain").unwrap();
        std::fs::write(&config, "[font]\nsize = 18\n").unwrap();
        save(&config, "Big text").unwrap();
        assert_eq!(names(&config), [("Big text".to_string(), true), ("Plain".to_string(), false)]);

        // Loading replaces the settings, and keeps what they were.
        assert_eq!(load(&config, "Plain", ok).unwrap(), "");
        assert_eq!(std::fs::read_to_string(&config).unwrap(), "");
        assert_eq!(names(&config), [("Big text".to_string(), false), ("Plain".to_string(), true), (LAST.to_string(), false)]);
        // The way back swaps the two.
        assert_eq!(load(&config, LAST, ok).unwrap(), "[font]\nsize = 18\n");
        assert_eq!(std::fs::read_to_string(dir_for(&config).join(format!("{LAST}.toml"))).unwrap(), "");

        // A broken profile is refused and nothing changes.
        std::fs::write(dir_for(&config).join("Broken.toml"), "size = = 1").unwrap();
        assert!(load(&config, "Broken", |_| Err("line 1".into())).unwrap_err().contains("was not loaded"));
        assert_eq!(std::fs::read_to_string(&config).unwrap(), "[font]\nsize = 18\n");
        assert!(load(&config, "No such", ok).is_err());

        // Saving over a profile updates it; deleting removes it.
        std::fs::write(&config, "[font]\nsize = 20\n").unwrap();
        save(&config, "Big text").unwrap();
        assert!(names(&config).contains(&("Big text".to_string(), true)));
        delete(&config, "Plain").unwrap();
        assert!(!names(&config).iter().any(|(name, _)| name == "Plain"));
        assert!(delete(&config, "Plain").is_err());

        // Names that would leave the folder, or that Windows refuses, are not taken.
        for bad in ["", "  ", "..", r"..\config", "a/b", "what?", ".hidden", "ends."] {
            assert!(save(&config, bad).is_err(), "{bad:?}");
        }
        // A settings file that is itself a profile shares its folder.
        assert_eq!(dir_for(&dir_for(&config).join("Big text.toml")), dir_for(&config));
        let _ = std::fs::remove_dir_all(&home);
    }
}
