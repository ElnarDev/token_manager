use chrono::{Datelike, Duration, NaiveDate, Utc};
use keyring::Entry;
use reqwest::{Client, StatusCode};
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::time::Duration as StdDuration;

const KEYRING_SERVICE: &str = "com.iatec.tokenmanager";
const KEYRING_USER: &str = "github-token";
const API_ROOT: &str = "https://api.github.com";

#[derive(Debug, Clone, Serialize)]
pub struct ModelCreditUsage {
    pub model: String,
    pub credits: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct CopilotUsage {
    pub username: String,
    pub period: String,
    pub period_from: String,
    pub period_to: String,
    pub cycle_from: String,
    pub cycle_to: String,
    pub period_supported: bool,
    pub period_models: Vec<ModelCreditUsage>,
    pub monthly_models: Vec<ModelCreditUsage>,
}

fn keyring_entry() -> Result<Entry, String> {
    Entry::new(KEYRING_SERVICE, KEYRING_USER)
        .map_err(|e| format!("No se pudo acceder al almacén seguro: {e}"))
}

fn get_token() -> Result<String, String> {
    keyring_entry()?
        .get_password()
        .map_err(|e| format!("No hay un token de GitHub guardado o no se pudo leer: {e}"))
}

pub fn is_connected() -> Result<bool, String> {
    match keyring_entry()?.get_password() {
        Ok(_) => Ok(true),
        Err(keyring::Error::NoEntry) => Ok(false),
        Err(error) => Err(format!(
            "No se pudo comprobar la conexión de GitHub en el almacén seguro: {error}"
        )),
    }
}

fn client() -> Result<Client, String> {
    Client::builder()
        .user_agent("TokenManager/0.1.0")
        .timeout(StdDuration::from_secs(15))
        .default_headers({
            let mut headers = reqwest::header::HeaderMap::new();
            headers.insert(
                reqwest::header::ACCEPT,
                reqwest::header::HeaderValue::from_static("application/vnd.github+json"),
            );
            headers.insert(
                "X-GitHub-Api-Version",
                reqwest::header::HeaderValue::from_static("2026-03-10"),
            );
            headers
        })
        .build()
        .map_err(|e| format!("No se pudo preparar la conexión con GitHub: {e}"))
}

fn status_error(status: StatusCode, action: &str) -> String {
    match status {
        StatusCode::UNAUTHORIZED => "GitHub rechazó el token. Comprueba que sea válido.".into(),
        StatusCode::FORBIDDEN => format!(
            "GitHub no permitió {action} (403). Comprueba que el token tenga acceso de lectura a facturación y que GitHub publique estos datos para tu plan."
        ),
        StatusCode::NOT_FOUND => {
            "GitHub no ofrece el reporte de créditos para esta cuenta (404); puede que el plan Student no exponga este uso por la API.".into()
        }
        _ => format!("GitHub devolvió HTTP {status} al {action}."),
    }
}

async fn request_json(
    client: &Client,
    token: &str,
    url: &str,
    action: &str,
) -> Result<Value, String> {
    let response = client
        .get(url)
        .bearer_auth(token)
        .send()
        .await
        .map_err(|e| format!("No se pudo conectar con GitHub para {action}: {e}"))?;
    let status = response.status();
    if !status.is_success() {
        return Err(status_error(status, action));
    }
    response
        .json()
        .await
        .map_err(|e| format!("GitHub devolvió una respuesta inválida al {action}: {e}"))
}

async fn get_username(client: &Client, token: &str) -> Result<String, String> {
    let value = request_json(
        client,
        token,
        &format!("{API_ROOT}/user"),
        "validar la cuenta",
    )
    .await?;
    value
        .get("login")
        .and_then(Value::as_str)
        .filter(|login| !login.is_empty())
        .map(str::to_string)
        .ok_or_else(|| "GitHub no devolvió el nombre de usuario de la cuenta.".into())
}

pub async fn connect(token: String) -> Result<String, String> {
    let token = token.trim();
    if token.is_empty() {
        return Err("Ingresa un token de GitHub.".into());
    }
    let client = client()?;
    let username = get_username(&client, token).await?;
    keyring_entry()?
        .set_password(token)
        .map_err(|e| format!("No se pudo guardar el token en el almacén seguro de Windows: {e}"))?;
    Ok(username)
}

pub fn disconnect() -> Result<(), String> {
    match keyring_entry()?.delete_credential() {
        Ok(()) => Ok(()),
        Err(keyring::Error::NoEntry) => Ok(()),
        Err(error) => Err(format!(
            "No se pudo quitar el token del almacén seguro: {error}"
        )),
    }
}

fn number(value: Option<&Value>) -> Option<f64> {
    match value {
        Some(Value::Number(number)) => number.as_f64(),
        Some(Value::String(value)) => value.parse().ok(),
        _ => None,
    }
}

fn parse_usage_items(value: &Value) -> Result<Vec<ModelCreditUsage>, String> {
    let mut totals: HashMap<String, f64> = HashMap::new();
    let items = value
        .get("usageItems")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            "GitHub devolvió un reporte de facturación sin la lista usageItems.".to_string()
        })?;

    for item in items {
        let unit = item
            .get("unitType")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let product = item
            .get("product")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let sku = item.get("sku").and_then(Value::as_str).unwrap_or_default();
        let is_copilot_credit = unit.to_ascii_lowercase().contains("credit")
            && (product.to_ascii_lowercase().contains("copilot")
                || sku.to_ascii_lowercase().contains("copilot")
                || sku.to_ascii_lowercase().contains("ai credit"));
        if !is_copilot_credit {
            continue;
        }

        let model = item
            .get("model")
            .and_then(Value::as_str)
            .filter(|model| !model.is_empty())
            .unwrap_or("Modelo no especificado")
            .to_string();
        let credits = number(item.get("netQuantity"))
            .or_else(|| number(item.get("grossQuantity")))
            .ok_or_else(|| format!("GitHub omitió la cantidad de créditos para {model}."))?;
        if !credits.is_finite() {
            return Err(format!(
                "GitHub devolvió una cantidad de créditos inválida para {model}."
            ));
        }
        *totals.entry(model).or_default() += credits.max(0.0);
    }

    let mut models: Vec<_> = totals
        .into_iter()
        .map(|(model, credits)| ModelCreditUsage { model, credits })
        .collect();
    models.sort_by(|a, b| b.credits.total_cmp(&a.credits));
    Ok(models)
}

async fn fetch_usage(
    client: &Client,
    token: &str,
    username: &str,
    year: i32,
    month: u32,
    day: Option<u32>,
) -> Result<Vec<ModelCreditUsage>, String> {
    let mut url = format!(
        "{API_ROOT}/users/{username}/settings/billing/ai_credit/usage?year={year}&month={month}"
    );
    if let Some(day) = day {
        url.push_str(&format!("&day={day}"));
    }
    let value = request_json(client, token, &url, "consultar el consumo de Copilot").await?;
    parse_usage_items(&value)
}

fn period_start(period: &str, today: NaiveDate) -> Option<NaiveDate> {
    match period {
        "day" => Some(today),
        "week" => {
            let days_from_monday = today.weekday().num_days_from_monday() as i64;
            Some(today - Duration::days(days_from_monday))
        }
        "month" => NaiveDate::from_ymd_opt(today.year(), today.month(), 1),
        _ => None,
    }
}

fn merge_models(into: &mut HashMap<String, f64>, models: Vec<ModelCreditUsage>) {
    for model in models {
        *into.entry(model.model).or_default() += model.credits;
    }
}

fn sorted_models(totals: HashMap<String, f64>) -> Vec<ModelCreditUsage> {
    let mut models: Vec<_> = totals
        .into_iter()
        .map(|(model, credits)| ModelCreditUsage { model, credits })
        .collect();
    models.sort_by(|a, b| b.credits.total_cmp(&a.credits));
    models
}

pub async fn get_usage(period: &str) -> Result<CopilotUsage, String> {
    let token = get_token()?;
    let client = client()?;
    let username = get_username(&client, &token).await?;
    let now = Utc::now();
    let today = now.date_naive();
    let first_of_month = NaiveDate::from_ymd_opt(today.year(), today.month(), 1)
        .ok_or_else(|| "No se pudo calcular el inicio del mes.".to_string())?;
    let monthly = fetch_usage(
        &client,
        &token,
        &username,
        today.year(),
        today.month(),
        None,
    )
    .await?;

    let start = period_start(period, today);
    let period_supported = start.is_some();
    let period_models = if period == "month" {
        monthly.clone()
    } else if let Some(start) = start {
        let mut totals = HashMap::new();
        let mut date = start;
        while date <= today {
            let daily = fetch_usage(
                &client,
                &token,
                &username,
                date.year(),
                date.month(),
                Some(date.day()),
            )
            .await?;
            merge_models(&mut totals, daily);
            date += Duration::days(1);
        }
        sorted_models(totals)
    } else {
        Vec::new()
    };

    Ok(CopilotUsage {
        username,
        period: period.to_string(),
        period_from: start.unwrap_or(first_of_month).to_string(),
        period_to: today.to_string(),
        cycle_from: first_of_month.to_string(),
        cycle_to: today.to_string(),
        period_supported,
        period_models,
        monthly_models: monthly,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn groups_credit_usage_by_model_and_ignores_non_copilot_items() {
        let items = json!({
            "usageItems": [
                {"product": "Copilot AI Credits", "sku": "AI Credit", "model": "Model A", "unitType": "ai-credits", "netQuantity": 2.5},
                {"product": "Copilot AI Credits", "sku": "AI Credit", "model": "Model A", "unitType": "ai-credits", "netQuantity": 1.5},
                {"product": "Other", "sku": "Other", "model": "Model B", "unitType": "ai-credits", "netQuantity": 99},
                {"product": "Copilot", "sku": "Request", "model": "Model C", "unitType": "requests", "netQuantity": 50}
            ]
        });

        let models = parse_usage_items(&items).expect("reporte válido");

        assert_eq!(models.len(), 1);
        assert_eq!(models[0].model, "Model A");
        assert_eq!(models[0].credits, 4.0);
    }

    #[test]
    fn rejects_incomplete_billing_reports() {
        assert!(parse_usage_items(&json!({})).is_err());
        assert!(parse_usage_items(&json!({
            "usageItems": [
                {"product": "Copilot AI Credits", "sku": "AI Credit", "model": "Model A", "unitType": "ai-credits"}
            ]
        }))
        .is_err());
    }

    #[test]
    fn period_start_uses_utc_calendar_boundaries() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 15).expect("fecha válida");

        assert_eq!(period_start("day", today), Some(today));
        assert_eq!(
            period_start("week", today),
            NaiveDate::from_ymd_opt(2026, 12, 14)
        );
        assert_eq!(
            period_start("month", today),
            NaiveDate::from_ymd_opt(2026, 12, 1)
        );
        assert_eq!(period_start("session", today), None);
    }
}
