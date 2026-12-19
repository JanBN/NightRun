//! Persistent configuration storage under `%APPDATA%\NightPorts`.
//! Overridable via `NIGHTPORTS_CONFIG_DIR` for portable mode and unit tests.
use crate::model::{DevServiceConfig, ServiceViewConfig};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub const SERVICES_FILE: &str = "services.json";
pub const SERVICES_VIEW_FILE: &str = "services_view.json";
pub const FAVORITES_FILE: &str = "favorites.json";

/// Returns the configuration folder path (`NIGHTPORTS_CONFIG_DIR` overrides `%APPDATA%\NightPorts`).
pub fn config_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("NIGHTPORTS_CONFIG_DIR") {
        let p = PathBuf::from(dir);
        if !p.as_os_str().is_empty() {
            return Some(p);
        }
    }
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("NightPorts"))
}

/// Atomically write JSON content into a file inside `dir`.
pub fn write_json_to<T: Serialize + ?Sized>(dir: &Path, name: &str, value: &T) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("Failed to create config dir: {e}"))?;
    let json = serde_json::to_string_pretty(value).map_err(|e| format!("JSON serialize error: {e}"))?;
    let target = dir.join(name);
    let temp = dir.join(format!("{name}.tmp"));
    std::fs::write(&temp, json).map_err(|e| format!("Failed to write {}: {e}", temp.display()))?;
    std::fs::rename(&temp, &target).map_err(|e| {
        let _ = std::fs::remove_file(&temp);
        format!("Failed to replace {}: {e}", target.display())
    })
}

/// Read and deserialize JSON from `dir/name`. Returns `None` if missing or invalid
/// (backing up unreadable files instead of silently overwriting them).
pub fn read_json_from<T: DeserializeOwned>(dir: &Path, name: &str) -> Option<T> {
    let path = dir.join(name);
    let raw = std::fs::read_to_string(&path).ok()?;
    match serde_json::from_str(&raw) {
        Ok(value) => Some(value),
        Err(_) => {
            let _ = std::fs::rename(&path, path.with_extension("json.bak"));
            None
        }
    }
}

pub fn write_json<T: Serialize + ?Sized>(name: &str, value: &T) -> Result<(), String> {
    let dir = config_dir().ok_or_else(|| "Could not determine config directory".to_string())?;
    write_json_to(&dir, name, value)
}

pub fn read_json<T: DeserializeOwned>(name: &str) -> Option<T> {
    let dir = config_dir()?;
    read_json_from(&dir, name)
}

pub fn load_services_from(dir: &Path) -> Vec<DevServiceConfig> {
    read_json_from(dir, SERVICES_FILE).unwrap_or_default()
}

pub fn save_services_to(dir: &Path, services: &[DevServiceConfig]) -> Result<(), String> {
    write_json_to(dir, SERVICES_FILE, services)
}

pub fn load_services() -> Vec<DevServiceConfig> {
    read_json(SERVICES_FILE).unwrap_or_default()
}

pub fn save_services(services: &[DevServiceConfig]) -> Result<(), String> {
    write_json(SERVICES_FILE, services)
}

pub fn load_services_view_from(dir: &Path) -> ServiceViewConfig {
    read_json_from(dir, SERVICES_VIEW_FILE).unwrap_or_default()
}

pub fn save_services_view_to(dir: &Path, view: &ServiceViewConfig) -> Result<(), String> {
    write_json_to(dir, SERVICES_VIEW_FILE, view)
}

pub fn load_services_view() -> ServiceViewConfig {
    read_json(SERVICES_VIEW_FILE).unwrap_or_default()
}

pub fn save_services_view(view: &ServiceViewConfig) -> Result<(), String> {
    write_json(SERVICES_VIEW_FILE, view)
}

pub fn load_favorites_from(dir: &Path) -> Option<HashSet<u16>> {
    read_json_from(dir, FAVORITES_FILE)
}

pub fn save_favorites_to(dir: &Path, ports: &HashSet<u16>) -> Result<(), String> {
    let mut sorted: Vec<u16> = ports.iter().copied().collect();
    sorted.sort_unstable();
    write_json_to(dir, FAVORITES_FILE, &sorted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ServiceColor;

    fn temp_test_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "nightports_cfg_test_{tag}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn services_roundtrip_persistence() {
        let dir = temp_test_dir("services");
        let services = vec![
            DevServiceConfig {
                id: "svc_1".into(),
                name: "Frontend".into(),
                command: "npm run dev".into(),
                working_dir: r"C:\projects\web".into(),
                expected_port: Some(5173),
                auto_restart: true,
                group: "Web".into(),
                color: ServiceColor::Teal,
                runner: crate::model::ServiceRunner::Node,
                ..Default::default()
            },
            DevServiceConfig {
                id: "svc_2".into(),
                name: "API".into(),
                command: "cargo run".into(),
                working_dir: r"C:\projects\api".into(),
                expected_port: Some(8080),
                auto_restart: false,
                group: "Backend".into(),
                color: ServiceColor::Purple,
                runner: crate::model::ServiceRunner::Auto,
                ..Default::default()
            },
        ];
        save_services_to(&dir, &services).expect("save should succeed");
        let loaded = load_services_from(&dir);
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[0].name, "Frontend");
        assert_eq!(loaded[0].expected_port, Some(5173));
        assert!(loaded[0].auto_restart);
        assert_eq!(loaded[0].color, ServiceColor::Teal);
        assert_eq!(loaded[1].command, "cargo run");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn favorites_roundtrip_persistence() {
        let dir = temp_test_dir("favs");
        let mut favs = HashSet::new();
        favs.insert(3000);
        favs.insert(5432);
        favs.insert(8080);
        save_favorites_to(&dir, &favs).expect("save favorites");
        let loaded = load_favorites_from(&dir).expect("load favorites");
        assert_eq!(loaded, favs);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupted_json_is_backed_up_and_returns_none() {
        let dir = temp_test_dir("corrupt");
        std::fs::create_dir_all(&dir).unwrap();
        let bad_path = dir.join(SERVICES_FILE);
        std::fs::write(&bad_path, "{ not valid json").unwrap();
        let res: Option<Vec<DevServiceConfig>> = read_json_from(&dir, SERVICES_FILE);
        assert!(res.is_none());
        assert!(!bad_path.exists());
        assert!(dir.join("services.json.bak").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
