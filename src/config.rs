//! Persistent user config at %APPDATA%\Prism\config.json (no secrets).

use crate::model::RepoSet;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Selected repos, "owner/name".
    pub repos: RepoSet,
    pub refresh_minutes: u64,
    /// Owner groups order set by dragging (lowercase logins), shared by all tabs.
    pub group_order: Vec<String>,
    /// "Revisar com IA" (review tab).
    pub review: crate::review::ReviewConfig,
    /// ClickUp side (the token is in the Credential Manager, not here).
    pub clickup: crate::clickup::ClickUpConfig,
    /// Developer Hub vault.
    pub hub: crate::hub::HubConfig,
    /// Night bot of the YouTube system (docs/SPEC-youtube.md).
    pub youtube: crate::youtube::YoutubeConfig,
}

/// A system of the panel, opened from the Home (H1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Source {
    GitHub,
    ClickUp,
    Reminders,
    Hub,
    YouTube,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            repos: RepoSet::new(),
            refresh_minutes: 5,
            group_order: Vec::new(),
            review: Default::default(),
            clickup: Default::default(),
            hub: Default::default(),
            youtube: Default::default(),
        }
    }
}

/// New persisted order after a drag: the visible owners in their new order first,
/// then the other previously known owners (lowercase logins).
pub fn merge_order(saved: &[String], visible: &[String]) -> Vec<String> {
    let vis: Vec<String> = visible.iter().map(|s| s.to_lowercase()).collect();
    let rest = saved.iter().map(|s| s.to_lowercase()).filter(|o| !vis.contains(o));
    vis.iter().cloned().chain(rest).collect()
}

fn app_data_path(app: &str) -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join(app).join("config.json"))
}

pub fn default_path() -> Option<PathBuf> {
    app_data_path("Prism")
}

impl Config {
    /// Falls back to the pre-rename location (%APPDATA%\ghWidget) once.
    pub fn load() -> Self {
        match default_path() {
            Some(p) if p.exists() => Self::load_from(&p),
            _ => app_data_path("ghWidget").map(|p| Self::load_from(&p)).unwrap_or_default(),
        }
    }

    pub fn save(&self) -> Result<(), String> {
        let p = default_path().ok_or("APPDATA não definido")?;
        self.save_to(&p)
    }

    /// Missing or invalid file falls back to defaults.
    pub fn load_from(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("Erro ao criar pasta de config: {e}"))?;
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(path, json).map_err(|e| format!("Erro ao salvar config: {e}"))
    }

    pub fn refresh_interval(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.refresh_minutes.max(1) * 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_defaults() {
        let dir = std::env::temp_dir().join(format!("prism-test-{}", std::process::id()));
        let path = dir.join("config.json");
        assert_eq!(Config::load_from(&path), Config::default());

        let mut c = Config::default();
        c.repos.insert("octo/hello".into());
        c.refresh_minutes = 10;
        c.save_to(&path).unwrap();
        assert_eq!(Config::load_from(&path), c);

        std::fs::write(&path, "not json").unwrap();
        assert_eq!(Config::load_from(&path), Config::default());

        std::fs::write(&path, r#"{"repos":["a/b"]}"#).unwrap();
        assert_eq!(Config::load_from(&path).refresh_minutes, 5);

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn merge_order_keeps_hidden_owners() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(merge_order(&[], &s(&["Ten", "me"])), s(&["ten", "me"]));
        // owners not visible now keep their place after the visible ones
        assert_eq!(merge_order(&s(&["zeta", "ACME"]), &s(&["me", "acme"])), s(&["me", "acme", "zeta"]));
    }

    #[test]
    fn interval_has_floor() {
        let c = Config { refresh_minutes: 0, ..Default::default() };
        assert_eq!(c.refresh_interval().as_secs(), 60);
    }
}
