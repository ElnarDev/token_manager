//! Lee la cuota de Kiro desde el log local del IDE (q-client.log), donde Kiro
//! registra la respuesta de GetUsageLimits. No usa tokens ni red.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KiroUsage {
    pub plan: String,
    pub used: f64,
    pub limit: f64,
    pub reset_date: Option<String>,
    pub updated_at: String,
}

fn logs_root() -> Result<PathBuf, String> {
    dirs::data_dir()
        .map(|d| d.join("Kiro").join("logs"))
        .ok_or_else(|| "No se pudo resolver la carpeta de datos del usuario".to_string())
}

fn collect_logs(dir: &Path, depth: usize, out: &mut Vec<(SystemTime, PathBuf)>) {
    if depth > 6 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_logs(&path, depth + 1, out);
        } else if path.file_name().is_some_and(|n| n == "q-client.log") {
            if let Ok(modified) = entry.metadata().and_then(|m| m.modified()) {
                out.push((modified, path));
            }
        }
    }
}

fn parse_line(line: &str) -> Option<KiroUsage> {
    if !line.contains("GetUsageLimitsCommand") {
        return None;
    }
    let json_start = line.find('{')?;
    let value: Value = serde_json::from_str(&line[json_start..]).ok()?;
    let output = value.get("output")?;
    let item = output.get("usageBreakdownList")?.as_array()?.first()?;
    let used = item
        .get("currentUsageWithPrecision")
        .or_else(|| item.get("currentUsage"))?
        .as_f64()?;
    let limit = item
        .get("usageLimitWithPrecision")
        .or_else(|| item.get("usageLimit"))?
        .as_f64()?;
    let reset_date = output
        .get("nextDateReset")
        .or_else(|| item.get("nextDateReset"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let plan = output
        .pointer("/subscriptionInfo/subscriptionTitle")
        .and_then(Value::as_str)
        .unwrap_or("Kiro")
        .to_string();
    // El log empieza con "AAAA-MM-DD HH:MM:SS.mmm".
    let updated_at = line[..json_start].trim().chars().take(19).collect();
    Some(KiroUsage { plan, used, limit, reset_date, updated_at })
}

pub fn get_usage() -> Result<KiroUsage, String> {
    let root = logs_root()?;
    let mut files = Vec::new();
    collect_logs(&root, 0, &mut files);
    files.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, path) in files {
        let Ok(raw) = fs::read_to_string(&path) else { continue };
        if let Some(usage) = raw.lines().rev().find_map(parse_line) {
            return Ok(usage);
        }
    }
    Err(format!(
        "No se encontró ninguna consulta de cuota en los logs de Kiro ({}). Abre Kiro para que la registre.",
        root.display()
    ))
}
