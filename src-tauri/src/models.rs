use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelLimit {
    pub daily_requests: i64,
    pub daily_tokens: i64,
    pub enabled: bool,
}

impl Default for ModelLimit {
    fn default() -> Self {
        Self {
            daily_requests: 0,
            daily_tokens: 0,
            enabled: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CatalogModel {
    pub id: String,
    pub name: String,
    pub provider: String,
    pub free: bool,
    pub context: i64,
    pub max_input: i64,
    pub max_output: i64,
    pub price_input: f64,
    pub price_output: f64,
}

impl Default for CatalogModel {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            provider: "opencode".into(),
            free: false,
            context: 0,
            max_input: 0,
            max_output: 0,
            price_input: 0.0,
            price_output: 0.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub pool_daily_requests: i64,
    pub pool_daily_tokens: i64,
    pub copilot_monthly_credits: f64,
    pub models: HashMap<String, ModelLimit>,
    pub catalog: Vec<CatalogModel>,
    pub catalog_updated_at: Option<String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            pool_daily_requests: 200,
            pool_daily_tokens: 0,
            copilot_monthly_credits: 0.0,
            models: HashMap::new(),
            catalog: default_catalog(),
            catalog_updated_at: None,
        }
    }
}

pub fn default_catalog() -> Vec<CatalogModel> {
    [
        ("big-pickle", "Big Pickle"),
        ("deepseek-v4-flash-free", "DeepSeek V4 Flash Free"),
        ("deepseek-v4.1-flash-free", "DeepSeek V4.1 Flash Free"),
        ("glm-5.3-flash-free", "GLM 5.3 Flash Free"),
        ("beam-free", "Beam Free"),
        ("mimo-v2.6-flash-free", "MiMo V2.6 Flash Free"),
        ("nemotron-3.5-super-vl-free", "Nemotron 3.5 Super VL Free"),
        ("nemotron-3.5-lightning-free", "Nemotron 3.5 Lightning Free"),
        ("flint-40b-free", "Flint 40B Free"),
        ("longcat-2.5-free", "LongCat 2.5 Free"),
    ]
    .into_iter()
    .map(|(id, name)| CatalogModel {
        id: id.into(),
        name: name.into(),
        free: true,
        ..Default::default()
    })
    .collect()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Totals {
    pub requests: i64,
    pub input: i64,
    pub output: i64,
    pub reasoning: i64,
    pub cache_read: i64,
    pub cache_write: i64,
    pub total: i64,
    pub cost: f64,
}

impl Totals {
    pub fn add(&mut self, input: i64, output: i64, reasoning: i64, cache_read: i64, cache_write: i64, cost: f64) {
        self.requests += 1;
        self.input += input;
        self.output += output;
        self.reasoning += reasoning;
        self.cache_read += cache_read;
        self.cache_write += cache_write;
        self.total += input + output + reasoning + cache_read + cache_write;
        self.cost += cost;
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelUsage {
    pub model_id: String,
    pub name: String,
    pub provider: String,
    pub usage: Totals,
    pub limit_requests: i64,
    pub remaining_requests: i64,
    pub percent: f64,
}

impl ModelUsage {
    pub fn from(model_id: String, name: String, provider: String, usage: Totals, limit_requests: i64) -> Self {
        let remaining_requests = (limit_requests - usage.requests).max(0);
        let percent = if limit_requests > 0 {
            (usage.requests as f64 / limit_requests as f64) * 100.0
        } else {
            0.0
        };
        Self {
            model_id,
            name,
            provider,
            usage,
            limit_requests,
            remaining_requests,
            percent,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Overview {
    pub period: String,
    pub from: String,
    pub to: String,
    pub next_reset: Option<String>,
    pub session_id: Option<String>,
    pub totals: Totals,
    pub models: Vec<ModelUsage>,
    pub pool: ModelUsage,
    pub db_path: String,
    pub notice: String,
}
