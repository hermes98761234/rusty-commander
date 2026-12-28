use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub fn config_dir() -> PathBuf {
    std::env::var_os("RCMD_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| dirs::config_dir().map(|d| d.join("rcmd")))
        .unwrap_or_else(|| PathBuf::from(".rcmd"))
}

/// `key=value` lines: what "Save setup" writes.
#[derive(Default)]
pub struct Settings(BTreeMap<String, String>);

impl Settings {
    pub fn load(dir: &Path) -> Settings {
        let text = fs::read_to_string(dir.join("setup.ini")).unwrap_or_default();
        Settings(
            text.lines()
                .filter_map(|l| l.split_once('='))
                .map(|(k, v)| (k.into(), v.into()))
                .collect(),
        )
    }

    pub fn save(&self, dir: &Path) -> io::Result<()> {
        fs::create_dir_all(dir)?;
        let text: String = self.0.iter().map(|(k, v)| format!("{k}={v}\n")).collect();
        fs::write(dir.join("setup.ini"), text)
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).map(String::as_str)
    }

    pub fn flag(&self, key: &str, default: bool) -> bool {
        self.get(key).map_or(default, |v| v == "true")
    }

    pub fn set(&mut self, key: &str, value: impl ToString) {
        self.0.insert(key.into(), value.to_string());
    }
}
