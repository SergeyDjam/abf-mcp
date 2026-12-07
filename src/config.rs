//! Настройки MCP-сервера.
//!
//! ABF-параметры (адреса, секреты, группа, платформа) — зона ответственности
//! `rabf`: они читаются из его штатного конфига. Здесь остаются только
//! настройки, нужные самому MCP-серверу: транспорт, гейты записи, Ollama и
//! параметры цикла.
//!
//! Конфиг читается один раз при запуске; отсутствие обязательных полей —
//! ошибка старта.

use rabf::config::AbfConfig;
use serde::Deserialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub rabf: Rabf,
    pub mcp: Mcp,
    pub ollama: Ollama,
    pub cycle: Cycle,
    /// Загружается из конфига rabf один раз в `Config::load`.
    #[serde(skip, default)]
    abf: AbfConfig,
}

/// Указание, откуда брать конфиг `rabf`. Сами ABF-настройки здесь не дублируются.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Rabf {
    /// Путь к конфигу rabf. Если не задан — штатный поиск rabf
    /// (`~/.config/abf/config.toml`, затем `~/.abfcfg`).
    pub config: Option<PathBuf>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Mcp {
    #[serde(default = "default_transports")]
    pub transports: Vec<String>,
    #[serde(default = "default_host")]
    pub http_host: String,
    #[serde(default = "default_port")]
    pub http_port: u16,
    #[serde(default)]
    pub bearer_token: Option<rabf::credentials::SecretSpec>,
    #[serde(default)]
    pub enable_write: bool,
    #[serde(default)]
    pub allowed_roots: Vec<PathBuf>,
    /// Максимальный размер текстового ответа инструмента.
    #[serde(default = "default_max_response")]
    pub max_response_bytes: usize,
}

fn default_transports() -> Vec<String> {
    vec!["stdio".to_string()]
}
fn default_host() -> String {
    "127.0.0.1".to_string()
}
fn default_port() -> u16 {
    8223
}
fn default_max_response() -> usize {
    1024 * 1024
}

#[derive(Debug, Clone, Deserialize)]
pub struct Ollama {
    #[serde(default)]
    pub enabled: bool,
    pub url: String,
    /// Роли моделей: planner / explainer / changelog.
    #[serde(default)]
    pub models: HashMap<String, String>,
    #[serde(default = "default_timeout")]
    pub timeout_sec: u64,
    #[serde(default)]
    pub max_tokens: Option<u32>,
    #[serde(default = "default_temperature")]
    pub temperature: f32,
}

fn default_temperature() -> f32 {
    0.2
}

#[derive(Debug, Clone, Deserialize)]
pub struct Cycle {
    #[serde(default = "default_poll")]
    pub poll_interval_sec: u64,
    #[serde(default = "default_cycle_timeout")]
    pub timeout_sec: u64,
    /// Число повторов при transient-ошибках опроса статуса.
    #[serde(default = "default_retries")]
    #[allow(dead_code)]
    pub max_retries: u32,
    #[serde(default = "default_state_dir")]
    pub state_dir: PathBuf,
}

fn default_poll() -> u64 {
    15
}
fn default_cycle_timeout() -> u64 {
    3600
}
fn default_retries() -> u32 {
    2
}
fn default_state_dir() -> PathBuf {
    PathBuf::from("/tmp/abf_cache/cycles")
}

fn default_timeout() -> u64 {
    30
}

impl Config {
    /// Прочитать MCP-конфиг и один раз — конфиг `rabf`.
    ///
    /// Путь к MCP-конфигу берётся из аргумента или `ABF_MCP_CONFIG`.
    pub fn load(path: Option<PathBuf>) -> Result<Self, String> {
        let path = path
            .or_else(|| std::env::var_os("ABF_MCP_CONFIG").map(PathBuf::from))
            .ok_or_else(|| {
                "MCP config path required (use ABF_MCP_CONFIG or first CLI argument)".to_string()
            })?;
        let text = std::fs::read_to_string(&path)
            .map_err(|e| format!("cannot read {}: {}", path.display(), e))?;
        let mut cfg: Config = toml::from_str(&text)
            .map_err(|e| format!("invalid config {}: {}", path.display(), e))?;
        cfg.validate()?;
        cfg.abf = load_rabf(&cfg.rabf)?;
        Ok(cfg)
    }

    fn validate(&self) -> Result<(), String> {
        if self.mcp.transports.is_empty() {
            return Err("mcp.transports must not be empty".to_string());
        }
        for transport in &self.mcp.transports {
            if transport != "stdio" && transport != "http" {
                return Err(format!(
                    "unknown transport '{}': expected 'stdio' or 'http'",
                    transport
                ));
            }
        }
        if self.ollama.enabled {
            if self.ollama.url.trim().is_empty() {
                return Err("ollama.url must not be empty".to_string());
            }
            for role in ["planner", "explainer", "changelog"] {
                if self
                    .ollama
                    .models
                    .get(role)
                    .map(String::as_str)
                    .unwrap_or("")
                    .is_empty()
                {
                    return Err(format!(
                        "ollama.models.{} must be defined when ollama is enabled",
                        role
                    ));
                }
            }
        }
        if self.cycle.poll_interval_sec == 0 {
            return Err("cycle.poll_interval_sec must be greater than 0".to_string());
        }
        Ok(())
    }

    /// Конфиг ABF, уже загруженный из штатного конфига `rabf`.
    pub fn abf_config(&self) -> AbfConfig {
        self.abf.clone()
    }

    /// Публичный адрес MCP-сервера для инструкций клиенту.
    pub fn server_url(&self) -> String {
        if self.mcp.transports.iter().any(|t| t == "http") {
            format!("http://{}:{}/mcp", self.mcp.http_host, self.mcp.http_port)
        } else {
            "stdio".to_string()
        }
    }

    /// Bearer-токен для HTTP-транспорта: только `plain` и `env` (без вызовов
    /// keyring/Vault в сетевом middleware). `None` — авторизация выключена.
    pub fn bearer_token(&self) -> Option<String> {
        use rabf::credentials::SecretBackend;
        let spec = self.mcp.bearer_token.as_ref()?;
        match spec.source {
            SecretBackend::Plain => Some(spec.value.clone()),
            SecretBackend::Env => std::env::var(&spec.value).ok(),
            _ => None,
        }
    }
}

fn load_rabf(rabf: &Rabf) -> Result<AbfConfig, String> {
    match rabf.config.as_deref().map(expand_tilde) {
        Some(path) => {
            let is_toml = path.extension().and_then(|e| e.to_str()) == Some("toml");
            let result = if is_toml {
                AbfConfig::load_toml(&path)
            } else {
                AbfConfig::load_legacy_ini(&path)
            };
            result.map_err(|e| format!("rabf config {}: {}", path.display(), e))
        }
        None => {
            // Штатный поиск rabf, но без миграционных сообщений в stdout:
            // stdout занят MCP-протоколом.
            let toml_path = AbfConfig::toml_path().map_err(|e| format!("rabf config: {}", e))?;
            if toml_path.exists() {
                return AbfConfig::load_toml(&toml_path)
                    .map_err(|e| format!("rabf config {}: {}", toml_path.display(), e));
            }
            let ini_path = AbfConfig::legacy_path().map_err(|e| format!("rabf config: {}", e))?;
            if ini_path.exists() {
                return AbfConfig::load_legacy_ini(&ini_path)
                    .map_err(|e| format!("rabf config {}: {}", ini_path.display(), e));
            }
            AbfConfig::load().map_err(|e| format!("rabf config: {}", e))
        }
    }
}

fn expand_tilde(path: &Path) -> PathBuf {
    match path.to_str().and_then(|s| s.strip_prefix("~/")) {
        Some(rest) => dirs::home_dir()
            .map(|home| home.join(rest))
            .unwrap_or_else(|| path.to_path_buf()),
        None => path.to_path_buf(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("abf-mcp-test-{}-{}", std::process::id(), name))
    }

    fn example() -> Config {
        toml::from_str(include_str!("../config.example.toml")).expect("example config parses")
    }

    #[test]
    fn example_config_is_valid() {
        let cfg = example();
        cfg.validate().expect("example config validates");
    }

    #[test]
    fn rabf_config_is_loaded_from_rabf_level() {
        let rabf_path = temp_path("rabf.toml");
        let mcp_path = temp_path("mcp.toml");
        std::fs::write(
            &rabf_path,
            r#"
api_url = "https://example.test"
file_store_url = "https://fs.example.test"
git_uri = "ssh://git@example.test"
login = { source = "plain", value = "u" }
password = { source = "plain", value = "p" }
default_group = "grp"
default_build_platform = "cooker"
"#,
        )
        .unwrap();
        let mut mcp = std::fs::File::create(&mcp_path).unwrap();
        write!(
            mcp,
            r#"
[rabf]
config = "{}"

[mcp]
transports = ["stdio"]

[ollama]
enabled = false
url = "http://127.0.0.1:11434"

[cycle]
"#,
            rabf_path.display()
        )
        .unwrap();
        drop(mcp);

        let cfg = Config::load(Some(mcp_path.clone())).expect("config loads");
        let abf = cfg.abf_config();
        assert_eq!(abf.api_url, "https://example.test");
        assert_eq!(abf.default_build_platform, "cooker");

        let _ = std::fs::remove_file(&rabf_path);
        let _ = std::fs::remove_file(&mcp_path);
    }

    #[test]
    fn default_port_is_8223() {
        assert_eq!(default_port(), 8223);
        let cfg: Config = toml::from_str(
            r#"
[mcp]
[ollama]
url = "http://127.0.0.1:11434"
[cycle]
"#,
        )
        .unwrap();
        assert_eq!(cfg.mcp.http_port, 8223);
    }

    #[test]
    fn server_url_reflects_transport() {
        let mut cfg = example();
        assert_eq!(cfg.server_url(), "stdio");
        cfg.mcp.transports = vec!["http".to_string()];
        cfg.mcp.http_host = "127.0.0.1".to_string();
        cfg.mcp.http_port = 8223;
        assert_eq!(cfg.server_url(), "http://127.0.0.1:8223/mcp");
    }

    #[test]
    fn unknown_transport_is_rejected() {
        let mut cfg = example();
        cfg.mcp.transports = vec!["tcp".to_string()];
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn ollama_requires_models_when_enabled() {
        let mut cfg = example();
        cfg.ollama.enabled = true;
        cfg.ollama.models.clear();
        assert!(cfg.validate().is_err());
    }
}
