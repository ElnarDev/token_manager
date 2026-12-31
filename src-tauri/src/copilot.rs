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

// Almacén seguro: una entrada por cuenta ("github-token:<usuario>") y una lista
// de usuarios ("github-accounts"). KEYRING_USER es la entrada antigua de una sola
// cuenta; se migra automáticamente.
const ACCOUNTS_KEY: &str = "github-accounts";

fn entry(user: &str) -> Result<Entry, String> {
    Entry::new(KEYRING_SERVICE, user).map_err(|e| format!("No se pudo acceder al almacén seguro: {e}"))
}

fn keyring_entry() -> Result<Entry, String> {
    entry(KEYRING_USER)
}

fn token_entry(login: &str) -> Result<Entry, String> {
    entry(&format!("{KEYRING_USER}:{}", login.to_lowercase()))
}

fn read_optional(entry: &Entry) -> Result<Option<String>, String> {
    match entry.get_password() {
        Ok(value) => Ok(Some(value)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(error) => Err(format!("No se pudo leer el almacén seguro: {error}")),
    }
}

fn read_accounts() -> Result<Vec<String>, String> {
    Ok(read_optional(&entry(ACCOUNTS_KEY)?)?
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default())
}

fn write_accounts(accounts: &[String]) -> Result<(), String> {
    let e = entry(ACCOUNTS_KEY)?;
    if accounts.is_empty() {
        return match e.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(format!("No se pudo actualizar la lista de cuentas: {error}")),
        };
    }
    let raw = serde_json::to_string(accounts).map_err(|e| e.to_string())?;
    e.set_password(&raw).map_err(|e| format!("No se pudo guardar la lista de cuentas: {e}"))
}

fn account_token(login: &str) -> Result<String, String> {
    read_optional(&token_entry(login)?)?
        .ok_or_else(|| format!("No hay un token guardado para @{login}. Vuelve a iniciar sesión."))
}

/// Token de la primera cuenta (lo usa el reporte de facturación de una sola cuenta).
fn get_token() -> Result<String, String> {
    if let Some(first) = read_accounts()?.first() {
        return account_token(first);
    }
    read_optional(&keyring_entry()?)?.ok_or_else(|| "No hay un token de GitHub guardado.".to_string())
}

pub fn is_connected() -> Result<bool, String> {
    Ok(!read_accounts()?.is_empty() || read_optional(&keyring_entry()?)?.is_some())
}

/// Pasa el token de la versión de una sola cuenta al formato por cuenta.
async fn migrate_legacy() -> Result<(), String> {
    let Some(token) = read_optional(&keyring_entry()?)? else { return Ok(()) };
    connect(token).await?;
    match keyring_entry()?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(error) => Err(format!("No se pudo limpiar el token antiguo: {error}")),
    }
}

pub async fn list_accounts() -> Result<Vec<String>, String> {
    migrate_legacy().await?;
    read_accounts()
}

pub fn remove_account(login: String) -> Result<(), String> {
    match token_entry(&login)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => {}
        Err(error) => return Err(format!("No se pudo quitar el token de @{login}: {error}")),
    }
    let accounts: Vec<String> = read_accounts()?
        .into_iter()
        .filter(|a| !a.eq_ignore_ascii_case(&login))
        .collect();
    write_accounts(&accounts)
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
    token_entry(&username)?
        .set_password(token)
        .map_err(|e| format!("No se pudo guardar el token en el almacén seguro de Windows: {e}"))?;
    let mut accounts = read_accounts()?;
    if !accounts.iter().any(|a| a.eq_ignore_ascii_case(&username)) {
        accounts.push(username.clone());
        write_accounts(&accounts)?;
    }
    Ok(username)
}

/// Quita todas las cuentas guardadas.
pub fn disconnect() -> Result<(), String> {
    for login in read_accounts()? {
        remove_account(login)?;
    }
    match keyring_entry()?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(error) => Err(format!("No se pudo quitar el token del almacén seguro: {error}")),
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

// ---- Inicio de sesión con GitHub (Device Flow) ----

// Client ID público del plugin de GitHub Copilot (no es un secreto). Con el de un
// OAuth App propio, GitHub devuelve la vista del plan gratuito en lugar de Student.
const OAUTH_CLIENT_ID: &str = "Iv1.b507a08c87ecfe98";

#[derive(Debug, Clone, Serialize)]
pub struct DeviceLogin {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub interval: u64,
    pub expires_in: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct LoginPoll {
    /// "pending", "slow_down" u "ok".
    pub status: String,
    pub username: Option<String>,
    pub interval: Option<u64>,
}

async fn oauth_post(url: &str, body: Value) -> Result<Value, String> {
    let response = client()?
        .post(url)
        .header(reqwest::header::ACCEPT, "application/json")
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("No se pudo conectar con GitHub: {e}"))?;
    response
        .json()
        .await
        .map_err(|e| format!("GitHub devolvió una respuesta inválida: {e}"))
}

fn open_in_browser(url: &str) {
    // Solo se abre la página oficial de GitHub.
    if cfg!(windows) && url.starts_with("https://github.com/") {
        let _ = std::process::Command::new("cmd").args(["/C", "start", "", url]).spawn();
    }
}

pub async fn login_start() -> Result<DeviceLogin, String> {
    let value = oauth_post(
        "https://github.com/login/device/code",
        serde_json::json!({ "client_id": OAUTH_CLIENT_ID, "scope": "read:user user:email" }),
    )
    .await?;
    if let Some(error) = value.get("error").and_then(Value::as_str) {
        return Err(format!(
            "GitHub rechazó el inicio de sesión ({error}). Comprueba que el OAuth App tenga activado Device Flow."
        ));
    }
    let text = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| format!("GitHub no devolvió '{key}'."))
    };
    let login = DeviceLogin {
        device_code: text("device_code")?,
        user_code: text("user_code")?,
        verification_uri: text("verification_uri")?,
        interval: value.get("interval").and_then(Value::as_u64).unwrap_or(5),
        expires_in: value.get("expires_in").and_then(Value::as_u64).unwrap_or(900),
    };
    open_in_browser(&login.verification_uri);
    Ok(login)
}

pub async fn login_poll(device_code: String) -> Result<LoginPoll, String> {
    let value = oauth_post(
        "https://github.com/login/oauth/access_token",
        serde_json::json!({
            "client_id": OAUTH_CLIENT_ID,
            "device_code": device_code,
            "grant_type": "urn:ietf:params:oauth:grant-type:device_code",
        }),
    )
    .await?;
    if let Some(token) = value.get("access_token").and_then(Value::as_str) {
        let username = connect(token.to_string()).await?;
        return Ok(LoginPoll { status: "ok".into(), username: Some(username), interval: None });
    }
    match value.get("error").and_then(Value::as_str) {
        Some("authorization_pending") => Ok(LoginPoll { status: "pending".into(), username: None, interval: None }),
        Some("slow_down") => Ok(LoginPoll {
            status: "slow_down".into(),
            username: None,
            interval: value.get("interval").and_then(Value::as_u64),
        }),
        Some("expired_token") => Err("El código expiró. Inicia sesión de nuevo.".into()),
        Some("access_denied") => Err("Cancelaste la autorización en GitHub.".into()),
        Some(other) => Err(format!("GitHub devolvió un error al iniciar sesión: {other}")),
        None => Err("Respuesta inesperada de GitHub al iniciar sesión.".into()),
    }
}

// ---- Cuota de Copilot (la misma que muestra VS Code) ----

#[derive(Debug, Clone, Serialize)]
pub struct QuotaItem {
    pub name: String,
    pub entitlement: f64,
    pub remaining: f64,
    pub percent_used: f64,
    pub unlimited: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct CopilotQuota {
    pub username: Option<String>,
    pub email: Option<String>,
    pub plan: String,
    pub sku: Option<String>,
    pub reset_date: Option<String>,
    pub quotas: Vec<QuotaItem>,
}

fn used_percent(entitlement: f64, remaining: f64) -> f64 {
    if entitlement > 0.0 {
        ((entitlement - remaining) / entitlement * 100.0).clamp(0.0, 100.0)
    } else {
        0.0
    }
}

/// Usuario y correo de la cuenta conectada. El correo puede faltar si es privado
/// y el token no tiene permiso para leerlo; en ese caso solo se omite.
async fn account_info(token: &str) -> (Option<String>, Option<String>) {
    let Ok(client) = client() else { return (None, None) };
    let user = request_json(&client, token, &format!("{API_ROOT}/user"), "leer la cuenta").await.ok();
    let login = user.as_ref().and_then(|u| u.get("login")).and_then(Value::as_str).map(str::to_string);
    let mut email = user
        .as_ref()
        .and_then(|u| u.get("email"))
        .and_then(Value::as_str)
        .filter(|e| !e.is_empty())
        .map(str::to_string);
    if email.is_none() {
        if let Ok(Value::Array(list)) =
            request_json(&client, token, &format!("{API_ROOT}/user/emails"), "leer el correo").await
        {
            email = list
                .iter()
                .find(|e| e.get("primary").and_then(Value::as_bool) == Some(true))
                .and_then(|e| e.get("email"))
                .and_then(Value::as_str)
                .map(str::to_string);
        }
    }
    (login, email)
}

#[derive(Debug, Clone, Serialize)]
pub struct AccountQuota {
    pub username: String,
    pub quota: Option<CopilotQuota>,
    pub error: Option<String>,
}

/// Cuota de todas las cuentas guardadas. El error de una cuenta no oculta las demás.
pub async fn get_quotas() -> Result<Vec<AccountQuota>, String> {
    let mut result = Vec::new();
    for username in list_accounts().await? {
        let outcome = match account_token(&username) {
            Ok(token) => quota_for(token).await,
            Err(error) => Err(error),
        };
        let (quota, error) = match outcome {
            Ok(q) => (Some(q), None),
            Err(e) => (None, Some(e)),
        };
        result.push(AccountQuota { username, quota, error });
    }
    Ok(result)
}

async fn quota_for(token: String) -> Result<CopilotQuota, String> {
    let response = client()?
        .get(format!("{API_ROOT}/copilot_internal/user"))
        .bearer_auth(&token)
        .send()
        .await
        .map_err(|e| format!("No se pudo conectar con GitHub para leer la cuota de Copilot: {e}"))?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!(
            "GitHub no permitió leer la cuota de Copilot (HTTP {status}). Puede que este tipo de sesión no tenga acceso a ese dato."
        ));
    }
    let value: Value = response
        .json()
        .await
        .map_err(|e| format!("GitHub devolvió una cuota inválida: {e}"))?;

    let mut quotas = Vec::new();
    if let Some(snapshots) = value.get("quota_snapshots").and_then(Value::as_object) {
        for (name, item) in snapshots {
            if item.get("has_quota").and_then(Value::as_bool) == Some(false) {
                continue;
            }
            let unlimited = item.get("unlimited").and_then(Value::as_bool).unwrap_or(false);
            let entitlement = number(item.get("entitlement")).unwrap_or(0.0);
            let remaining = number(item.get("remaining")).unwrap_or(0.0);
            let percent_used = match number(item.get("percent_remaining")) {
                Some(p) => (100.0 - p).clamp(0.0, 100.0),
                None => used_percent(entitlement, remaining),
            };
            quotas.push(QuotaItem { name: name.clone(), entitlement, remaining, percent_used, unlimited });
        }
    }
    // Planes gratuitos/educativos publican la cuota en estos campos.
    if quotas.is_empty() {
        if let (Some(monthly), Some(left)) = (
            value.get("monthly_quotas").and_then(Value::as_object),
            value.get("limited_user_quotas").and_then(Value::as_object),
        ) {
            for (name, total) in monthly {
                let entitlement = number(Some(total)).unwrap_or(0.0);
                let remaining = number(left.get(name)).unwrap_or(0.0);
                quotas.push(QuotaItem {
                    name: name.clone(),
                    entitlement,
                    remaining,
                    percent_used: used_percent(entitlement, remaining),
                    unlimited: false,
                });
            }
        }
    }
    if quotas.is_empty() {
        let keys: Vec<&String> = value.as_object().map(|o| o.keys().collect()).unwrap_or_default();
        return Err(format!("GitHub no devolvió cuotas de Copilot. Campos recibidos: {keys:?}"));
    }
    let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_string);
    let (username, email) = account_info(&token).await;
    Ok(CopilotQuota {
        username: text("login").or(username),
        email,
        plan: text("copilot_plan").unwrap_or_else(|| "individual".into()),
        sku: text("access_type_sku"),
        reset_date: text("quota_reset_date_utc")
            .or_else(|| text("quota_reset_date"))
            .or_else(|| text("limited_user_reset_date")),
        quotas,
    })
}
