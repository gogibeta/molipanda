use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LlmProvider {
    OpenAiCompat,
    Gemini,
    Anthropic,
}

#[derive(Debug, Clone)]
pub struct LlmConfig {
    pub provider: LlmProvider,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

impl LlmConfig {
    pub fn from_env(
        provider_override: Option<&str>,
        model_override: Option<&str>,
        base_url_override: Option<&str>,
    ) -> Option<Self> {
        let prov_str = provider_override.map(|s| s.to_lowercase());

        if let Some(ref p) = prov_str {
            return match p.as_str() {
                "gemini" => Some(Self {
                    provider: LlmProvider::Gemini,
                    base_url: base_url_override
                        .unwrap_or("https://generativelanguage.googleapis.com")
                        .trim_end_matches('/')
                        .to_string(),
                    api_key: std::env::var("GEMINI_API_KEY").unwrap_or_default(),
                    model: model_override.unwrap_or("gemini-2.5-flash").to_string(),
                }),
                "anthropic" => Some(Self {
                    provider: LlmProvider::Anthropic,
                    base_url: base_url_override
                        .unwrap_or("https://api.anthropic.com")
                        .trim_end_matches('/')
                        .to_string(),
                    api_key: std::env::var("ANTHROPIC_API_KEY").unwrap_or_default(),
                    model: model_override
                        .unwrap_or("claude-sonnet-4-20250514")
                        .to_string(),
                }),
                "openrouter" => Some(Self {
                    provider: LlmProvider::OpenAiCompat,
                    base_url: base_url_override
                        .unwrap_or("https://openrouter.ai/api/v1")
                        .trim_end_matches('/')
                        .to_string(),
                    api_key: std::env::var("OPENROUTER_API_KEY").unwrap_or_default(),
                    model: model_override
                        .unwrap_or("google/gemini-2.5-flash")
                        .to_string(),
                }),
                "ollama" => Some(Self {
                    provider: LlmProvider::OpenAiCompat,
                    base_url: base_url_override
                        .map(|s| s.to_string())
                        .or_else(|| std::env::var("OLLAMA_HOST").ok().map(|h| format!("{}/v1", h.trim_end_matches('/'))))
                        .unwrap_or_else(|| "http://127.0.0.1:11434/v1".to_string()),
                    api_key: "ollama".to_string(),
                    model: model_override.unwrap_or("qwen2.5:7b").to_string(),
                }),
                _ => Some(Self {
                    provider: LlmProvider::OpenAiCompat,
                    base_url: base_url_override
                        .map(|s| s.to_string())
                        .or_else(|| std::env::var("OPENAI_BASE_URL").ok())
                        .unwrap_or_else(|| "https://api.openai.com/v1".to_string())
                        .trim_end_matches('/')
                        .to_string(),
                    api_key: std::env::var("OPENAI_API_KEY").unwrap_or_default(),
                    model: model_override.unwrap_or("gpt-4.1-mini").to_string(),
                }),
            };
        }

        // Auto-detect from environment variables
        if let Ok(key) = std::env::var("GEMINI_API_KEY") {
            if !key.is_empty() {
                return Some(Self {
                    provider: LlmProvider::Gemini,
                    base_url: "https://generativelanguage.googleapis.com".to_string(),
                    api_key: key,
                    model: model_override.unwrap_or("gemini-2.5-flash").to_string(),
                });
            }
        }
        if let Ok(key) = std::env::var("OPENROUTER_API_KEY") {
            if !key.is_empty() {
                return Some(Self {
                    provider: LlmProvider::OpenAiCompat,
                    base_url: "https://openrouter.ai/api/v1".to_string(),
                    api_key: key,
                    model: model_override
                        .unwrap_or("google/gemini-2.5-flash")
                        .to_string(),
                });
            }
        }
        if let Ok(key) = std::env::var("OPENAI_API_KEY") {
            if !key.is_empty() {
                let base = std::env::var("OPENAI_BASE_URL")
                    .unwrap_or_else(|_| "https://api.openai.com/v1".to_string());
                return Some(Self {
                    provider: LlmProvider::OpenAiCompat,
                    base_url: base.trim_end_matches('/').to_string(),
                    api_key: key,
                    model: model_override.unwrap_or("gpt-4.1-mini").to_string(),
                });
            }
        }
        if let Ok(key) = std::env::var("ANTHROPIC_API_KEY") {
            if !key.is_empty() {
                return Some(Self {
                    provider: LlmProvider::Anthropic,
                    base_url: "https://api.anthropic.com".to_string(),
                    api_key: key,
                    model: model_override
                        .unwrap_or("claude-sonnet-4-20250514")
                        .to_string(),
                });
            }
        }
        None
    }
}

pub struct LlmClient {
    http: reqwest::Client,
    pub cfg: LlmConfig,
}

impl LlmClient {
    pub fn new(cfg: LlmConfig) -> Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(90))
            .build()?;
        Ok(Self { http, cfg })
    }

    pub async fn complete(&self, system_prompt: &str, messages: &[ChatMessage]) -> Result<String> {
        match self.cfg.provider {
            LlmProvider::OpenAiCompat => self.complete_openai(system_prompt, messages).await,
            LlmProvider::Gemini => self.complete_gemini(system_prompt, messages).await,
            LlmProvider::Anthropic => self.complete_anthropic(system_prompt, messages).await,
        }
    }

    async fn complete_openai(&self, system: &str, messages: &[ChatMessage]) -> Result<String> {
        let mut msgs = vec![json!({ "role": "system", "content": system })];
        for m in messages {
            msgs.push(json!({ "role": m.role, "content": m.content }));
        }
        let url = format!("{}/chat/completions", self.cfg.base_url);
        let resp = self
            .http
            .post(&url)
            .bearer_auth(&self.cfg.api_key)
            .json(&json!({
                "model": self.cfg.model,
                "messages": msgs,
                "temperature": 0.1,
            }))
            .send()
            .await
            .context("OpenAI-compatible API request failed")?;
        let status = resp.status();
        let body: Value = resp.json().await?;
        if !status.is_success() {
            return Err(anyhow!("LLM HTTP {}: {}", status, body));
        }
        let msg = &body["choices"][0]["message"];
        if let Some(s) = msg["content"].as_str() {
            return Ok(s.to_string());
        }
        // Fallback: if an OpenAI-compatible server returned native tool_calls with null content, convert to action JSON
        if let Some(tc) = msg["tool_calls"].as_array().and_then(|a| a.first()) {
            let name = tc["function"]["name"].as_str().unwrap_or("");
            let args_raw = tc["function"]["arguments"].as_str().unwrap_or("{}");
            let mut obj = serde_json::from_str::<serde_json::Map<String, Value>>(args_raw)
                .unwrap_or_default();
            obj.insert("action".to_string(), json!(name));
            return Ok(Value::Object(obj).to_string());
        }
        Err(anyhow!("Unexpected OpenAI response: {}", body))
    }

    async fn complete_gemini(&self, system: &str, messages: &[ChatMessage]) -> Result<String> {
        let contents: Vec<Value> = messages
            .iter()
            .map(|m| {
                let role = if m.role == "assistant" { "model" } else { "user" };
                json!({ "role": role, "parts": [{ "text": m.content }] })
            })
            .collect();
        let url = format!(
            "{}/v1beta/models/{}:generateContent?key={}",
            self.cfg.base_url, self.cfg.model, self.cfg.api_key
        );
        let resp = self
            .http
            .post(&url)
            .json(&json!({
                "systemInstruction": { "parts": [{ "text": system }] },
                "contents": contents,
                "generationConfig": { "temperature": 0.1 }
            }))
            .send()
            .await
            .context("Gemini API request failed")?;
        let status = resp.status();
        let body: Value = resp.json().await?;
        if !status.is_success() {
            return Err(anyhow!("Gemini HTTP {}: {}", status, body));
        }
        body["candidates"][0]["content"]["parts"][0]["text"]
            .as_str()
            .map(|s| s.to_string())
            .ok_or_else(|| anyhow!("Unexpected Gemini response: {}", body))
    }

    async fn complete_anthropic(&self, system: &str, messages: &[ChatMessage]) -> Result<String> {
        let msgs: Vec<Value> = messages
            .iter()
            .map(|m| json!({ "role": m.role, "content": m.content }))
            .collect();
        let url = format!("{}/v1/messages", self.cfg.base_url);
        let resp = self
            .http
            .post(&url)
            .header("x-api-key", &self.cfg.api_key)
            .header("anthropic-version", "2023-06-01")
            .json(&json!({
                "model": self.cfg.model,
                "max_tokens": 2048,
                "system": system,
                "messages": msgs,
                "temperature": 0.1
            }))
            .send()
            .await
            .context("Anthropic API request failed")?;
        let status = resp.status();
        let body: Value = resp.json().await?;
        if !status.is_success() {
            return Err(anyhow!("Anthropic HTTP {}: {}", status, body));
        }
        body["content"][0]["text"]
            .as_str()
            .map(|s| s.to_string())
            .ok_or_else(|| anyhow!("Unexpected Anthropic response: {}", body))
    }
}
