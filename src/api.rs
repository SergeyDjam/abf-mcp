//! Обёртка над `rabf::api::ApiClient`: все вызовы в `spawn_blocking`,
//! пути берутся только из `[endpoints]` конфига.

use crate::config::Config;
use crate::endpoints;
use crate::error::{AppError, Result};
use rabf::api::ApiClient;
use rabf::config::AbfConfig;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Clone)]
pub struct AbfApi {
    abf_config: AbfConfig,
}

impl AbfApi {
    pub fn new(config: Arc<Config>) -> Self {
        let abf_config = config.abf_config();
        Self { abf_config }
    }

    fn endpoint(&self, name: &str, params: &[(&str, &str)]) -> Result<String> {
        endpoints::path(name, params)
            .ok_or_else(|| AppError::Config(format!("unknown ABF endpoint: {}", name)))
    }

    /// Конфиг ABF (единый для rabf и MCP).
    pub fn abf_config(&self) -> &AbfConfig {
        &self.abf_config
    }

    pub async fn get(&self, name: &str, params: &[(&str, String)]) -> Result<Value> {
        let path = self.endpoint(
            name,
            &params
                .iter()
                .map(|(k, v)| (*k, v.as_str()))
                .collect::<Vec<_>>(),
        )?;
        let cfg = self.abf_config.clone();
        // Ключи и значения копируются в `spawn_blocking`: замыкание обязано быть 'static.
        let owned: Vec<(String, String)> = params
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect();
        spawn(move || {
            let refs: Vec<(&str, String)> =
                owned.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
            let client = ApiClient::new(cfg).map_err(|e| AppError::Config(e.to_string()))?;
            client
                .get_json(&path, &refs)
                .map_err(|e| AppError::Api(e.to_string()))
        })
        .await
    }

    pub async fn post(&self, name: &str, params: &[(&str, String)], body: &Value) -> Result<Value> {
        let path = self.endpoint(
            name,
            &params
                .iter()
                .map(|(k, v)| (*k, v.as_str()))
                .collect::<Vec<_>>(),
        )?;
        let cfg = self.abf_config.clone();
        let body = body.clone();
        spawn(move || {
            let client = ApiClient::new(cfg).map_err(|e| AppError::Config(e.to_string()))?;
            client
                .post_json(&path, &body)
                .map_err(|e| AppError::Api(e.to_string()))
        })
        .await
    }

    pub async fn put(&self, name: &str, params: &[(&str, String)], body: &Value) -> Result<Value> {
        let path = self.endpoint(
            name,
            &params
                .iter()
                .map(|(k, v)| (*k, v.as_str()))
                .collect::<Vec<_>>(),
        )?;
        let cfg = self.abf_config.clone();
        let body = body.clone();
        spawn(move || {
            let client = ApiClient::new(cfg).map_err(|e| AppError::Config(e.to_string()))?;
            client
                .put_json(&path, &body)
                .map_err(|e| AppError::Api(e.to_string()))
        })
        .await
    }

    pub async fn delete(
        &self,
        name: &str,
        params: &[(&str, String)],
        body: &Value,
    ) -> Result<Value> {
        let path = self.endpoint(
            name,
            &params
                .iter()
                .map(|(k, v)| (*k, v.as_str()))
                .collect::<Vec<_>>(),
        )?;
        let cfg = self.abf_config.clone();
        let body = body.clone();
        spawn(move || {
            let client = ApiClient::new(cfg).map_err(|e| AppError::Config(e.to_string()))?;
            client
                .delete_json(&path, &body)
                .map_err(|e| AppError::Api(e.to_string()))
        })
        .await
    }

    /// GET с базового URL FileStore (дедупликация по SHA1).
    pub async fn file_info(&self, sha: &str) -> Result<Value> {
        let cfg = self.abf_config.clone();
        let path = self.endpoint("file_store_info", &[])?;
        let sha = sha.to_string();
        spawn(move || {
            let client = ApiClient::new(cfg).map_err(|e| AppError::Config(e.to_string()))?;
            client
                .get_json_filestore(&path, &[("hash", sha)])
                .map_err(|e| AppError::Api(e.to_string()))
        })
        .await
    }

    pub async fn fetch_file(&self, sha: &str, dest: &Path) -> Result<()> {
        let cfg = self.abf_config.clone();
        let url = format!(
            "{}{}",
            cfg.file_store_url.trim_end_matches('/'),
            self.endpoint("file_store_fetch", &[("sha1", sha)])?
        );
        let dest = dest.to_path_buf();
        spawn(move || {
            rabf::api::filestore::download_resumable(&url, &dest, false)
                .map_err(|e| AppError::Api(e.to_string()))
        })
        .await
    }

    pub async fn upload_file(&self, path: &Path) -> Result<String> {
        let cfg = self.abf_config.clone();
        let upload_path = self.endpoint("file_store_upload", &[])?;
        let url = format!(
            "{}{}",
            cfg.file_store_url.trim_end_matches('/'),
            upload_path
        );
        let path = path.to_path_buf();
        spawn(move || {
            let local =
                rabf::utils::hash::compute_sha1(&path).map_err(|e| AppError::Api(e.to_string()))?;
            let client = ApiClient::new(cfg).map_err(|e| AppError::Config(e.to_string()))?;
            // Дедупликация: тот же SHA1 уже есть в FileStore.
            if client
                .file_exists(&local)
                .map_err(|e| AppError::Api(e.to_string()))?
                .is_some()
            {
                return Ok(local);
            }
            let file_name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .ok_or_else(|| AppError::BadRequest("invalid file name".to_string()))?;
            let content = std::fs::read(&path).map_err(|e| AppError::Api(e.to_string()))?;
            let part = reqwest::blocking::multipart::Part::bytes(content)
                .file_name(file_name)
                .mime_str("application/octet-stream")
                .map_err(|e| AppError::Api(e.to_string()))?;
            let form = reqwest::blocking::multipart::Form::new().part("file_store[file]", part);
            let response = client
                .client
                .post(&url)
                .multipart(form)
                .send()
                .map_err(|e| AppError::Api(e.to_string()))?;
            if !response.status().is_success() {
                return Err(AppError::Api(format!(
                    "upload failed: HTTP {}",
                    response.status()
                )));
            }
            let json: Value = response.json().map_err(|e| AppError::Api(e.to_string()))?;
            json.get("sha1_hash")
                .or_else(|| json.get("hash"))
                .and_then(Value::as_str)
                .map(str::to_string)
                .ok_or_else(|| AppError::Api("upload response has no sha1_hash".to_string()))
        })
        .await
    }
}

async fn spawn<T, F>(f: F) -> Result<T>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T> + Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| AppError::Join(e.to_string()))?
}

fn expand_candidate(path: &str) -> Result<PathBuf> {
    if let Some(rest) = path.strip_prefix("~/") {
        Ok(dirs::home_dir()
            .ok_or_else(|| AppError::PathNotAllowed(path.to_string()))?
            .join(rest))
    } else {
        Ok(PathBuf::from(path))
    }
}

/// Проверка существующего пути: только внутри `mcp.allowed_roots`.
pub fn check_path(cfg: &Config, path: &str) -> Result<PathBuf> {
    let candidate = expand_candidate(path)?;
    let canonical = candidate
        .canonicalize()
        .map_err(|_| AppError::PathNotAllowed(format!("does not exist: {}", path)))?;
    if cfg.mcp.allowed_roots.is_empty() {
        return Ok(canonical);
    }
    for root in &cfg.mcp.allowed_roots {
        if let Ok(root) = root.canonicalize() {
            if canonical.starts_with(&root) {
                return Ok(canonical);
            }
        }
    }
    Err(AppError::PathNotAllowed(path.to_string()))
}

/// Проверка пути для нового файла: разрешаем, если родительский каталог
/// существует и находится внутри `mcp.allowed_roots`.
pub fn check_new_path(cfg: &Config, path: &str) -> Result<PathBuf> {
    let candidate = expand_candidate(path)?;
    let parent = candidate
        .parent()
        .ok_or_else(|| AppError::PathNotAllowed(path.to_string()))?;
    let parent = parent
        .canonicalize()
        .map_err(|_| AppError::PathNotAllowed(format!("parent does not exist: {}", path)))?;
    if cfg.mcp.allowed_roots.is_empty() {
        return Ok(candidate);
    }
    for root in &cfg.mcp.allowed_roots {
        if let Ok(root) = root.canonicalize() {
            if parent.starts_with(&root) {
                return Ok(candidate);
            }
        }
    }
    Err(AppError::PathNotAllowed(path.to_string()))
}
