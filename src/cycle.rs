//! Полный цикл сборки: plan → build → poll → explain → publish → changelog.
//!
//! Состояние сохраняется в `[cycle].state_dir`, инструмент `abf_run_cycle`
//! возвращает `cycle_id` сразу, работа продолжается в фоне.

use crate::api::AbfApi;
use crate::config::Config;
use crate::error::{AppError, Result};
use crate::ollama::Ollama;
use rabf::commands::build::BuildOptions;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<Config>,
    pub api: AbfApi,
    pub ollama: Ollama,
    flags: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
}

impl AppState {
    pub fn new(config: Arc<Config>) -> Self {
        let api = AbfApi::new(config.clone());
        let ollama = Ollama::new(Arc::new(config.ollama.clone()));
        Self {
            config,
            api,
            ollama,
            flags: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn state_path(&self, id: &str) -> PathBuf {
        self.config.cycle.state_dir.join(format!("{}.json", id))
    }

    pub fn save(&self, state: &CycleState) -> Result<()> {
        std::fs::create_dir_all(&self.config.cycle.state_dir)
            .map_err(|e| AppError::Cycle(e.to_string()))?;
        let text = serde_json::to_string_pretty(state)?;
        std::fs::write(self.state_path(&state.id), text).map_err(|e| AppError::Cycle(e.to_string()))
    }

    pub fn load(&self, id: &str) -> Result<CycleState> {
        let text = std::fs::read_to_string(self.state_path(id))
            .map_err(|_| AppError::Cycle(format!("unknown cycle '{}'", id)))?;
        serde_json::from_str(&text).map_err(AppError::Json)
    }

    pub fn cancel(&self, id: &str) -> Result<()> {
        let flag = self
            .flags
            .lock()
            .map_err(|_| AppError::Cycle("flags lock poisoned".to_string()))?
            .get(id)
            .cloned()
            .ok_or_else(|| AppError::Cycle(format!("unknown cycle '{}'", id)))?;
        flag.store(true, Ordering::SeqCst);
        Ok(())
    }

    pub fn start(
        self: Arc<Self>,
        project: String,
        branch: Option<String>,
        arch: Vec<String>,
        auto_publish: bool,
        confirm: bool,
    ) -> Result<String> {
        if auto_publish && !confirm {
            return Err(AppError::ConfirmRequired);
        }
        if auto_publish && !self.config.mcp.enable_write {
            return Err(AppError::WriteDisabled);
        }
        if !self.config.ollama.enabled {
            return Err(AppError::OllamaDisabled);
        }
        let id = format!("cycle-{}-{}", now_secs(), uuid_short(&project));
        let initial = CycleState {
            id: id.clone(),
            project: project.clone(),
            branch: branch.clone(),
            step: "queued".to_string(),
            build_ids: vec![],
            status: None,
            plan: None,
            analysis: None,
            message: "queued".to_string(),
            updated_at: now_secs(),
        };
        self.save(&initial)?;
        let flag = Arc::new(AtomicBool::new(false));
        self.flags
            .lock()
            .map_err(|_| AppError::Cycle("flags lock poisoned".to_string()))?
            .insert(id.clone(), flag.clone());

        let state = self.clone();
        let background_id = id.clone();
        tokio::spawn(async move {
            let result = state
                .run_cycle(
                    &background_id,
                    &project,
                    branch.as_deref(),
                    &arch,
                    auto_publish,
                    flag,
                )
                .await;
            if let Err(e) = result {
                if let Ok(mut s) = state.load(&background_id) {
                    s.step = "failed".to_string();
                    s.message = e.to_string();
                    s.updated_at = now_secs();
                    let _ = state.save(&s);
                }
            }
            if let Ok(mut f) = state.flags.lock() {
                f.remove(&background_id);
            }
        });
        Ok(id)
    }

    async fn run_cycle(
        &self,
        id: &str,
        project: &str,
        branch: Option<&str>,
        arches: &[String],
        auto_publish: bool,
        flag: Arc<AtomicBool>,
    ) -> Result<()> {
        let mut state = self.load(id)?;
        state.step = "planning".to_string();
        state.updated_at = now_secs();
        self.save(&state)?;

        let plan = self
            .ollama
            .complete_json(
                "planner",
                "You are an ABF build planner. Reply with compact JSON only.",
                &format!(
                    "Plan an ABF build for project '{}', branch '{}', arches {:?}. \
                     Return JSON with fields: save_to_repository, update_type, auto_publish_status, arches.",
                    project,
                    branch.unwrap_or("default branch"),
                    arches
                ),
            )
            .await?;
        state.plan = Some(plan.clone());
        state.step = "building".to_string();
        state.updated_at = now_secs();
        self.save(&state)?;

        let cfg = self.config.abf_config();
        let save_to = plan
            .get("save_to_repository")
            .and_then(Value::as_str)
            .map(str::to_string);
        let update_type = plan
            .get("update_type")
            .and_then(Value::as_str)
            .map(str::to_string);
        let options = BuildOptions {
            project: Some(project.to_string()),
            branch: branch.map(str::to_string),
            save_to_repository: save_to,
            arches: if arches.is_empty() {
                vec![]
            } else {
                arches.to_vec()
            },
            update_type,
            auto_publish_status: plan
                .get("auto_publish_status")
                .and_then(Value::as_str)
                .map(str::to_string),
            ..Default::default()
        };
        let p = PathBuf::from(".");
        let _ = p; // BuildOptions не требует рабочей директории
        let options_for_thread = options.clone();
        tokio::task::spawn_blocking(move || rabf::commands::build::run(&cfg, options_for_thread))
            .await
            .map_err(|e| AppError::Cycle(e.to_string()))?
            .map_err(|e| AppError::Api(e.to_string()))?;

        let params = [(
            "name",
            project
                .split('/')
                .next_back()
                .unwrap_or(project)
                .to_string(),
        )];
        let list = self.api.get("build_lists", &params).await?;
        let ids = extract_build_ids(&list);
        state.build_ids = ids.clone();
        state.step = "polling".to_string();
        state.updated_at = now_secs();
        self.save(&state)?;

        let deadline = now_secs() + self.config.cycle.timeout_sec;
        let mut last_status: Option<i64> = None;
        while now_secs() < deadline {
            if flag.load(Ordering::SeqCst) {
                state.step = "aborted".to_string();
                state.message = "cancelled by user".to_string();
                state.updated_at = now_secs();
                self.save(&state)?;
                return Ok(());
            }
            tokio::time::sleep(Duration::from_secs(self.config.cycle.poll_interval_sec)).await;
            if let Some(id) = ids.first() {
                let current = self
                    .api
                    .get("build_list_by_id", &[("id", id.to_string())])
                    .await?;
                if let Some(status) = current
                    .get("build_list")
                    .and_then(|b| b.get("status"))
                    .and_then(Value::as_i64)
                {
                    last_status = Some(status);
                }
            }
            if let Some(status) = last_status {
                if is_final(status) {
                    break;
                }
            }
        }
        state.status = last_status;
        state.updated_at = now_secs();
        self.save(&state)?;

        if let Some(status) = last_status {
            if !matches!(status, 0 | 6000 | 8000 | 11000 | 12000) {
                let analysis = self
                    .ollama
                    .complete_json(
                        "explainer",
                        "You are an ABF build failure analyst. Reply with compact JSON.",
                        &format!(
                            "Build status code is {}. Explain the likely cause and propose a fix.",
                            status
                        ),
                    )
                    .await?;
                state.analysis = Some(analysis);
                state.step = "failed".to_string();
                state.message = "build finished with an error; see analysis".to_string();
                state.updated_at = now_secs();
                self.save(&state)?;
                return Ok(());
            }
        }

        if auto_publish {
            for id in &ids {
                self.api
                    .put(
                        "publish",
                        &[("id", id.to_string())],
                        &json!({ "nothing": 1 }),
                    )
                    .await?;
            }
        }
        state.step = "changelog".to_string();
        state.updated_at = now_secs();
        self.save(&state)?;
        let changelog = self
            .ollama
            .complete(
                "changelog",
                "You generate RPM %changelog entries. Output only the changelog text.",
                &format!(
                    "Write a changelog entry for project '{}' build {:?}.",
                    project, ids
                ),
            )
            .await?;
        state.message = changelog;
        state.step = "done".to_string();
        state.updated_at = now_secs();
        self.save(&state)?;
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CycleState {
    pub id: String,
    pub project: String,
    pub branch: Option<String>,
    pub step: String,
    pub build_ids: Vec<i64>,
    pub status: Option<i64>,
    pub plan: Option<Value>,
    pub analysis: Option<Value>,
    pub message: String,
    pub updated_at: u64,
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default()
}

fn uuid_short(s: &str) -> String {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let mut h = DefaultHasher::new();
    s.hash(&mut h);
    format!("{:x}", h.finish() & 0xffff)
}

fn is_final(status: i64) -> bool {
    matches!(
        status,
        0 | 1 | 2 | 3 | 4 | 666 | 5000 | 6000 | 8000 | 9000 | 11000 | 12000 | 14000
    )
}

fn extract_build_ids(value: &Value) -> Vec<i64> {
    let arrays = [value.get("build_lists"), value.get("results")];
    for arr in arrays.into_iter().flatten() {
        if let Some(items) = arr.as_array() {
            return items
                .iter()
                .filter_map(|v| v.get("id").and_then(Value::as_i64))
                .collect();
        }
    }
    vec![]
}

/// `abf://cycle/{id}` — читает состояние цикла как JSON.
pub fn read_cycle_resource(state: &AppState, id: &str) -> Result<String> {
    let path: &Path = &state.config.cycle.state_dir.join(format!("{}.json", id));
    if !path.exists() {
        return Err(AppError::Cycle(format!("unknown cycle '{}'", id)));
    }
    std::fs::read_to_string(path).map_err(|e| AppError::Cycle(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn final_statuses_are_detected() {
        for status in [
            0, 1, 2, 3, 4, 666, 5000, 6000, 8000, 9000, 11000, 12000, 14000,
        ] {
            assert!(is_final(status), "status {} must be final", status);
        }
        for status in [2000, 3000, 4000, 7000, 10000] {
            assert!(!is_final(status), "status {} must not be final", status);
        }
    }

    #[test]
    fn build_ids_are_extracted() {
        let value = serde_json::json!({
            "build_lists": [{ "id": 1 }, { "id": 2 }]
        });
        assert_eq!(extract_build_ids(&value), vec![1, 2]);
    }

    #[test]
    fn short_id_is_stable() {
        assert_eq!(uuid_short("djam/hello"), uuid_short("djam/hello"));
        assert_ne!(uuid_short("djam/hello"), uuid_short("djam/world"));
    }
}
