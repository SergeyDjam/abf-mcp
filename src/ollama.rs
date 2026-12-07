//! Клиент Ollama. Все модели и адрес берутся из `[ollama]` конфига.
//!
//! Модели используются как советники (plan/explain/changelog) и **не вызывают
//! инструменты**: действия выполняет детерминированный код MCP-сервера.
//! Поэтому tool-calling для моделей не требуется.

use crate::config::Ollama as OllamaConfig;
use crate::error::{AppError, Result};
use reqwest::Client;
use serde_json::{json, Value};
use std::sync::Arc;

#[derive(Clone)]
pub struct Ollama {
    config: Arc<OllamaConfig>,
    client: Client,
}

impl Ollama {
    pub fn new(config: Arc<OllamaConfig>) -> Self {
        let client = Client::builder()
            .timeout(std::time::Duration::from_secs(config.timeout_sec))
            .build()
            .unwrap_or_else(|_| Client::new());
        Self { config, client }
    }

    pub fn model(&self, role: &str) -> Result<String> {
        if !self.config.enabled {
            return Err(AppError::OllamaDisabled);
        }
        self.config
            .models
            .get(role)
            .cloned()
            .ok_or_else(|| AppError::Ollama(format!("model for role '{}' is not configured", role)))
    }

    /// Обычный текстовый ответ (changelog и т.п.).
    pub async fn complete(&self, role: &str, system: &str, prompt: &str) -> Result<String> {
        self.generate(role, system, prompt, false).await
    }

    /// Ответ в режиме JSON (`format = "json"` в Ollama). Используется для
    /// planner/explainer: модель только предлагает план, а не действует.
    pub async fn complete_json(&self, role: &str, system: &str, prompt: &str) -> Result<Value> {
        let text = self.generate(role, system, prompt, true).await?;
        let cleaned = text
            .trim()
            .trim_start_matches("```json")
            .trim_start_matches("```")
            .trim_end_matches("```")
            .trim();
        serde_json::from_str(cleaned).map_err(AppError::Json)
    }

    async fn generate(
        &self,
        role: &str,
        system: &str,
        prompt: &str,
        json_mode: bool,
    ) -> Result<String> {
        let model = self.model(role)?;
        let mut options = json!({ "temperature": self.config.temperature });
        if let Some(max) = self.config.max_tokens {
            options["num_predict"] = json!(max);
        }
        let mut payload = json!({
            "model": model,
            "system": system,
            "prompt": prompt,
            "stream": false,
            "options": options,
        });
        if json_mode {
            payload["format"] = json!("json");
        }
        let url = format!("{}/api/generate", self.config.url.trim_end_matches('/'));
        let response = self.client.post(&url).json(&payload).send().await?;
        if !response.status().is_success() {
            return Err(AppError::Ollama(format!(
                "HTTP {} from {}",
                response.status(),
                url
            )));
        }
        let body: Value = response.json().await?;
        body.get("response")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| AppError::Ollama("response has no 'response' field".to_string()))
    }
}
