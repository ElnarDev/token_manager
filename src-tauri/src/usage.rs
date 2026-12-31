use crate::config::load_config;
use crate::models::{ModelUsage, Overview, Totals};
use chrono::{DateTime, Datelike, Duration, NaiveDate, Utc};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, Row};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

const NOTICE: &str = "OpenCode no publica el límite de los modelos gratuitos: es una cuota dinámica por IP compartida entre todos los modelos free y se reinicia a las 00:00 UTC. Los valores son estimados y configurables.";

fn json_i64(value: Option<&Value>) -> i64 {
    match value {
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0),
        Some(Value::String(s)) => s.parse().unwrap_or(0),
        _ => 0,
    }
}

fn json_f64(value: Option<&Value>) -> f64 {
    match value {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::String(s)) => s.parse().unwrap_or(0.0),
        _ => 0.0,
    }
}

pub fn db_path() -> Result<PathBuf, String> {
    if let Ok(path) = std::env::var("OPENCODE_DB") {
        if !path.trim().is_empty() {
            return Ok(PathBuf::from(path));
        }
    }

    if let Ok(output) = Command::new("opencode").args(["db", "path"]).output() {
        if output.status.success() {
            let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !path.is_empty() && Path::new(&path).exists() {
                return Ok(PathBuf::from(path));
            }
        }
    }

    if let Some(home) = dirs::home_dir() {
        let path = home.join(".local").join("share").join("opencode").join("opencode.db");
        if path.exists() {
            return Ok(path);
        }
    }

    if let Some(data) = dirs::data_dir() {
        let path = data.join("opencode").join("opencode.db");
        if path.exists() {
            return Ok(path);
        }
    }

    Err("No se encontró la base de datos de OpenCode".into())
}

fn open_db(path: &Path) -> Result<Connection, String> {
    Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| format!("No se pudo abrir {}: {}", path.display(), e))
}

struct Range {
    from: i64,
    to: i64,
    session_id: Option<String>,
}

fn start_of_day(date: NaiveDate) -> i64 {
    date.and_hms_opt(0, 0, 0)
        .map(|dt| DateTime::<Utc>::from_naive_utc_and_offset(dt, Utc).timestamp_millis())
        .unwrap_or(0)
}

fn day_range() -> Range {
    let now = Utc::now();
    let today = now.date_naive();
    Range {
        from: start_of_day(today),
        to: now.timestamp_millis(),
        session_id: None,
    }
}

fn session_range(conn: &Connection) -> Result<Range, String> {
    let now = Utc::now();
    let session_id: Option<String> = conn
        .query_row(
            "SELECT id FROM session ORDER BY time_updated DESC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    Ok(Range {
        from: 0,
        to: now.timestamp_millis(),
        session_id,
    })
}

fn resolve_range(period: &str, conn: &Connection) -> Result<Range, String> {
    match period {
        "session" => session_range(conn),
        "week" => {
            let now = Utc::now();
            let today = now.date_naive();
            let offset = today.weekday().num_days_from_monday() as i64;
            let monday = today - Duration::days(offset);
            Ok(Range {
                from: start_of_day(monday),
                to: now.timestamp_millis(),
                session_id: None,
            })
        }
        "month" => {
            let now = Utc::now();
            let today = now.date_naive();
            let first = NaiveDate::from_ymd_opt(today.year(), today.month(), 1)
                .ok_or_else(|| "No se pudo calcular el inicio del mes".to_string())?;
            Ok(Range {
                from: start_of_day(first),
                to: now.timestamp_millis(),
                session_id: None,
            })
        }
        _ => Ok(day_range()),
    }
}

fn row_pair(row: &Row<'_>) -> rusqlite::Result<(String, String)> {
    Ok((row.get(0)?, row.get(1)?))
}

fn aggregate(conn: &Connection, range: &Range) -> Result<HashMap<String, Totals>, String> {
    let mut result: HashMap<String, Totals> = HashMap::new();
    let sql = if range.session_id.is_some() {
        "SELECT p.data AS part_data, m.data AS message_data
         FROM part p JOIN message m ON m.id = p.message_id
         WHERE json_extract(p.data, '$.type') = 'step-finish'
           AND p.time_created >= ?1 AND p.time_created < ?2
           AND p.session_id = ?3"
    } else {
        "SELECT p.data AS part_data, m.data AS message_data
         FROM part p JOIN message m ON m.id = p.message_id
         WHERE json_extract(p.data, '$.type') = 'step-finish'
           AND p.time_created >= ?1 AND p.time_created < ?2"
    };

    let mut stmt = conn.prepare(sql).map_err(|e| e.to_string())?;
    let rows = if let Some(session_id) = &range.session_id {
        stmt.query_map(params![range.from, range.to, session_id], row_pair)
    } else {
        stmt.query_map(params![range.from, range.to], row_pair)
    }
    .map_err(|e| e.to_string())?;

    for row in rows {
        let (part_data, message_data) = row.map_err(|e| e.to_string())?;
        let part: Value = serde_json::from_str(&part_data).unwrap_or(Value::Null);
        let message: Value = serde_json::from_str(&message_data).unwrap_or(Value::Null);
        let tokens = part.get("tokens");
        let input = json_i64(tokens.and_then(|t| t.get("input")));
        let output = json_i64(tokens.and_then(|t| t.get("output")));
        let reasoning = json_i64(tokens.and_then(|t| t.get("reasoning")));
        let cache = tokens.and_then(|t| t.get("cache"));
        let cache_read = json_i64(cache.and_then(|c| c.get("read")));
        let cache_write = json_i64(cache.and_then(|c| c.get("write")));
        let cost = json_f64(part.get("cost"));
        let model_id = message
            .get("modelID")
            .and_then(Value::as_str)
            .unwrap_or("desconocido")
            .to_string();
        let entry = result.entry(model_id).or_default();
        entry.add(input, output, reasoning, cache_read, cache_write, cost);
    }

    Ok(result)
}

fn is_free(model_id: &str, catalog_free: bool) -> bool {
    catalog_free || model_id.ends_with("-free") || model_id == "big-pickle"
}

pub fn get_overview(period: &str) -> Result<Overview, String> {
    let config = load_config()?;
    let path = db_path()?;
    let conn = open_db(&path)?;
    let range = resolve_range(period, &conn)?;
    let today = day_range();
    let usage = aggregate(&conn, &range)?;
    let today_usage = aggregate(&conn, &today)?;

    let mut total = Totals::default();
    let mut models: Vec<ModelUsage> = usage
        .into_iter()
        .map(|(model_id, totals)| {
            let catalog_model = config.catalog.iter().find(|m| m.id == model_id);
            let name = catalog_model
                .map(|m| m.name.clone())
                .unwrap_or_else(|| model_id.clone());
            let provider = catalog_model
                .map(|m| m.provider.clone())
                .unwrap_or_else(|| "opencode".into());
            let configured = config.models.get(&model_id).cloned().unwrap_or_default();
            let limit = if configured.enabled && configured.daily_requests > 0 {
                configured.daily_requests
            } else {
                config.pool_daily_requests
            };
            total.requests += totals.requests;
            total.input += totals.input;
            total.output += totals.output;
            total.reasoning += totals.reasoning;
            total.cache_read += totals.cache_read;
            total.cache_write += totals.cache_write;
            total.total += totals.total;
            total.cost += totals.cost;
            ModelUsage::from(model_id, name, provider, totals, limit)
        })
        .collect();
    models.sort_by_key(|m| std::cmp::Reverse(m.usage.requests));

    let mut pool_totals = Totals::default();
    for (model_id, totals) in today_usage {
        let catalog_free = config
            .catalog
            .iter()
            .find(|m| m.id == model_id)
            .map(|m| m.free)
            .unwrap_or(false);
        if is_free(&model_id, catalog_free) {
            pool_totals.requests += totals.requests;
            pool_totals.input += totals.input;
            pool_totals.output += totals.output;
            pool_totals.reasoning += totals.reasoning;
            pool_totals.cache_read += totals.cache_read;
            pool_totals.cache_write += totals.cache_write;
            pool_totals.total += totals.total;
            pool_totals.cost += totals.cost;
        }
    }
    let pool = ModelUsage::from(
        "pool-free".into(),
        "Pool gratuito compartido".into(),
        "opencode".into(),
        pool_totals,
        config.pool_daily_requests,
    );

    let now = Utc::now();
    let next_reset = (now.date_naive() + Duration::days(1))
        .and_hms_opt(0, 0, 0)
        .map(|dt| DateTime::<Utc>::from_naive_utc_and_offset(dt, Utc).to_rfc3339());

    Ok(Overview {
        period: period.to_string(),
        from: chrono::DateTime::<Utc>::from_timestamp_millis(range.from)
            .map(|d| d.to_rfc3339())
            .unwrap_or_default(),
        to: chrono::DateTime::<Utc>::from_timestamp_millis(range.to)
            .map(|d| d.to_rfc3339())
            .unwrap_or_default(),
        next_reset,
        session_id: range.session_id,
        totals: total,
        models,
        pool,
        db_path: path.display().to_string(),
        notice: NOTICE.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_today_usage() {
        let overview = get_overview("day").expect("debe leer la base de datos de OpenCode");
        assert!(!overview.db_path.is_empty());
        assert!(overview.totals.requests >= 0);
        assert!(overview.pool.limit_requests > 0);
    }
}
