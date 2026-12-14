use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecisionProvider {
    Drex,
    Jev,
    WebJev,
}

impl DecisionProvider {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Drex => "drex",
            Self::Jev => "jev",
            Self::WebJev => "webjev",
        }
    }
}

#[derive(Debug, Clone)]
pub struct DecisionConfig {
    pub provider: DecisionProvider,
    pub base_url: String,
    pub api_key: Option<String>,
    pub model: String,
    pub multimodal: bool,
    pub confidence_threshold: f64,
}

impl DecisionConfig {
    pub fn from_env(
        provider_override: Option<&str>,
        model_override: Option<&str>,
        base_url_override: Option<&str>,
        confidence_threshold: f64,
    ) -> Option<Self> {
        let prov = provider_override.map(|s| s.to_lowercase());
        match prov.as_deref() {
            Some("openrouter-drex") | Some("openrouter-jev") => {
                let base = base_url_override
                    .map(|s| s.to_string())
                    .or_else(|| std::env::var("OPENROUTER_API_BASE").ok())
                    .unwrap_or_else(|| "https://openrouter.ai/api/v1".to_string());
                let key = std::env::var("OPENROUTER_API_KEY")
                    .ok()
                    .filter(|s| !s.is_empty());
                let default_m = if prov.as_deref() == Some("openrouter-jev") {
                    "typesafe/jev-latest"
                } else {
                    "nace/drex-latest"
                };
                let model = model_override.unwrap_or(default_m).to_string();
                return Some(Self {
                    provider: DecisionProvider::Drex,
                    base_url: base.trim_end_matches('/').to_string(),
                    api_key: key,
                    model,
                    multimodal: true,
                    confidence_threshold,
                });
            }
            Some("drex") | Some("nace") => {
                let base = base_url_override
                    .map(|s| s.to_string())
                    .or_else(|| std::env::var("DREX_API_BASE").ok())
                    .or_else(|| std::env::var("NACE_API_BASE").ok())
                    .unwrap_or_else(|| "https://console.nace.ai".to_string());
                let key = std::env::var("NACE_API_KEY")
                    .or_else(|_| std::env::var("DREX_API_KEY"))
                    .ok()
                    .filter(|s| !s.is_empty());
                let model = model_override.unwrap_or("drex-latest").to_string();
                let multimodal = model.contains("max") || model.contains("latest");
                return Some(Self {
                    provider: DecisionProvider::Drex,
                    base_url: base.trim_end_matches('/').to_string(),
                    api_key: key,
                    model,
                    multimodal,
                    confidence_threshold,
                });
            }
            Some("jev") => {
                let base = base_url_override
                    .map(|s| s.to_string())
                    .or_else(|| std::env::var("JEV_API_BASE").ok())
                    .unwrap_or_else(|| "https://api.typesafe.ai".to_string());
                let key = std::env::var("JEV_API_KEY").ok().filter(|s| !s.is_empty());
                let model = model_override.unwrap_or("jev-1.14").to_string();
                return Some(Self {
                    provider: DecisionProvider::Jev,
                    base_url: base.trim_end_matches('/').to_string(),
                    api_key: key,
                    model,
                    multimodal: true,
                    confidence_threshold,
                });
            }
            Some("webjev") => {
                let base = base_url_override
                    .map(|s| s.to_string())
                    .or_else(|| std::env::var("WEBJEV_API_BASE").ok())
                    .or_else(|| std::env::var("JEV_API_BASE").ok())
                    .unwrap_or_else(|| "http://127.0.0.1:8200".to_string());
                let key = std::env::var("WEBJEV_API_KEY")
                    .or_else(|_| std::env::var("JEV_API_KEY"))
                    .ok()
                    .filter(|s| !s.is_empty());
                let model = model_override.unwrap_or("WebJev-35B-A3B").to_string();
                return Some(Self {
                    provider: DecisionProvider::WebJev,
                    base_url: base.trim_end_matches('/').to_string(),
                    api_key: key,
                    model,
                    multimodal: false,
                    confidence_threshold,
                });
            }
            Some(_) => return None,
            None => {}
        }

        // Auto-detect from env vars when no explicit provider override is given
        if let Ok(key) = std::env::var("NACE_API_KEY").or_else(|_| std::env::var("DREX_API_KEY")) {
            if !key.is_empty() {
                let base = std::env::var("DREX_API_BASE")
                    .or_else(|_| std::env::var("NACE_API_BASE"))
                    .unwrap_or_else(|_| "https://console.nace.ai".to_string());
                let model = model_override.unwrap_or("drex-latest").to_string();
                return Some(Self {
                    provider: DecisionProvider::Drex,
                    base_url: base.trim_end_matches('/').to_string(),
                    api_key: Some(key),
                    multimodal: model.contains("max") || model.contains("latest"),
                    model,
                    confidence_threshold,
                });
            }
        }
        if let Ok(base) = std::env::var("DREX_API_BASE") {
            if !base.is_empty() {
                let model = model_override.unwrap_or("drex-v2.0").to_string();
                return Some(Self {
                    provider: DecisionProvider::Drex,
                    base_url: base.trim_end_matches('/').to_string(),
                    api_key: None,
                    multimodal: model.contains("max") || model.contains("latest"),
                    model,
                    confidence_threshold,
                });
            }
        }
        if let Ok(base) = std::env::var("WEBJEV_API_BASE") {
            if !base.is_empty() {
                return Some(Self {
                    provider: DecisionProvider::WebJev,
                    base_url: base.trim_end_matches('/').to_string(),
                    api_key: std::env::var("WEBJEV_API_KEY").ok().filter(|s| !s.is_empty()),
                    model: model_override.unwrap_or("WebJev-35B-A3B").to_string(),
                    multimodal: false,
                    confidence_threshold,
                });
            }
        }
        if let Ok(key) = std::env::var("JEV_API_KEY") {
            if !key.is_empty() {
                let base = std::env::var("JEV_API_BASE")
                    .unwrap_or_else(|_| "https://api.typesafe.ai".to_string());
                return Some(Self {
                    provider: DecisionProvider::Jev,
                    base_url: base.trim_end_matches('/').to_string(),
                    api_key: Some(key),
                    model: model_override.unwrap_or("jev-1.14").to_string(),
                    multimodal: true,
                    confidence_threshold,
                });
            }
        }
        None
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChoiceAnswer {
    pub choice: String,
    pub confidence: f64,
    pub probabilities: HashMap<String, f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecisionResult {
    pub model: String,
    pub is_done_prob: f64,
    pub next_action: ChoiceAnswer,
    pub raw: Value,
}

pub struct DecisionClient {
    http: reqwest::Client,
    pub cfg: DecisionConfig,
}

impl DecisionClient {
    pub fn new(cfg: DecisionConfig) -> Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(60))
            .build()?;
        Ok(Self { http, cfg })
    }

    /// Calls `POST /v1/systemone` (shared contract across Drex, Jev, and WebJev).
    pub async fn decide_raw(
        &self,
        state: &str,
        questions: Value,
        images: Option<Vec<String>>,
    ) -> Result<Value> {
        let url = if self.cfg.base_url.ends_with("/v1/systemone")
            || self.cfg.base_url.ends_with("/systemone")
        {
            self.cfg.base_url.clone()
        } else {
            format!("{}/v1/systemone", self.cfg.base_url)
        };

        let mut body = json!({
            "model": self.cfg.model,
            "state": state,
            "questions": questions
        });
        if let Some(imgs) = images {
            if !imgs.is_empty() && self.cfg.multimodal {
                body["images"] = json!(imgs);
            }
        }

        let mut last_err = None;
        for attempt in 0..3u64 {
            let mut req = self.http.post(&url).json(&body);
            if let Some(ref key) = self.cfg.api_key {
                if !key.is_empty() {
                    req = req.bearer_auth(key);
                }
            }
            match req.send().await {
                Ok(resp) => {
                    let status = resp.status();
                    if (status.as_u16() == 429 || status.as_u16() == 529) && attempt < 2 {
                        tokio::time::sleep(Duration::from_millis(500 * (attempt + 1))).await;
                        continue;
                    }
                    let val: Value = resp
                        .json()
                        .await
                        .context("Failed to parse SystemOne JSON response")?;
                    if !status.is_success() {
                        return Err(anyhow!("SystemOne HTTP {}: {}", status, val));
                    }
                    return Ok(val);
                }
                Err(e) => {
                    last_err = Some(e);
                    if attempt < 2 {
                        tokio::time::sleep(Duration::from_millis(400 * (attempt + 1))).await;
                    }
                }
            }
        }
        Err(anyhow!(
            "SystemOne decision request failed after retries ({}): {:?}",
            url,
            last_err
        ))
    }

    /// High-level browser decision call: asks both `is_done` (noul) and `next_action` (choice)
    /// in a single forward pass.
    pub async fn decide_browser_step(
        &self,
        state: &str,
        criteria: serde_json::Map<String, Value>,
        screenshot_data_uri: Option<String>,
    ) -> Result<DecisionResult> {
        let questions = json!({
            "is_done": {
                "type": "noul",
                "instructions": "Has the user's goal already been fully completed on the current page?"
            },
            "next_action": {
                "type": "choice",
                "instructions": "Select the single best next browser action or interactive element to advance the user's task.",
                "criteria": Value::Object(criteria)
            }
        });
        let images = screenshot_data_uri.map(|u| vec![u]);
        let raw = self.decide_raw(state, questions, images).await?;

        let model = raw
            .get("model")
            .and_then(|v| v.as_str())
            .unwrap_or(&self.cfg.model)
            .to_string();

        let answers = raw
            .get("answers")
            .ok_or_else(|| anyhow!("Missing `answers` in SystemOne response: {}", raw))?;

        let is_done_prob = answers
            .get("is_done")
            .and_then(|a| {
                a.get("noul")
                    .or_else(|| a.get("probability"))
                    .or_else(|| a.get("yes"))
                    .or_else(|| a.get("probabilities").and_then(|p| p.get("yes").or_else(|| p.get("true"))))
                    .and_then(|v| v.as_f64())
            })
            .unwrap_or(0.0);

        let na = answers
            .get("next_action")
            .ok_or_else(|| anyhow!("Missing `next_action` in SystemOne answers: {}", answers))?;

        let mut probs: HashMap<String, f64> = HashMap::new();
        if let Some(obj) = na.get("probabilities").and_then(|v| v.as_object()) {
            for (k, v) in obj {
                if let Some(f) = v.as_f64() {
                    probs.insert(k.clone(), f);
                }
            }
        }

        let choice = na
            .get("choice")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .or_else(|| {
                probs
                    .iter()
                    .max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal))
                    .map(|(k, _)| k.clone())
            })
            .ok_or_else(|| anyhow!("No `choice` found in SystemOne next_action: {}", na))?;

        let confidence = na
            .get("confidence")
            .and_then(|v| v.as_f64())
            .or_else(|| probs.get(&choice).copied())
            .unwrap_or(1.0);

        Ok(DecisionResult {
            model,
            is_done_prob,
            next_action: ChoiceAnswer {
                choice,
                confidence,
                probabilities: probs,
            },
            raw,
        })
    }
}
