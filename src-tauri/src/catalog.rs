use crate::config::{load_config, save_config};
use crate::models::CatalogModel;
use chrono::Utc;
use serde_json::Value;
use std::time::Duration;

const MODELS_URL: &str = "https://opencode.ai/inference/v1/models";

fn as_i64(value: Option<&Value>) -> i64 {
    match value {
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0),
        Some(Value::String(s)) => s.parse().unwrap_or(0),
        _ => 0,
    }
}

fn as_f64(value: Option<&Value>) -> f64 {
    match value {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::String(s)) => s.parse().unwrap_or(0.0),
        _ => 0.0,
    }
}

fn to_model(value: &Value) -> CatalogModel {
    let id = value.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
    let name = value
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or(&id)
        .to_string();
    let provider = value
        .get("owned_by")
        .and_then(Value::as_str)
        .unwrap_or("opencode")
        .to_string();
    let limit = value.get("limit");
    let cost = value.get("cost").and_then(|c| c.get("text"));
    let price_input = as_f64(cost.and_then(|c| c.get("input")).and_then(|i| i.get("price")));
    let price_output = as_f64(cost.and_then(|c| c.get("output")).and_then(|o| o.get("price")));
    let free = price_input == 0.0 && price_output == 0.0 && (id.ends_with("-free") || id == "big-pickle");

    CatalogModel {
        id,
        name,
        provider,
        free,
        context: as_i64(limit.and_then(|l| l.get("context"))),
        max_input: as_i64(limit.and_then(|l| l.get("input"))),
        max_output: as_i64(limit.and_then(|l| l.get("output"))),
        price_input,
        price_output,
    }
}

pub async fn refresh_catalog() -> Result<usize, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent("token-manager/0.1")
        .build()
        .map_err(|e| e.to_string())?;

    let response = client
        .get(MODELS_URL)
        .send()
        .await
        .map_err(|e| format!("No se pudo consultar el catálogo: {e}"))?
        .error_for_status()
        .map_err(|e| format!("El catálogo devolvió un error: {e}"))?;

    let json: Value = response
        .json()
        .await
        .map_err(|e| format!("No se pudo interpretar el catálogo: {e}"))?;

    let empty = Vec::new();
    let mut models: Vec<CatalogModel> = json
        .get("data")
        .and_then(Value::as_array)
        .unwrap_or(&empty)
        .iter()
        .map(to_model)
        .collect();

    if models.is_empty() {
        return Err("El catálogo devolvió una lista vacía".into());
    }

    models.sort_by(|a, b| b.free.cmp(&a.free).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));

    let mut config = load_config()?;
    let count = models.len();
    config.catalog = models;
    config.catalog_updated_at = Some(Utc::now().to_rfc3339());
    save_config(&config)?;
    Ok(count)
}
