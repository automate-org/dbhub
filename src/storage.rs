use std::path::PathBuf;

use crate::db::ConnectionConfig;

fn config_dir() -> PathBuf {
    if let Ok(config_home) = std::env::var("XDG_CONFIG_HOME")
        && !config_home.trim().is_empty()
    {
        return PathBuf::from(config_home).join("dbhub");
    }

    if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        return PathBuf::from(home).join(".config").join("dbhub");
    }

    PathBuf::from(".")
}

pub fn config_path() -> PathBuf {
    config_dir().join("connections.json")
}

fn settings_path() -> PathBuf {
    config_dir().join("settings.json")
}

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct Settings {
    #[serde(default)]
    language: Option<String>,
}

pub fn load_language() -> Option<String> {
    let text = std::fs::read_to_string(settings_path()).ok()?;
    let settings: Settings = serde_json::from_str(&text).ok()?;
    settings.language
}

pub fn save_language(language: &str) -> std::io::Result<()> {
    let path = settings_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let settings = Settings {
        language: Some(language.to_string()),
    };
    let json = serde_json::to_string_pretty(&settings).map_err(std::io::Error::other)?;
    std::fs::write(path, json)
}

pub fn load_connections() -> Vec<ConnectionConfig> {
    match std::fs::read_to_string(config_path()) {
        Ok(text) => serde_json::from_str(&text).unwrap_or_default(),
        Err(_) => Vec::new(),
    }
}

pub fn save_connections(connections: &[ConnectionConfig]) -> std::io::Result<()> {
    let path = config_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(connections).map_err(std::io::Error::other)?;
    std::fs::write(path, json)
}
