//! Обёртка над `rabf::api::ApiClient`: все вызовы в `spawn_blocking`,
//! пути берутся только из `[endpoints]` конфига.

use crate::config::Config;
use crate::endpoints;
use crate::error::{AppError, Result};
use rabf::api::ApiClient;
use rabf::config::AbfConfig;
use serde_json::Value;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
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

    /// Прочитать произвольный URL ABF с Basic Auth (raw-файл git-проекта).
    /// Не является частью `/api/v1`, поэтому URL строится вызывающим кодом.
    pub async fn fetch_raw(&self, url: &str, max_bytes: usize) -> Result<RawFile> {
        let cfg = self.abf_config.clone();
        let url = url.to_string();
        spawn(move || {
            let client = ApiClient::new(cfg).map_err(|e| AppError::Config(e.to_string()))?;
            let response = client.client.get(&url).send()?;
            let status = response.status();
            let content_type = response
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("application/octet-stream")
                .to_string();

            if !status.is_success() {
                let mut body = String::new();
                let _ = response
                    .take(4096)
                    .read_to_string(&mut body)
                    .map_err(|e| AppError::Api(e.to_string()));
                return Err(AppError::Api(format!("HTTP {}: {}", status, body.trim())));
            }

            let mut buffer = Vec::new();
            response
                .take(max_bytes as u64 + 1)
                .read_to_end(&mut buffer)
                .map_err(|e| AppError::Api(e.to_string()))?;
            let truncated = buffer.len() > max_bytes;
            buffer.truncate(max_bytes);
            let text = String::from_utf8_lossy(&buffer).to_string();
            Ok(RawFile {
                content_type,
                text,
                bytes: buffer.len(),
                truncated,
            })
        })
        .await
    }

    /// Fallback: прочитать файл через git-кэш (`git show`), если raw-URL
    /// закрыт Anubis/бот-защитой.
    pub async fn read_git_file(
        &self,
        owner: &str,
        repo: &str,
        branch: &str,
        path: &str,
        max_bytes: usize,
    ) -> Result<RawFile> {
        let cfg = self.abf_config.clone();
        let owner = owner.to_string();
        let repo = repo.to_string();
        let branch = branch.to_string();
        let path = path.to_string();
        spawn(move || git_read_blocking(&cfg, &owner, &repo, &branch, &path, max_bytes)).await
    }

    /// Fallback: список *.spec в корне ветки через git-кэш.
    pub async fn list_git_specs(
        &self,
        owner: &str,
        repo: &str,
        branch: &str,
    ) -> Result<Vec<String>> {
        let cfg = self.abf_config.clone();
        let owner = owner.to_string();
        let repo = repo.to_string();
        let branch = branch.to_string();
        spawn(move || git_list_specs_blocking(&cfg, &owner, &repo, &branch)).await
    }
}

fn sanitize_segment(value: &str) -> String {
    value
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn git_project_url(cfg: &AbfConfig, owner: &str, repo: &str) -> String {
    let base = cfg.git_uri.trim_end_matches(['/', ':']);
    let project = format!("{}/{}", owner, repo);
    if base.starts_with("git@") {
        format!("{}:{}.git", base, project)
    } else {
        format!("{}/{}.git", base, project)
    }
}

fn git_cache_dir(owner: &str, repo: &str) -> PathBuf {
    std::env::temp_dir()
        .join("abf_cache")
        .join("git")
        .join(sanitize_segment(owner))
        .join(format!("{}.git", sanitize_segment(repo)))
}

fn git_command() -> Command {
    let mut command = Command::new("git");
    command.env("GIT_TERMINAL_PROMPT", "0");
    command
}

fn ensure_git_cache(cfg: &AbfConfig, owner: &str, repo: &str, branch: &str) -> Result<PathBuf> {
    let cache = git_cache_dir(owner, repo);
    let url = git_project_url(cfg, owner, repo);
    if !cache.join("HEAD").exists() {
        if let Some(parent) = cache.parent() {
            std::fs::create_dir_all(parent).map_err(|e| AppError::Api(e.to_string()))?;
        }
        let cache_arg = cache.to_string_lossy().to_string();
        let mut clone = git_command();
        clone.args([
            "clone",
            "--bare",
            "--filter=blob:none",
            "--depth",
            "1",
            "--branch",
            branch,
            &url,
            &cache_arg,
        ]);
        let output = clone.output().map_err(|e| AppError::Api(e.to_string()))?;
        if !output.status.success() {
            let _ = std::fs::remove_dir_all(&cache);
            let mut fallback = git_command();
            fallback.args([
                "clone", "--bare", "--depth", "1", "--branch", branch, &url, &cache_arg,
            ]);
            let output = fallback
                .output()
                .map_err(|e| AppError::Api(e.to_string()))?;
            if !output.status.success() {
                return Err(AppError::Api(format!(
                    "git clone failed: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                )));
            }
        }
    } else {
        let cache_arg = cache.to_string_lossy().to_string();
        let refspec = format!("+refs/heads/{}:refs/heads/{}", branch, branch);
        let _ = git_command()
            .args([
                "-C", &cache_arg, "fetch", "--depth", "1", "origin", &refspec,
            ])
            .output();
    }
    Ok(cache)
}

fn git_read_blocking(
    cfg: &AbfConfig,
    owner: &str,
    repo: &str,
    branch: &str,
    path: &str,
    max_bytes: usize,
) -> Result<RawFile> {
    let cache = ensure_git_cache(cfg, owner, repo, branch)?;
    let cache_arg = cache.to_string_lossy().to_string();
    let spec = format!("refs/heads/{}:{}", branch, path.trim_start_matches('/'));
    let output = git_command()
        .args(["-C", &cache_arg, "show", &spec])
        .output()
        .map_err(|e| AppError::Api(e.to_string()))?;
    if !output.status.success() {
        return Err(AppError::Api(format!(
            "git show failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let truncated = output.stdout.len() > max_bytes;
    let bytes = &output.stdout[..output.stdout.len().min(max_bytes)];
    Ok(RawFile {
        content_type: "text/plain; charset=utf-8".to_string(),
        text: String::from_utf8_lossy(bytes).to_string(),
        bytes: bytes.len(),
        truncated,
    })
}

fn git_list_specs_blocking(
    cfg: &AbfConfig,
    owner: &str,
    repo: &str,
    branch: &str,
) -> Result<Vec<String>> {
    let cache = ensure_git_cache(cfg, owner, repo, branch)?;
    let cache_arg = cache.to_string_lossy().to_string();
    let reference = format!("refs/heads/{}", branch);
    let output = git_command()
        .args(["-C", &cache_arg, "ls-tree", "--name-only", &reference])
        .output()
        .map_err(|e| AppError::Api(e.to_string()))?;
    if !output.status.success() {
        return Err(AppError::Api(format!(
            "git ls-tree failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|name| name.ends_with(".spec"))
        .map(str::to_string)
        .collect())
}

#[derive(Debug, Clone)]
pub struct RawFile {
    pub content_type: String,
    pub text: String,
    pub bytes: usize,
    pub truncated: bool,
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
#[cfg(test)]
mod tests {
    use super::*;

    fn git(args: &[&str], cwd: &Path) {
        let status = Command::new("git")
            .args(args)
            .current_dir(cwd)
            .env("GIT_AUTHOR_NAME", "test")
            .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
            .env("GIT_COMMITTER_NAME", "test")
            .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
            .status()
            .unwrap();
        assert!(status.success(), "git {:?} failed", args);
    }

    #[test]
    fn git_fallback_reads_file_from_bare_repo() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base =
            std::env::temp_dir().join(format!("abf-mcp-git-test-{}-{}", std::process::id(), nanos));
        let work = base.join("work");
        let owner = format!("owner{}", std::process::id());
        let repo = format!("repo{}", nanos);
        let bare = base
            .join("remote")
            .join(&owner)
            .join(format!("{}.git", repo));
        std::fs::create_dir_all(&work).unwrap();
        std::fs::create_dir_all(bare.parent().unwrap()).unwrap();

        git(&["init"], &work);
        git(&["checkout", "-b", "test"], &work);
        std::fs::write(work.join("pkg.spec"), "Name: pkg\nVersion: 1\n").unwrap();
        git(&["add", "pkg.spec"], &work);
        git(&["commit", "-m", "init"], &work);
        git(
            &[
                "clone",
                "--bare",
                work.to_str().unwrap(),
                bare.to_str().unwrap(),
            ],
            &base,
        );

        let mut cfg = AbfConfig::default();
        cfg.git_uri = base.join("remote").to_string_lossy().to_string();
        let file = git_read_blocking(&cfg, &owner, &repo, "test", "pkg.spec", 1024).unwrap();
        assert!(file.text.contains("Name: pkg"));
        assert!(!file.truncated);

        let _ = std::fs::remove_dir_all(&base);
    }
}
