use crate::models::{default_catalog, AppConfig};
use std::fs;
use std::path::PathBuf;

fn config_path() -> Result<PathBuf, String> {
    let root = dirs::data_dir().ok_or_else(|| "No se pudo resolver la carpeta de datos del usuario".to_string())?;
    Ok(root.join("TokenManager").join("config.json"))
}

pub fn load_config() -> Result<AppConfig, String> {
    let path = config_path()?;
    if !path.exists() {
        return Ok(AppConfig::default());
    }
    let raw = fs::read_to_string(&path).map_err(|e| format!("No se pudo leer {}: {}", path.display(), e))?;
    let mut config: AppConfig = serde_json::from_str(&raw).unwrap_or_default();
    if config.catalog.is_empty() {
        config.catalog = default_catalog();
    }
    Ok(config)
}

pub fn save_config(config: &AppConfig) -> Result<(), String> {
    let path = config_path()?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("No se pudo crear {}: {}", parent.display(), e))?;
    }
    let raw = serde_json::to_string_pretty(config).map_err(|e| e.to_string())?;
    fs::write(&path, raw).map_err(|e| format!("No se pudo escribir {}: {}", path.display(), e))
}
