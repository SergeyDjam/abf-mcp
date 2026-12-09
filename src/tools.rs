//! Инструменты MCP. Все пути ABF берутся из `[endpoints]` конфига.

use crate::api::check_path;
use crate::cycle::{read_cycle_resource, AppState};
use crate::error::{ok_json, ok_text, AppError, AppResult};
use rmcp::handler::server::router::prompt::PromptRouter;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{
    CallToolResult, GetPromptResult, Implementation, ListResourceTemplatesResult,
    ListResourcesResult, PaginatedRequestParams, PromptMessage, ReadResourceRequestParams,
    ReadResourceResponse, Resource, ResourceContents, ResourceTemplate, Role, ServerCapabilities,
    ServerConfig,
};
use rmcp::service::RequestContext;
use rmcp::{
    prompt, prompt_handler, prompt_router, schemars::JsonSchema, tool, tool_handler, tool_router,
    ErrorData, RoleServer, ServerHandler,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Clone)]
pub struct AbfMcpServer {
    // Роутеры создаются макросами и используются через #[tool_handler]/#[prompt_handler].
    #[allow(dead_code)]
    pub tool_router: ToolRouter<Self>,
    #[allow(dead_code)]
    pub prompt_router: PromptRouter<Self>,
    pub state: Arc<AppState>,
}

#[tool_router]
impl AbfMcpServer {
    pub fn new(state: Arc<AppState>) -> Self {
        Self {
            tool_router: Self::tool_router(),
            prompt_router: Self::prompt_router(),
            state,
        }
    }

    fn gate(&self, confirm: bool, destructive: bool) -> AppResult<()> {
        if !self.state.config.mcp.enable_write {
            return Err(AppError::WriteDisabled);
        }
        if destructive && !confirm {
            return Err(AppError::ConfirmRequired);
        }
        Ok(())
    }

    fn response<T: serde::Serialize>(&self, result: AppResult<T>) -> CallToolResult {
        match result {
            Ok(v) => match serde_json::to_string_pretty(&v) {
                Ok(text) => {
                    let max = self.state.config.mcp.max_response_bytes;
                    if text.len() <= max {
                        ok_text(text)
                    } else {
                        let mut end = max.min(text.len());
                        while !text.is_char_boundary(end) {
                            end -= 1;
                        }
                        ok_text(format!("{}… [truncated at {} bytes]", &text[..end], max))
                    }
                }
                Err(e) => AppError::Json(e).to_tool_result(),
            },
            Err(e) => e.to_tool_result(),
        }
    }

    // ---------- read-only ----------

    #[tool(
        description = "Search ABF users, groups, platforms or projects",
        annotations(read_only_hint = true, open_world_hint = true)
    )]
    pub async fn abf_search(
        &self,
        Parameters(args): Parameters<SearchArgs>,
    ) -> AppResult<CallToolResult> {
        Ok(self.response(
            self.state
                .api
                .get(
                    "search",
                    &[
                        ("type", args.kind),
                        ("query", args.query),
                        ("per_page", "100".to_string()),
                    ],
                )
                .await,
        ))
    }

    #[tool(
        description = "List ABF platforms, users, groups or projects with pagination. \
                       For repositories use abf_owner_repositories / abf_repository_projects.",
        annotations(read_only_hint = true, open_world_hint = true)
    )]
    pub async fn abf_info(
        &self,
        Parameters(args): Parameters<InfoArgs>,
    ) -> AppResult<CallToolResult> {
        const ALLOWED: &[&str] = &["platforms", "projects", "users", "groups"];
        let kind = args.kind;
        if !ALLOWED.contains(&kind.as_str()) {
            let hint = if kind == "repositories" {
                "global repositories list is not available; use abf_owner_repositories \
                 or abf_repository_projects"
            } else {
                "allowed kinds: platforms, projects, users, groups"
            };
            return Ok(AppError::BadRequest(hint.to_string()).to_tool_result());
        }
        let page = args.page.unwrap_or(1).max(1);
        let per_page = args.per_page.unwrap_or(100).clamp(1, 100);
        let mut items = if kind == "platforms" {
            self.fetch_platforms().await?
        } else {
            let params = vec![
                ("type", kind.clone()),
                ("page", page.to_string()),
                ("per_page", per_page.to_string()),
            ];
            let value = self.state.api.get("list", &params).await?;
            value
                .get(&kind)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        };
        // `-o` ограничивает набор полей, как в эталонном `info`.
        items = filter_output(items, &args.output);
        // Фильтры API применяет только к уже полученной странице.
        if !args.filters.is_empty() {
            items.retain(|item| {
                let haystack = item.to_string();
                args.filters.iter().all(|f| {
                    f.split_once('=')
                        .map(|(_, v)| haystack.contains(v.trim()))
                        .unwrap_or(true)
                })
            });
        }
        Ok(self.response(Ok(paginated(items, page, per_page, &kind))))
    }

    /// Список платформ с фолбэком на search, если `/platforms.json` недоступен.
    async fn fetch_platforms(&self) -> AppResult<Vec<Value>> {
        if let Ok(value) = self.state.api.get("platforms", &[]).await {
            let items = value
                .get("platforms")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            if !items.is_empty() {
                return Ok(items);
            }
        }
        let value = self
            .state
            .api
            .get(
                "search",
                &[
                    ("type", "platforms".to_string()),
                    ("query", String::new()),
                    ("per_page", "100".to_string()),
                ],
            )
            .await?;
        Ok(value
            .get("results")
            .and_then(|r| r.get("platforms"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default())
    }

    #[tool(
        description = "Get ABF project by [owner/]name, optionally with git refs",
        annotations(read_only_hint = true, open_world_hint = true)
    )]
    pub async fn abf_project_get(
        &self,
        Parameters(args): Parameters<ProjectArgs>,
    ) -> AppResult<CallToolResult> {
        let parts: Vec<&str> = args.name.trim_end_matches('/').split('/').collect();
        let (owner, name) = match parts.as_slice() {
            [n] => (
                self.state.api.abf_config().default_group.clone(),
                n.to_string(),
            ),
            [o, n] => (o.to_string(), n.to_string()),
            _ => {
                return Ok(AppError::BadRequest("use [owner/]project".to_string()).to_tool_result())
            }
        };
        let id_json = self
            .state
            .api
            .get(
                "project_get_id",
                &[("name", name.clone()), ("owner", owner)],
            )
            .await;
        let id_json = match id_json {
            Ok(v) => v,
            Err(e) => return Ok(e.to_tool_result()),
        };
        let id = id_json
            .get("project")
            .and_then(|p| p.get("id"))
            .and_then(Value::as_i64)
            .ok_or_else(|| AppError::Api("cannot resolve project id".to_string()));
        let id = match id {
            Ok(v) => v,
            Err(e) => return Ok(e.to_tool_result()),
        };
        let mut result = match self
            .state
            .api
            .get("project_by_id", &[("id", id.to_string())])
            .await
        {
            Ok(v) => v,
            Err(e) => return Ok(e.to_tool_result()),
        };
        if args.include_refs {
            if let Ok(refs) = self
                .state
                .api
                .get("project_refs", &[("id", id.to_string())])
                .await
            {
                result["refs"] = refs;
            }
        }
        Ok(self.response(Ok(result)))
    }

    #[tool(
        description = "Read one file from an ABF git project (raw URL, Basic Auth) without cloning. \
                       Example: project='djam/0ad', path='0ad.spec', branch='rosa2016.1'.",
        annotations(read_only_hint = true, open_world_hint = true)
    )]
    pub async fn abf_project_file(
        &self,
        Parameters(args): Parameters<ProjectFileArgs>,
    ) -> AppResult<CallToolResult> {
        let max_bytes = args
            .max_bytes
            .unwrap_or(1024 * 1024)
            .clamp(256, 8 * 1024 * 1024);
        let (owner, repo, default_branch) = match self.project_meta(&args.project).await {
            Ok(v) => v,
            Err(e) => return Ok(e.to_tool_result()),
        };
        let branch = args.branch.unwrap_or(default_branch);
        let path = args.path.trim_start_matches('/').to_string();
        match self
            .read_project_file(&owner, &repo, &branch, &path, max_bytes)
            .await
        {
            Ok(raw) => Ok(self.response(Ok(json!({
                "project": format!("{}/{}", owner, repo),
                "branch": branch,
                "path": path,
                "content_type": raw.content_type,
                "bytes": raw.bytes,
                "truncated": raw.truncated,
                "content": raw.text,
            })))),
            Err(e) => Ok(e.to_tool_result()),
        }
    }

    #[tool(
        description = "Read the RPM .spec file from the root of an ABF project branch without cloning. \
                       Tries <project>.spec, then scans the branch listing for *.spec.",
        annotations(read_only_hint = true, open_world_hint = true)
    )]
    pub async fn abf_spec_get(
        &self,
        Parameters(args): Parameters<SpecArgs>,
    ) -> AppResult<CallToolResult> {
        let (owner, repo, default_branch) = match self.project_meta(&args.project).await {
            Ok(v) => v,
            Err(e) => return Ok(e.to_tool_result()),
        };
        let branch = args.branch.unwrap_or(default_branch);
        let api_url = &self.state.api.abf_config().api_url;

        let mut candidates: Vec<String> = Vec::new();
        if let Some(path) = args.path {
            candidates.push(path);
        } else {
            candidates.push(format!("{}.spec", repo));
            let listing_url = format!(
                "{}/{}/{}/src/branch/{}/",
                api_url.trim_end_matches('/'),
                owner,
                repo,
                encode_ref(&branch)
            );
            let listing = self
                .state
                .api
                .fetch_raw(&listing_url, 2 * 1024 * 1024)
                .await;
            if let Ok(raw) = listing {
                if is_anubis(&raw.text) {
                    if let Ok(specs) = self.state.api.list_git_specs(&owner, &repo, &branch).await {
                        for path in specs {
                            if !candidates.contains(&path) {
                                candidates.push(path);
                            }
                        }
                    }
                } else {
                    for path in extract_spec_paths(&raw.text) {
                        if !candidates.contains(&path) {
                            candidates.push(path);
                        }
                    }
                }
            } else if let Ok(specs) = self.state.api.list_git_specs(&owner, &repo, &branch).await {
                for path in specs {
                    if !candidates.contains(&path) {
                        candidates.push(path);
                    }
                }
            }
        }

        let mut last_error = None;
        for path in &candidates {
            match self
                .read_project_file(&owner, &repo, &branch, path, 2 * 1024 * 1024)
                .await
            {
                Ok(raw) => {
                    return Ok(self.response(Ok(json!({
                        "project": format!("{}/{}", owner, repo),
                        "branch": branch,
                        "path": path,
                        "content_type": raw.content_type,
                        "bytes": raw.bytes,
                        "truncated": raw.truncated,
                        "content": raw.text,
                    }))))
                }
                Err(e) if e.code() == "ABF_NOT_FOUND" => last_error = Some(e),
                Err(e) => last_error = Some(e),
            }
        }
        Ok(last_error
            .unwrap_or_else(|| {
                AppError::BadRequest(
                    "spec not found; pass path explicitly or check the branch".to_string(),
                )
            })
            .to_tool_result())
    }

    #[tool(
        description = "List ABF platforms (optionally filtered by type)",
        annotations(read_only_hint = true, open_world_hint = true)
    )]
    pub async fn abf_platform_list(
        &self,
        Parameters(args): Parameters<OptionalTypeArgs>,
    ) -> AppResult<CallToolResult> {
        let mut items = self.fetch_platforms().await?;
        if let Some(kind) = args.kind {
            items.retain(|p| {
                p.get("platform_type")
                    .and_then(Value::as_str)
                    .map(|t| t == kind)
                    .unwrap_or(false)
            });
        }
        Ok(self.response(Ok(json!({ "platforms": items }))))
    }

    #[tool(description = "Get platform by id", annotations(read_only_hint = true))]
    pub async fn abf_platform_get(
        &self,
        Parameters(args): Parameters<IdArgs>,
    ) -> AppResult<CallToolResult> {
        Ok(self.response(
            self.state
                .api
                .get("platform_by_id", &[("id", args.id.to_string())])
                .await,
        ))
    }

    #[tool(
        description = "List platforms available for creating build lists (platforms_for_build)",
        annotations(read_only_hint = true)
    )]
    pub async fn abf_platform_list_for_build(&self) -> AppResult<CallToolResult> {
        Ok(self.response(self.state.api.get("platforms_for_build", &[]).await))
    }

    #[tool(description = "List architectures", annotations(read_only_hint = true))]
    pub async fn abf_arch_list(&self) -> AppResult<CallToolResult> {
        Ok(self.response(self.state.api.get("arches", &[]).await))
    }

    #[tool(
        description = "Get user by login or id",
        annotations(read_only_hint = true)
    )]
    pub async fn abf_user_get(
        &self,
        Parameters(args): Parameters<UserArgs>,
    ) -> AppResult<CallToolResult> {
        let (endpoint, value) = match (args.id, args.login) {
            (Some(id), None) => ("user_by_id", id.to_string()),
            (None, Some(login)) => ("user_by_login", login),
            _ => {
                return Ok(
                    AppError::BadRequest("specify either id or login".to_string()).to_tool_result(),
                )
            }
        };
        Ok(self.response(self.state.api.get(endpoint, &[("user", value)]).await))
    }

    #[tool(
        description = "Get the current authenticated ABF user (account info without guessing login)",
        annotations(read_only_hint = true)
    )]
    pub async fn abf_user_current(&self) -> AppResult<CallToolResult> {
        Ok(self.response(self.state.api.get("user_current", &[]).await))
    }

    #[tool(
        description = "List groups of the authenticated ABF user (owned and member groups)",
        annotations(read_only_hint = true)
    )]
    pub async fn abf_group_list(&self) -> AppResult<CallToolResult> {
        Ok(self.response(self.state.api.get("group_list", &[]).await))
    }

    #[tool(description = "Get group by id", annotations(read_only_hint = true))]
    pub async fn abf_group_get(
        &self,
        Parameters(args): Parameters<IdArgs>,
    ) -> AppResult<CallToolResult> {
        Ok(self.response(
            self.state
                .api
                .get("group_by_id", &[("id", args.id.to_string())])
                .await,
        ))
    }

    #[tool(
        description = "List members of a project, group or platform",
        annotations(read_only_hint = true)
    )]
    pub async fn abf_members(
        &self,
        Parameters(args): Parameters<MembersArgs>,
    ) -> AppResult<CallToolResult> {
        let endpoint = match crate::endpoints::members_endpoint(&args.kind) {
            Some(e) => e,
            None => {
                return Ok(AppError::BadRequest(
                    "kind must be project, group or platform".to_string(),
                )
                .to_tool_result())
            }
        };
        Ok(self.response(
            self.state
                .api
                .get(endpoint, &[("id", args.id.to_string())])
                .await,
        ))
    }

    #[tool(
        description = "Get repository by id",
        annotations(read_only_hint = true)
    )]
    pub async fn abf_repository_get(
        &self,
        Parameters(args): Parameters<IdArgs>,
    ) -> AppResult<CallToolResult> {
        Ok(self.response(
            self.state
                .api
                .get("repository_by_id", &[("id", args.id.to_string())])
                .await,
        ))
    }

    #[tool(
        description = "List projects attached to a repository, paginated (server-side filter; \
                       use this instead of scanning all projects)",
        annotations(read_only_hint = true, open_world_hint = true)
    )]
    pub async fn abf_repository_projects(
        &self,
        Parameters(args): Parameters<RepoProjectsArgs>,
    ) -> AppResult<CallToolResult> {
        let page = args.page.unwrap_or(1).max(1);
        let per_page = args.per_page.unwrap_or(100).clamp(1, 100);
        let items = self
            .fetch_repository_projects(args.repository_id, page, per_page)
            .await?;
        Ok(self.response(Ok(paginated(items, page, per_page, "projects"))))
    }

    #[tool(
        description = "Resolve an ABF owner (user/group) to personal platforms and their \
                       repositories. Replaces scanning all projects for an owner.",
        annotations(read_only_hint = true, open_world_hint = true)
    )]
    pub async fn abf_owner_repositories(
        &self,
        Parameters(args): Parameters<OwnerReposArgs>,
    ) -> AppResult<CallToolResult> {
        let (platforms, repositories) = self.owner_repositories(&args.owner).await?;
        Ok(self.response(Ok(json!({
            "owner": args.owner,
            "platforms": platforms,
            "repositories": repositories,
            "repository_count": repositories.len(),
        }))))
    }

    #[tool(
        description = "Export all projects of an owner or repository to CSV/JSON, \
                       paginating server-side. Without path returns content inline; \
                       with path writes under mcp.allowed_roots.",
        annotations(destructive_hint = true)
    )]
    pub async fn abf_export_repository_projects(
        &self,
        Parameters(args): Parameters<ExportProjectsArgs>,
    ) -> AppResult<CallToolResult> {
        // Локальный экспорт не меняет состояние ABF. Если задан path —
        // пишем файл (нужен confirm и allowed_roots), иначе возвращаем
        // CSV/JSON прямо в ответ.
        if args.path.is_some() && !args.confirm {
            return Ok(AppError::ConfirmRequired.to_tool_result());
        }
        let format = args.format.to_ascii_lowercase();
        if format != "csv" && format != "json" {
            return Ok(
                AppError::BadRequest("format must be 'csv' or 'json'".to_string()).to_tool_result(),
            );
        }
        let per_page = args.per_page.unwrap_or(100).clamp(1, 100);
        let max_pages = args.max_pages.unwrap_or(500).clamp(1, 5000);

        let repositories = match (args.repository_id, args.owner.as_deref()) {
            (Some(id), _) => {
                let value = self
                    .state
                    .api
                    .get("repository_by_id", &[("id", id.to_string())])
                    .await?;
                let repo = value.get("repository").cloned().unwrap_or(Value::Null);
                vec![json!({
                    "id": id,
                    "name": repo.get("name").and_then(Value::as_str).unwrap_or(""),
                    "platform": repo.get("platform").and_then(|p| p.get("name")).and_then(Value::as_str).unwrap_or(""),
                })]
            }
            (None, Some(owner)) => self.owner_repositories(owner).await?.1,
            (None, None) => {
                return Ok(
                    AppError::BadRequest("specify owner or repository_id".to_string())
                        .to_tool_result(),
                )
            }
        };
        if repositories.is_empty() {
            return Ok(AppError::BadRequest(
                "no repositories found for the requested owner/repository".to_string(),
            )
            .to_tool_result());
        }

        let mut rows: Vec<Value> = Vec::new();
        let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut pages_fetched = 0usize;
        let mut truncated = false;
        for repo in &repositories {
            let repository_id = repo.get("id").and_then(Value::as_i64).unwrap_or(0);
            let repository_name = repo.get("name").and_then(Value::as_str).unwrap_or("");
            let platform = repo.get("platform").and_then(Value::as_str).unwrap_or("");
            if repository_id == 0 {
                continue;
            }
            for page in 1..=max_pages {
                pages_fetched += 1;
                let items = self
                    .fetch_repository_projects(repository_id, page, per_page)
                    .await?;
                if items.is_empty() {
                    break;
                }
                for project in &items {
                    let fullname = project
                        .get("fullname")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if !seen.insert(format!("{}|{}", repository_id, fullname)) {
                        continue;
                    }
                    rows.push(json!({
                        "project": fullname,
                        "repository": repository_name,
                        "platform": platform,
                        "repository_id": repository_id,
                        "project_id": project.get("id").and_then(Value::as_i64).unwrap_or(0),
                    }));
                }
                if items.len() < per_page as usize {
                    break;
                }
                if page == max_pages {
                    truncated = true;
                }
            }
        }

        let text = if format == "csv" {
            rows_to_csv(&rows)
        } else {
            serde_json::to_string_pretty(&rows)?
        };
        let mut summary = json!({
            "format": format,
            "rows": rows.len(),
            "repositories": repositories.len(),
            "pages_fetched": pages_fetched,
            "truncated": truncated,
        });
        if let Some(path) = args.path {
            let out_path = match crate::api::check_new_path(&self.state.config, &path) {
                Ok(p) => p,
                Err(e) => return Ok(e.to_tool_result()),
            };
            if let Err(e) = std::fs::write(&out_path, &text) {
                return Ok(
                    AppError::Api(format!("cannot write {}: {}", out_path.display(), e))
                        .to_tool_result(),
                );
            }
            summary["path"] = json!(out_path.display().to_string());
        } else {
            // Без path возвращаем данные клиенту: сервер может работать в
            // другом файловом пространстве, чем рабочая директория агента.
            summary["content"] = json!(text);
        }
        Ok(self.response(Ok(summary)))
    }

    #[tool(
        description = "Get build task status, logs and metadata",
        annotations(read_only_hint = true)
    )]
    pub async fn abf_build_get(
        &self,
        Parameters(args): Parameters<IdArgs>,
    ) -> AppResult<CallToolResult> {
        Ok(self.response(
            self.state
                .api
                .get("build_list_by_id", &[("id", args.id.to_string())])
                .await,
        ))
    }

    #[tool(
        description = "Perform a build-list action: cancel, publish_testing, rerun_tests, \
                       reject_publish or create_container",
        annotations(destructive_hint = true)
    )]
    pub async fn abf_build_action(
        &self,
        Parameters(args): Parameters<BuildActionArgs>,
    ) -> AppResult<CallToolResult> {
        if let Err(e) = self.gate(args.confirm, true) {
            return Ok(e.to_tool_result());
        }
        let endpoint = match crate::endpoints::build_action_endpoint(&args.action) {
            Some(e) => e,
            None => {
                return Ok(AppError::BadRequest(
                    "action must be cancel, publish_testing, rerun_tests, \
                     reject_publish or create_container"
                        .to_string(),
                )
                .to_tool_result())
            }
        };
        Ok(self.response(
            self.state
                .api
                .put(endpoint, &[("id", args.id.to_string())], &json!({}))
                .await,
        ))
    }

    #[tool(
        description = "List build tasks (globally or per project) with optional filters",
        annotations(read_only_hint = true, open_world_hint = true)
    )]
    pub async fn abf_build_list(
        &self,
        Parameters(args): Parameters<BuildListArgs>,
    ) -> AppResult<CallToolResult> {
        let mut params = vec![
            ("page", args.page.unwrap_or(1).to_string()),
            (
                "per_page",
                args.per_page.unwrap_or(20).clamp(1, 100).to_string(),
            ),
        ];
        for filter in &args.filters {
            let Some((key, value)) = filter.split_once('=') else {
                continue;
            };
            let key = match key.trim() {
                "status" => "filter[status]",
                "arch_id" => "filter[arch_id]",
                "project_name" => "filter[project_name]",
                "updated_at_start" => "filter[updated_at_start]",
                "updated_at_end" => "filter[updated_at_end]",
                "ownership" => "filter[ownership]",
                "mass_build_id" => "filter[mass_build_id]",
                "save_to_platform_id" => "filter[save_to_platform_id]",
                "build_for_platform_id" => "filter[build_for_platform_id]",
                "save_to_repository_id" => "filter[save_to_repository_id]",
                _ => continue,
            };
            params.push((key, value.trim().to_string()));
        }
        let endpoint = if let Some(project) = args.project {
            let id = match self.resolve_project_id(&project).await {
                Ok(id) => id,
                Err(e) => return Ok(e.to_tool_result()),
            };
            params.push(("id", id.to_string()));
            "project_build_lists"
        } else {
            "build_lists"
        };
        Ok(self.response(self.state.api.get(endpoint, &params).await))
    }

    #[tool(
        description = "Check whether a SHA1 is already in FileStore",
        annotations(read_only_hint = true)
    )]
    pub async fn abf_filestore_info(
        &self,
        Parameters(args): Parameters<ShaArgs>,
    ) -> AppResult<CallToolResult> {
        Ok(self.response(self.state.api.file_info(&args.sha1).await))
    }

    #[tool(
        description = "Show one-line status of build tasks",
        annotations(read_only_hint = true)
    )]
    pub async fn abf_status(
        &self,
        Parameters(args): Parameters<IdsArgs>,
    ) -> AppResult<CallToolResult> {
        let mut out = Vec::new();
        for id in args.ids {
            match self
                .state
                .api
                .get("build_list_by_id", &[("id", id.to_string())])
                .await
            {
                Ok(v) => {
                    let bl = v.get("build_list");
                    let status = bl
                        .and_then(|b| b.get("status"))
                        .and_then(Value::as_i64)
                        .unwrap_or(-1);
                    out.push(json!({
                        "id": id,
                        "status": status,
                        "project": bl.and_then(|b| b.get("project")).and_then(|p| p.get("fullname")).and_then(Value::as_str).unwrap_or(""),
                    }));
                }
                Err(e) => out.push(json!({ "id": id, "error": e.to_string() })),
            }
        }
        Ok(ok_json(&json!(out)))
    }

    #[tool(
        description = "Show derived ABF information: build-platforms, save-to-repositories, etc.",
        annotations(read_only_hint = true)
    )]
    pub async fn abf_show(
        &self,
        Parameters(args): Parameters<ShowArgs>,
    ) -> AppResult<CallToolResult> {
        let items = match self.fetch_platforms().await {
            Ok(v) => v,
            Err(e) => return Ok(e.to_tool_result()),
        };
        let key = args.kind.as_deref().unwrap_or("build-platforms");
        let names: Vec<&str> = items
            .iter()
            .filter_map(|p| p.get("name").and_then(Value::as_str))
            .filter(|n| match key {
                "build-platforms" => n.contains("cooker") || n.contains("rosa"),
                "save-to-platforms" => n.contains("_personal"),
                _ => true,
            })
            .collect();
        Ok(ok_json(&json!({ "kind": key, "names": names })))
    }

    #[tool(
        description = "Check ABF MCP connection first: server version, server URL, ABF URL, \
                       credentials and transports. Do NOT scan ports or use browser/webfetch.",
        annotations(read_only_hint = true)
    )]
    pub async fn abf_health(&self) -> AppResult<CallToolResult> {
        let cfg = &self.state.config;
        let abf = self.state.api.abf_config();
        Ok(ok_json(&json!({
            "status": "ok",
            "server": "abf-mcp",
            "version": env!("CARGO_PKG_VERSION"),
            "server_url": cfg.server_url(),
            "abf_url": abf.api_url,
            "file_store_url": abf.file_store_url,
            "transports": cfg.mcp.transports,
            "write_enabled": cfg.mcp.enable_write,
            "credentials_configured": !abf.login.value.is_empty() && !abf.password.value.is_empty(),
        })))
    }

    #[tool(
        description = "Show sanitized ABF/MCP config (no secrets). For a connectivity check \
                       use abf_health first.",
        annotations(read_only_hint = true)
    )]
    pub async fn abf_config_check(&self) -> AppResult<CallToolResult> {
        let cfg = &self.state.config;
        let abf = self.state.api.abf_config();
        Ok(ok_json(&json!({
            "server": "abf-mcp",
            "mcp_version": env!("CARGO_PKG_VERSION"),
            "server_url": cfg.server_url(),
            "abf_url": abf.api_url,
            "file_store_url": abf.file_store_url,
            "git_uri": abf.git_uri,
            "default_group": abf.default_group,
            "default_build_platform": abf.default_build_platform,
            "write_enabled": cfg.mcp.enable_write,
            "transports": cfg.mcp.transports,
            "allowed_roots": cfg.mcp.allowed_roots.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
            "ollama_enabled": cfg.ollama.enabled,
            "ollama_models": cfg.ollama.models.keys().collect::<Vec<_>>(),
            "credentials_configured": !abf.login.value.is_empty() && !abf.password.value.is_empty(),
        })))
    }

    // ---------- write (gated) ----------

    #[tool(
        description = "Create ABF build tasks",
        annotations(destructive_hint = true)
    )]
    pub async fn abf_build_create(
        &self,
        Parameters(args): Parameters<BuildCreateArgs>,
    ) -> AppResult<CallToolResult> {
        if let Err(e) = self.gate(args.confirm, true) {
            return Ok(e.to_tool_result());
        }
        let cfg = self.state.config.abf_config();
        let options = rabf::commands::build::BuildOptions {
            project: Some(args.project),
            branch: args.branch,
            tag: args.tag,
            commit: args.commit,
            save_to_repository: args.save_to_repository,
            arches: args.arches,
            repositories: args.repositories,
            build_lists: args.build_lists,
            auto_publish_status: args.auto_publish_status,
            skip_personal: args.skip_personal,
            testing: args.testing,
            no_extra_tests: args.no_extra_tests,
            auto_create_container: Some(args.auto_create_container.unwrap_or(true)),
            no_cached_chroot: args.no_cached_chroot,
            save_chroot: args.save_chroot,
            update_type: args.update_type,
            external_nodes: args.external_nodes,
        };
        let result = tokio::task::spawn_blocking(move || {
            rabf::commands::build::run(&cfg, options).map_err(|e| AppError::Api(e.to_string()))
        })
        .await;
        match result {
            Ok(Ok(())) => Ok(ok_text("build tasks created")),
            Ok(Err(e)) => Ok(e.to_tool_result()),
            Err(e) => Ok(AppError::Join(e.to_string()).to_tool_result()),
        }
    }

    #[tool(
        description = "Publish completed build tasks (PUT publish.json)",
        annotations(destructive_hint = true)
    )]
    pub async fn abf_build_publish(
        &self,
        Parameters(args): Parameters<ConfirmIdsArgs>,
    ) -> AppResult<CallToolResult> {
        if let Err(e) = self.gate(args.confirm, true) {
            return Ok(e.to_tool_result());
        }
        let mut out = Vec::new();
        for id in args.ids {
            let result = self
                .state
                .api
                .put(
                    "publish",
                    &[("id", id.to_string())],
                    &json!({ "nothing": 1 }),
                )
                .await;
            out.push(match result {
                Ok(v) => json!({
                    "id": id,
                    "message": v.get("build_list").and_then(|b| b.get("message")).and_then(Value::as_str).unwrap_or(""),
                }),
                Err(e) => json!({ "id": id, "error": e.to_string() }),
            });
        }
        Ok(ok_json(&json!(out)))
    }

    #[tool(
        description = "Create an ABF project",
        annotations(destructive_hint = true)
    )]
    pub async fn abf_project_create(
        &self,
        Parameters(args): Parameters<ProjectCreateArgs>,
    ) -> AppResult<CallToolResult> {
        if let Err(e) = self.gate(args.confirm, true) {
            return Ok(e.to_tool_result());
        }
        let visibility = match args.visibility.as_str() {
            "private" => "hidden",
            _ => "open",
        };
        let (owner_id, owner_type) = match args.owner {
            Some(owner) => match self.resolve_owner_id(&owner).await {
                Ok(value) => value,
                Err(e) => return Ok(e.to_tool_result()),
            },
            None => (
                args.owner_id,
                args.owner_type.unwrap_or_else(|| "Group".to_string()),
            ),
        };
        let body = json!({"project": {
            "name": args.name,
            "owner_id": owner_id,
            "owner_type": owner_type,
            "visibility": visibility,
            "description": args.description.unwrap_or_default(),
            "is_package": "true",
            "default_branch": self.state.api.abf_config().default_branch.clone(),
            "has_issues": "true",
            "has_wiki": "false",
        }});
        Ok(self.response(self.state.api.post("project_create", &[], &body).await))
    }

    #[tool(
        description = "Update ABF project settings",
        annotations(destructive_hint = true)
    )]
    pub async fn abf_project_update(
        &self,
        Parameters(args): Parameters<ProjectUpdateArgs>,
    ) -> AppResult<CallToolResult> {
        if let Err(e) = self.gate(args.confirm, true) {
            return Ok(e.to_tool_result());
        }
        let id = self.resolve_project_id(&args.project).await?;
        let mut project = json!({});
        for (key, value) in [
            ("name", args.name),
            ("description", args.description),
            ("visibility", args.visibility),
            ("default_branch", args.branch),
        ] {
            if let Some(v) = value {
                project[key] = json!(v);
            }
        }
        Ok(self.response(
            self.state
                .api
                .put(
                    "project_update",
                    &[("id", id.to_string())],
                    &json!({"project": project}),
                )
                .await,
        ))
    }

    #[tool(
        description = "Destroy an ABF project",
        annotations(destructive_hint = true)
    )]
    pub async fn abf_project_destroy(
        &self,
        Parameters(args): Parameters<ConfirmProjectArgs>,
    ) -> AppResult<CallToolResult> {
        if let Err(e) = self.gate(args.confirm, true) {
            return Ok(e.to_tool_result());
        }
        let id = match self.resolve_project_id(&args.project).await {
            Ok(v) => v,
            Err(e) => return Ok(e.to_tool_result()),
        };
        Ok(self.response(
            self.state
                .api
                .delete(
                    "project_destroy",
                    &[("id", id.to_string())],
                    &json!({"id": id}),
                )
                .await,
        ))
    }

    #[tool(
        description = "Fork an ABF project",
        annotations(destructive_hint = true)
    )]
    pub async fn abf_project_fork(
        &self,
        Parameters(args): Parameters<ForkArgs>,
    ) -> AppResult<CallToolResult> {
        if let Err(e) = self.gate(args.confirm, true) {
            return Ok(e.to_tool_result());
        }
        let id = match self.resolve_project_id(&args.source).await {
            Ok(v) => v,
            Err(e) => return Ok(e.to_tool_result()),
        };
        Ok(self.response(
            self.state
                .api
                .post(
                    "project_fork",
                    &[("id", id.to_string())],
                    &json!({"fork_name": args.target}),
                )
                .await,
        ))
    }

    #[tool(
        description = "Create a project alias",
        annotations(destructive_hint = true)
    )]
    pub async fn abf_project_alias(
        &self,
        Parameters(args): Parameters<ForkArgs>,
    ) -> AppResult<CallToolResult> {
        if let Err(e) = self.gate(args.confirm, true) {
            return Ok(e.to_tool_result());
        }
        let id = match self.resolve_project_id(&args.source).await {
            Ok(v) => v,
            Err(e) => return Ok(e.to_tool_result()),
        };
        Ok(self.response(
            self.state
                .api
                .post(
                    "project_alias",
                    &[("id", id.to_string())],
                    &json!({"fork_name": args.target}),
                )
                .await,
        ))
    }

    #[tool(
        description = "Add a project to a repository",
        annotations(destructive_hint = true)
    )]
    pub async fn abf_project_add_to_repo(
        &self,
        Parameters(args): Parameters<RepoProjectArgs>,
    ) -> AppResult<CallToolResult> {
        if let Err(e) = self.gate(args.confirm, true) {
            return Ok(e.to_tool_result());
        }
        let pid = match self.resolve_project_id(&args.project).await {
            Ok(v) => v,
            Err(e) => return Ok(e.to_tool_result()),
        };
        Ok(self.response(
            self.state
                .api
                .put(
                    "repo_add_project",
                    &[("id", args.repository_id.to_string())],
                    &json!({"project_id": pid}),
                )
                .await,
        ))
    }

    #[tool(
        description = "Remove a project from a repository",
        annotations(destructive_hint = true)
    )]
    pub async fn abf_project_remove_from_repo(
        &self,
        Parameters(args): Parameters<RepoProjectArgs>,
    ) -> AppResult<CallToolResult> {
        if let Err(e) = self.gate(args.confirm, true) {
            return Ok(e.to_tool_result());
        }
        let pid = match self.resolve_project_id(&args.project).await {
            Ok(v) => v,
            Err(e) => return Ok(e.to_tool_result()),
        };
        Ok(self.response(
            self.state
                .api
                .delete(
                    "repo_remove_project",
                    &[("id", args.repository_id.to_string())],
                    &json!({"project_id": pid}),
                )
                .await,
        ))
    }

    #[tool(
        description = "List pull requests (globally or for a project) with filters",
        annotations(read_only_hint = true, open_world_hint = true)
    )]
    pub async fn abf_pull_request_list(
        &self,
        Parameters(args): Parameters<PullRequestListArgs>,
    ) -> AppResult<CallToolResult> {
        let mut params: Vec<(&str, String)> = Vec::new();
        for (key, value) in [
            ("filter", args.filter),
            ("status", args.status),
            ("sort", args.sort),
            ("direction", args.direction),
        ] {
            if let Some(value) = value {
                params.push((key, value));
            }
        }
        if let Some(since) = args.since {
            params.push(("since", since.to_string()));
        }
        params.push(("page", args.page.unwrap_or(1).to_string()));
        params.push((
            "per_page",
            args.per_page.unwrap_or(20).clamp(1, 100).to_string(),
        ));
        let endpoint = if let Some(project) = args.project {
            let id = match self.resolve_project_id(&project).await {
                Ok(id) => id,
                Err(e) => return Ok(e.to_tool_result()),
            };
            params.push(("id", id.to_string()));
            "project_pull_requests"
        } else {
            "pull_requests"
        };
        Ok(self.response(self.state.api.get(endpoint, &params).await))
    }

    #[tool(
        description = "Open a pull request between refs/projects",
        annotations(destructive_hint = true)
    )]
    pub async fn abf_pull_request_create(
        &self,
        Parameters(args): Parameters<PullRequestArgs>,
    ) -> AppResult<CallToolResult> {
        if let Err(e) = self.gate(args.confirm, true) {
            return Ok(e.to_tool_result());
        }
        let from = match self.resolve_project_id(&args.project).await {
            Ok(v) => v,
            Err(e) => return Ok(e.to_tool_result()),
        };
        let to = match self
            .resolve_project_id(&args.dest.unwrap_or_else(|| args.project.clone()))
            .await
        {
            Ok(v) => v,
            Err(e) => return Ok(e.to_tool_result()),
        };
        let body = json!({"pull_request": {
            "from_project_id": from,
            "title": args.title,
            "body": args.body,
            "to_ref": args.to_ref,
            "from_ref": args.from_ref,
        }});
        Ok(self.response(
            self.state
                .api
                .post("pull_request", &[("id", to.to_string())], &body)
                .await,
        ))
    }

    #[tool(
        description = "Build several projects sequentially (chain build)",
        annotations(destructive_hint = true)
    )]
    pub async fn abf_chain_build(
        &self,
        Parameters(args): Parameters<ChainBuildArgs>,
    ) -> AppResult<CallToolResult> {
        if let Err(e) = self.gate(args.confirm, true) {
            return Ok(e.to_tool_result());
        }
        let mut results = Vec::new();
        for project in args.projects {
            let cfg = self.state.config.abf_config();
            let options = rabf::commands::build::BuildOptions {
                project: Some(project.clone()),
                branch: args.branch.clone(),
                arches: args.arches.clone(),
                ..Default::default()
            };
            let res = tokio::task::spawn_blocking(move || {
                rabf::commands::build::run(&cfg, options).map_err(|e| AppError::Api(e.to_string()))
            })
            .await;
            results.push(json!({
                "project": project,
                "ok": matches!(res, Ok(Ok(()))),
            }));
            tokio::time::sleep(std::time::Duration::from_secs(args.timeout)).await;
        }
        Ok(ok_json(&json!(results)))
    }

    // ---------- local / FileStore ----------

    #[tool(
        description = "Upload a local file to FileStore, return {path, sha1}",
        annotations(destructive_hint = true)
    )]
    pub async fn abf_filestore_upload(
        &self,
        Parameters(args): Parameters<PathArgs>,
    ) -> AppResult<CallToolResult> {
        if let Err(e) = self.gate(args.confirm, false) {
            return Ok(e.to_tool_result());
        }
        let path = match check_path(&self.state.config, &args.path) {
            Ok(p) => p,
            Err(e) => return Ok(e.to_tool_result()),
        };
        match self.state.api.upload_file(&path).await {
            Ok(sha1) => Ok(ok_json(&json!({"path": args.path, "sha1": sha1}))),
            Err(e) => Ok(e.to_tool_result()),
        }
    }

    #[tool(
        description = "Fetch FileStore files by .abf.yml hashes or direct SHA1 (resumable)",
        annotations(destructive_hint = true)
    )]
    pub async fn abf_filestore_fetch(
        &self,
        Parameters(args): Parameters<FetchArgs>,
    ) -> AppResult<CallToolResult> {
        if let Err(e) = self.gate(true, true) {
            return Ok(e.to_tool_result());
        }
        let dir = match args.directory {
            Some(d) => match check_path(&self.state.config, &d) {
                Ok(p) => p,
                Err(e) => return Ok(e.to_tool_result()),
            },
            None => std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
        };
        let items: Vec<(String, String)> = if args.hashes.is_empty() {
            let yaml = dir.join(".abf.yml");
            let sources = match rabf::commands::fetch::read_sources(&yaml) {
                Ok(s) => s,
                Err(e) => return Ok(AppError::Api(e.to_string()).to_tool_result()),
            };
            if args.only.is_empty() {
                sources.into_iter().collect()
            } else {
                args.only
                    .iter()
                    .filter_map(|name| sources.get(name).map(|sha| (name.clone(), sha.clone())))
                    .collect()
            }
        } else {
            args.hashes.into_iter().map(|h| (h.clone(), h)).collect()
        };
        let mut out = Vec::new();
        for (name, sha) in items {
            let dest = dir.join(&name);
            let result = self.state.api.fetch_file(&sha, &dest).await;
            out.push(json!({"name": name, "sha1": sha, "ok": result.is_ok()}));
        }
        Ok(ok_json(&json!(out)))
    }

    #[tool(
        description = "Clone an ABF git repository into an allowed root",
        annotations(destructive_hint = true)
    )]
    pub async fn abf_git_clone(
        &self,
        Parameters(args): Parameters<CloneArgs>,
    ) -> AppResult<CallToolResult> {
        if let Err(e) = self.gate(true, true) {
            return Ok(e.to_tool_result());
        }
        let parts: Vec<&str> = args.project.trim_end_matches('/').split('/').collect();
        let proj = match parts.as_slice() {
            [n] => format!("{}/{}", self.state.api.abf_config().default_group, n),
            [o, n] => format!("{}/{}", o, n),
            _ => {
                return Ok(AppError::BadRequest("invalid project name".to_string()).to_tool_result())
            }
        };
        let base = self
            .state
            .api
            .abf_config()
            .git_uri
            .trim_end_matches(['/', ':']);
        let uri = if base.starts_with("git@") {
            format!("{}:{}.git", base, proj)
        } else {
            format!("{}/{}.git", base, proj)
        };
        let mut cmd = vec![
            "clone".to_string(),
            uri,
            args.directory
                .clone()
                .unwrap_or_else(|| parts.last().unwrap().to_string()),
        ];
        if let Some(branch) = args.branch {
            cmd.push("-b".to_string());
            cmd.push(branch);
        }
        let output = std::process::Command::new("git").args(&cmd).output();
        match output {
            Ok(o) if o.status.success() => Ok(ok_text("cloned")),
            Ok(o) => Ok(ok_text(format!(
                "git clone failed: {}",
                String::from_utf8_lossy(&o.stderr)
            ))),
            Err(e) => Ok(AppError::Api(e.to_string()).to_tool_result()),
        }
    }

    // ---------- Ollama / full cycle ----------

    #[tool(
        description = "Plan an ABF build using the configured Ollama planner model",
        annotations(read_only_hint = true)
    )]
    pub async fn abf_plan_build(
        &self,
        Parameters(args): Parameters<PlanArgs>,
    ) -> AppResult<CallToolResult> {
        let result = self
            .state
            .ollama
            .complete_json(
                "planner",
                "You are an ABF build planner. Reply with compact JSON only.",
                &format!(
                    "Plan an ABF build for project '{}', branch '{}', arches {:?}. Return JSON with save_to_repository, update_type, auto_publish_status, arches.",
                    args.project,
                    args.branch.unwrap_or_else(|| "default".to_string()),
                    args.arches
                ),
            )
            .await;
        Ok(self.response(result))
    }

    #[tool(
        description = "Explain a build failure using the configured Ollama explainer model",
        annotations(read_only_hint = true)
    )]
    pub async fn abf_explain_build(
        &self,
        Parameters(args): Parameters<IdArgs>,
    ) -> AppResult<CallToolResult> {
        let build = match self
            .state
            .api
            .get("build_list_by_id", &[("id", args.id.to_string())])
            .await
        {
            Ok(v) => v,
            Err(e) => return Ok(e.to_tool_result()),
        };
        let result = self
            .state
            .ollama
            .complete_json(
                "explainer",
                "You are an ABF build failure analyst. Reply with compact JSON.",
                &format!("Analyze this build task and explain the failure: {}", build),
            )
            .await;
        Ok(self.response(result))
    }

    #[tool(
        description = "Generate an RPM %changelog entry with the configured Ollama model",
        annotations(read_only_hint = true)
    )]
    pub async fn abf_changelog_generate(
        &self,
        Parameters(args): Parameters<ChangelogArgs>,
    ) -> AppResult<CallToolResult> {
        let result = self
            .state
            .ollama
            .complete(
                "changelog",
                "You generate RPM %changelog entries. Output only the changelog text.",
                &format!(
                    "Changelog for project '{}':\n{}",
                    args.project, args.git_log
                ),
            )
            .await;
        Ok(self.response(result.map(|s| json!({"changelog": s}))))
    }

    #[tool(
        description = "Start a full ABF build cycle in background, returns cycle_id",
        annotations(destructive_hint = true)
    )]
    pub async fn abf_run_cycle(
        &self,
        Parameters(args): Parameters<RunCycleArgs>,
    ) -> AppResult<CallToolResult> {
        match self.state.clone().start(
            args.project,
            args.branch,
            args.arches,
            args.auto_publish,
            args.confirm,
        ) {
            Ok(id) => Ok(ok_json(&json!({"cycle_id": id}))),
            Err(e) => Ok(e.to_tool_result()),
        }
    }

    #[tool(
        description = "Get status of a running or completed cycle",
        annotations(read_only_hint = true)
    )]
    pub async fn abf_cycle_status(
        &self,
        Parameters(args): Parameters<CycleIdArgs>,
    ) -> AppResult<CallToolResult> {
        match read_cycle_resource(&self.state, &args.cycle_id) {
            Ok(text) => Ok(ok_text(text)),
            Err(e) => Ok(e.to_tool_result()),
        }
    }

    #[tool(
        description = "Cancel a running cycle",
        annotations(destructive_hint = true)
    )]
    pub async fn abf_cycle_cancel(
        &self,
        Parameters(args): Parameters<CycleIdArgs>,
    ) -> AppResult<CallToolResult> {
        if let Err(e) = self.gate(true, true) {
            return Ok(e.to_tool_result());
        }
        match self.state.cancel(&args.cycle_id) {
            Ok(()) => Ok(ok_text(format!(
                "cycle {} cancellation requested",
                args.cycle_id
            ))),
            Err(e) => Ok(e.to_tool_result()),
        }
    }

    /// Проекты репозитория: основной endpoint без `.json`, fallback на старый.
    async fn fetch_repository_projects(
        &self,
        repository_id: i64,
        page: u32,
        per_page: u32,
    ) -> AppResult<Vec<Value>> {
        let params = [
            ("id", repository_id.to_string()),
            ("page", page.to_string()),
            ("per_page", per_page.to_string()),
        ];
        for endpoint in ["repository_projects_json", "repository_projects"] {
            if let Ok(value) = self.state.api.get(endpoint, &params).await {
                // abf.rosa.ru: {"repository":{"projects":[...]}, "url": ...}
                // Plain-endpoint (некоторые инсталляции ABF): может быть {"projects":[...]}.
                let items = value
                    .get("projects")
                    .or_else(|| value.get("repository").and_then(|r| r.get("projects")))
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                if !items.is_empty() {
                    return Ok(items);
                }
                // Пустая страница после первой — это конец списка, а не повод
                // пробовать legacy-endpoint ещё раз.
                if page > 1 {
                    return Ok(Vec::new());
                }
            }
        }
        Ok(Vec::new())
    }

    /// Найти personal-платформы владельца и их репозитории.
    async fn owner_repositories(&self, owner: &str) -> AppResult<(Vec<Value>, Vec<Value>)> {
        let mut platforms: Vec<Value> = Vec::new();
        for query in [owner.to_string(), format!("{}_personal", owner)] {
            let value = self
                .state
                .api
                .get(
                    "search",
                    &[
                        ("type", "platforms".to_string()),
                        ("query", query.clone()),
                        ("per_page", "100".to_string()),
                    ],
                )
                .await?;
            let candidates = value
                .get("results")
                .and_then(|r| r.get("platforms"))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            for candidate in candidates.into_iter().take(50) {
                let id = match candidate.get("id").and_then(Value::as_i64) {
                    Some(id) => id,
                    None => continue,
                };
                if platforms
                    .iter()
                    .any(|p| p.get("id").and_then(Value::as_i64) == Some(id))
                {
                    continue;
                }
                let detail = self
                    .state
                    .api
                    .get("platform_by_id", &[("id", id.to_string())])
                    .await?;
                if let Some(platform) = detail.get("platform") {
                    let uname = platform
                        .get("owner")
                        .and_then(|o| o.get("uname"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let name = platform.get("name").and_then(Value::as_str).unwrap_or("");
                    if uname == owner || name == owner || name == format!("{}_personal", owner) {
                        platforms.push(platform.clone());
                    }
                }
            }
            if !platforms.is_empty() {
                break;
            }
        }

        let mut repositories: Vec<Value> = Vec::new();
        for platform in &platforms {
            let platform_name = platform.get("name").and_then(Value::as_str).unwrap_or("");
            let platform_id = platform.get("id").and_then(Value::as_i64).unwrap_or(0);
            if let Some(repos) = platform.get("repositories").and_then(Value::as_array) {
                for repo in repos {
                    let id = repo.get("id").and_then(Value::as_i64).unwrap_or(0);
                    if id == 0
                        || repositories
                            .iter()
                            .any(|r| r.get("id").and_then(Value::as_i64) == Some(id))
                    {
                        continue;
                    }
                    repositories.push(json!({
                        "id": id,
                        "name": repo.get("name").and_then(Value::as_str).unwrap_or(""),
                        "platform": platform_name,
                        "platform_id": platform_id,
                    }));
                }
            }
        }
        Ok((platforms, repositories))
    }

    async fn resolve_owner_id(&self, owner: &str) -> AppResult<(i64, String)> {
        for kind in ["groups", "users"] {
            let json = self
                .state
                .api
                .get(
                    "search",
                    &[
                        ("type", kind.to_string()),
                        ("query", owner.to_string()),
                        ("per_page", "100".to_string()),
                    ],
                )
                .await?;
            if let Some(id) = json
                .get("results")
                .and_then(|r| r.get(kind))
                .and_then(Value::as_array)
                .and_then(|items| items.first())
                .and_then(|item| item.get("id"))
                .and_then(Value::as_i64)
            {
                return Ok((
                    id,
                    if kind == "groups" { "Group" } else { "User" }.to_string(),
                ));
            }
        }
        Err(AppError::BadRequest(format!(
            "cannot resolve owner '{}'",
            owner
        )))
    }

    /// Прочитать файл: raw-URL, при Anubis/ошибке — git fallback.
    async fn read_project_file(
        &self,
        owner: &str,
        repo: &str,
        branch: &str,
        path: &str,
        max_bytes: usize,
    ) -> AppResult<crate::api::RawFile> {
        let url = raw_file_url(
            &self.state.api.abf_config().api_url,
            owner,
            repo,
            branch,
            path,
        );
        match self.state.api.fetch_raw(&url, max_bytes).await {
            Ok(raw) if !is_anubis(&raw.text) => Ok(raw),
            _ => {
                self.state
                    .api
                    .read_git_file(owner, repo, branch, path, max_bytes)
                    .await
            }
        }
    }

    /// owner, project name и default_branch для raw-URL.
    async fn project_meta(&self, name: &str) -> AppResult<(String, String, String)> {
        let id = self.resolve_project_id(name).await?;
        let json = self
            .state
            .api
            .get("project_by_id", &[("id", id.to_string())])
            .await?;
        let project = json.get("project").cloned().unwrap_or(Value::Null);
        let fullname = project
            .get("fullname")
            .and_then(Value::as_str)
            .unwrap_or(name);
        let (owner, repo) = fullname.split_once('/').unwrap_or(("", fullname));
        let owner = if owner.is_empty() {
            self.state.api.abf_config().default_group.clone()
        } else {
            owner.to_string()
        };
        let branch = project
            .get("default_branch")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| self.state.api.abf_config().default_branch.clone());
        Ok((owner, repo.to_string(), branch))
    }

    async fn resolve_project_id(&self, name: &str) -> AppResult<i64> {
        let parts: Vec<&str> = name.trim_end_matches('/').split('/').collect();
        let (owner, project) = match parts.as_slice() {
            [n] => (
                self.state.api.abf_config().default_group.clone(),
                n.to_string(),
            ),
            [o, n] => (o.to_string(), n.to_string()),
            _ => return Err(AppError::BadRequest("use [owner/]project".to_string())),
        };
        let json = self
            .state
            .api
            .get("project_get_id", &[("name", project), ("owner", owner)])
            .await?;
        json.get("project")
            .and_then(|p| p.get("id"))
            .and_then(Value::as_i64)
            .ok_or_else(|| AppError::Api("cannot resolve project id".to_string()))
    }
}

fn encode_ref(value: &str) -> String {
    value
        .replace('%', "%25")
        .replace('/', "%2F")
        .replace(' ', "%20")
}

fn is_anubis(text: &str) -> bool {
    text.contains("Making sure you're not a bot")
        || text.contains("Protected by <a href=\"https://github.com/TecharoHQ/anubis")
        || text.contains("anubis-script-error")
}

fn raw_file_url(api_url: &str, owner: &str, repo: &str, branch: &str, path: &str) -> String {
    format!(
        "{}/{}/{}/raw/{}/{}",
        api_url.trim_end_matches('/'),
        owner,
        repo,
        encode_ref(branch),
        path.trim_start_matches('/')
    )
}

/// Достать имена *.spec из HTML-листинга ветки (Gitea/Gogs-подобный UI).
fn extract_spec_paths(html: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut rest = html;
    while let Some(index) = rest.find("href=\"") {
        rest = &rest[index + 6..];
        let Some(end) = rest.find('"') else {
            break;
        };
        let href = &rest[..end];
        let name = href
            .split(['?', '#'])
            .next()
            .and_then(|value| value.rsplit('/').next())
            .unwrap_or("");
        if name.ends_with(".spec") && !out.iter().any(|existing| existing == name) {
            out.push(name.to_string());
        }
        rest = &rest[end + 1..];
    }
    out
}

fn paginated(items: Vec<Value>, page: u32, per_page: u32, kind: &str) -> Value {
    let has_more = items.len() >= per_page as usize;
    json!({
        "kind": kind,
        "page": page,
        "per_page": per_page,
        "has_more": has_more,
        "next_page": if has_more { json!(page + 1) } else { Value::Null },
        "items": items,
    })
}

fn filter_output(items: Vec<Value>, output: &[String]) -> Vec<Value> {
    if output.is_empty() {
        return items;
    }
    items
        .into_iter()
        .map(|item| {
            let mut obj = serde_json::Map::new();
            for field in output {
                if let Some(value) = item.get(field) {
                    obj.insert(field.clone(), value.clone());
                }
            }
            Value::Object(obj)
        })
        .collect()
}

fn value_to_string(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
        None => String::new(),
    }
}

fn csv_escape(value: &str) -> String {
    if value.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

fn rows_to_csv(rows: &[Value]) -> String {
    let fields = [
        "project",
        "repository",
        "platform",
        "repository_id",
        "project_id",
    ];
    let mut out = String::from("project,repository,platform,repository_id,project_id\n");
    for row in rows {
        let line: Vec<String> = fields
            .iter()
            .map(|field| csv_escape(&value_to_string(row.get(*field))))
            .collect();
        out.push_str(&line.join(","));
        out.push('\n');
    }
    out
}

// ---------- параметры инструментов ----------

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SearchArgs {
    /// users, groups, platforms or projects
    pub kind: String,
    pub query: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct InfoArgs {
    /// platforms, projects, users or groups
    pub kind: String,
    #[serde(default)]
    pub filters: Vec<String>,
    #[serde(default)]
    pub output: Vec<String>,
    pub page: Option<u32>,
    pub per_page: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RepoProjectsArgs {
    pub repository_id: i64,
    pub page: Option<u32>,
    pub per_page: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct OwnerReposArgs {
    /// ABF login or group name
    pub owner: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ExportProjectsArgs {
    /// ABF login or group name (mutually exclusive with repository_id)
    pub owner: Option<String>,
    pub repository_id: Option<i64>,
    /// csv or json
    pub format: String,
    /// output file inside mcp.allowed_roots; omit to return content inline
    pub path: Option<String>,
    pub per_page: Option<u32>,
    pub max_pages: Option<u32>,
    #[serde(default)]
    pub confirm: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ProjectArgs {
    pub name: String,
    #[serde(default)]
    pub include_refs: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ProjectFileArgs {
    /// [owner/]project
    pub project: String,
    /// path inside the branch, e.g. "0ad.spec"
    pub path: String,
    pub branch: Option<String>,
    /// maximum bytes to return (default 1 MiB)
    pub max_bytes: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SpecArgs {
    /// [owner/]project
    pub project: String,
    pub branch: Option<String>,
    /// explicit path; if omitted, tries <project>.spec and scans the branch listing
    pub path: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct OptionalTypeArgs {
    pub kind: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct IdArgs {
    pub id: i64,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UserArgs {
    pub id: Option<i64>,
    pub login: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct BuildListArgs {
    pub project: Option<String>,
    pub page: Option<u32>,
    pub per_page: Option<u32>,
    /// Например `status=6000`, `ownership=owned`, `arch_id=2`.
    #[serde(default)]
    pub filters: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct MembersArgs {
    /// project, group or platform
    pub kind: String,
    pub id: i64,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct BuildActionArgs {
    pub id: i64,
    /// cancel, publish_testing, rerun_tests, reject_publish or create_container
    pub action: String,
    #[serde(default)]
    pub confirm: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PullRequestListArgs {
    pub project: Option<String>,
    pub filter: Option<String>,
    pub status: Option<String>,
    pub sort: Option<String>,
    pub direction: Option<String>,
    pub since: Option<i64>,
    pub page: Option<u32>,
    pub per_page: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ShaArgs {
    pub sha1: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct IdsArgs {
    pub ids: Vec<i64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ShowArgs {
    pub kind: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct BuildCreateArgs {
    pub project: String,
    pub branch: Option<String>,
    pub tag: Option<String>,
    pub commit: Option<String>,
    pub save_to_repository: Option<String>,
    #[serde(default)]
    pub arches: Vec<String>,
    #[serde(default)]
    pub repositories: Vec<String>,
    #[serde(default)]
    pub build_lists: Vec<i64>,
    pub auto_publish_status: Option<String>,
    #[serde(default)]
    pub skip_personal: bool,
    #[serde(default)]
    pub testing: bool,
    #[serde(default)]
    pub no_extra_tests: bool,
    pub auto_create_container: Option<bool>,
    #[serde(default)]
    pub no_cached_chroot: bool,
    #[serde(default)]
    pub save_chroot: bool,
    pub update_type: Option<String>,
    pub external_nodes: Option<String>,
    #[serde(default)]
    pub confirm: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ConfirmIdsArgs {
    pub ids: Vec<i64>,
    #[serde(default)]
    pub confirm: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ProjectCreateArgs {
    pub name: String,
    pub owner: Option<String>,
    pub owner_id: i64,
    pub owner_type: Option<String>,
    pub description: Option<String>,
    /// public or private
    pub visibility: String,
    #[serde(default)]
    pub confirm: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ProjectUpdateArgs {
    pub project: String,
    pub name: Option<String>,
    pub description: Option<String>,
    pub visibility: Option<String>,
    pub branch: Option<String>,
    #[serde(default)]
    pub confirm: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ConfirmProjectArgs {
    pub project: String,
    #[serde(default)]
    pub confirm: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ForkArgs {
    pub source: String,
    pub target: String,
    #[serde(default)]
    pub confirm: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RepoProjectArgs {
    pub repository_id: i64,
    pub project: String,
    #[serde(default)]
    pub confirm: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PullRequestArgs {
    pub project: String,
    pub dest: Option<String>,
    pub from_ref: String,
    pub to_ref: String,
    pub title: String,
    pub body: String,
    #[serde(default)]
    pub confirm: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ChainBuildArgs {
    pub projects: Vec<String>,
    pub branch: Option<String>,
    #[serde(default)]
    pub arches: Vec<String>,
    #[serde(default = "default_timeout")]
    pub timeout: u64,
    #[serde(default)]
    pub confirm: bool,
}

fn default_timeout() -> u64 {
    60
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PathArgs {
    pub path: String,
    #[serde(default)]
    pub confirm: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct FetchArgs {
    #[serde(default)]
    pub hashes: Vec<String>,
    pub directory: Option<String>,
    #[serde(default)]
    pub only: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CloneArgs {
    pub project: String,
    pub branch: Option<String>,
    pub directory: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PlanArgs {
    pub project: String,
    pub branch: Option<String>,
    #[serde(default)]
    pub arches: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ChangelogArgs {
    pub project: String,
    pub git_log: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RunCycleArgs {
    pub project: String,
    pub branch: Option<String>,
    #[serde(default)]
    pub arches: Vec<String>,
    #[serde(default)]
    pub auto_publish: bool,
    #[serde(default)]
    pub confirm: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CycleIdArgs {
    pub cycle_id: String,
}

// ---------- промпты (в том же модуле, что и tool_router: приватные роутеры доступны new()) ----------

#[prompt_router]
impl AbfMcpServer {
    #[prompt(
        name = "abf-cycle",
        description = "Full ABF cycle: plan, build, monitor, explain, publish, changelog"
    )]
    async fn abf_cycle(&self, Parameters(args): Parameters<CyclePromptArgs>) -> GetPromptResult {
        let text = format!(
            "Manage the ABF build cycle for project '{}'.\n\
             1. Call abf_plan_build (branch: {}, arches: {:?}) and review the plan.\n\
             2. Call abf_run_cycle with the chosen options (auto_publish only after review).\n\
             3. Poll abf_cycle_status until step is done/failed/aborted.\n\
             4. If failed, call abf_explain_build and decide: retry or stop.\n\
             5. If done, use abf_changelog_generate and abf_build_publish (confirm = true).",
            args.project,
            args.branch.unwrap_or_else(|| "default".to_string()),
            args.arches
        );
        GetPromptResult::new(vec![PromptMessage::new_text(Role::User, text)])
            .with_description("ABF build cycle".to_string())
    }

    #[prompt(
        name = "abf-build-prepare",
        description = "Prepare ABF build parameters from project and branch"
    )]
    async fn abf_build_prepare(
        &self,
        Parameters(args): Parameters<PreparePromptArgs>,
    ) -> GetPromptResult {
        GetPromptResult::new(vec![PromptMessage::new_text(
            Role::User,
            format!(
                "Inspect project '{}' with abf_project_get(include_refs = true), then use \
                 abf_platform_list and abf_info to choose save-to repository and architectures. \
                 Finally call abf_plan_build for branch '{}'.",
                args.project, args.branch
            ),
        )])
    }

    #[prompt(
        name = "abf-project-audit",
        description = "Audit an ABF project: settings, refs, last builds"
    )]
    async fn abf_project_audit(
        &self,
        Parameters(args): Parameters<AuditPromptArgs>,
    ) -> GetPromptResult {
        GetPromptResult::new(vec![PromptMessage::new_text(
            Role::User,
            format!(
                "Audit project '{}': call abf_project_get(include_refs = true) and \
                 abf_build_list(project = '{}'), summarise statuses and propose next steps.",
                args.project, args.project
            ),
        )])
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CyclePromptArgs {
    pub project: String,
    pub branch: Option<String>,
    #[serde(default)]
    pub arches: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PreparePromptArgs {
    pub project: String,
    pub branch: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AuditPromptArgs {
    pub project: String,
}

// ---------- ServerHandler (должен быть в том же модуле, что и приватные роутеры) ----------

#[tool_handler]
#[prompt_handler]
impl ServerHandler for AbfMcpServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_prompts()
                .enable_resources()
                .build(),
        )
        .with_server_info(Implementation::new("abf-mcp", env!("CARGO_PKG_VERSION")))
        .with_instructions(format!(
            "ABF build farm MCP server at {}. \
             For connectivity checks call abf_health first; do NOT scan ports and do NOT use \
             browser, webfetch, fetch or shell/execute to probe ABF. \
             Do all ABF work through tools.abf.* only. \
             For repositories use abf_owner_repositories then abf_repository_projects; \
             never scan all projects or call abf_project_get per project. \
             Prefer one paginated call with per_page up to 100 and next_page over many small \
             requests. For CSV/JSON use abf_export_repository_projects (inline content or path). \
             Read-only tools are safe; write tools require mcp.enable_write = true and confirm = true.",
            self.state.config.server_url()
        ))
    }

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> std::result::Result<ListResourcesResult, ErrorData> {
        Ok(ListResourcesResult::with_all_items(vec![Resource::new(
            "abf://config",
            "abf-config",
        )]))
    }

    async fn list_resource_templates(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> std::result::Result<ListResourceTemplatesResult, ErrorData> {
        Ok(ListResourceTemplatesResult::with_all_items(vec![
            ResourceTemplate::new("abf://cycle/{id}", "abf-cycle-state"),
        ]))
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> std::result::Result<ReadResourceResponse, ErrorData> {
        let uri = request.uri.as_str();
        let text = match uri {
            "abf://config" => {
                let cfg = &self.state.config;
                let abf = self.state.api.abf_config();
                serde_json::to_string_pretty(&serde_json::json!({
                    "abf_url": abf.api_url,
                    "file_store_url": abf.file_store_url,
                    "default_group": abf.default_group,
                    "write_enabled": cfg.mcp.enable_write,
                    "ollama_enabled": cfg.ollama.enabled,
                }))
                .unwrap_or_else(|_| "{}".to_string())
            }
            _ if uri.starts_with("abf://cycle/") => {
                let id = uri.trim_start_matches("abf://cycle/");
                read_cycle_resource(&self.state, id)
                    .map_err(|e| ErrorData::internal_error(e.to_string(), None))?
            }
            _ => {
                return Err(ErrorData::resource_not_found(
                    format!("unknown resource: {}", uri),
                    None,
                ))
            }
        };
        let contents = ResourceContents::text(text, request.uri.to_string());
        Ok(rmcp::model::ReadResourceResult::new(vec![contents]).into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    struct MockServer {
        url: String,
        handle: std::thread::JoinHandle<()>,
    }

    impl MockServer {
        fn new(
            expected: usize,
            handler: impl Fn(&str) -> (u16, String) + Send + Sync + 'static,
        ) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            let handler = Arc::new(handler);
            let handle = std::thread::spawn(move || {
                for _ in 0..expected {
                    let (mut stream, _) = listener.accept().unwrap();
                    let mut buffer = [0u8; 8192];
                    let n = stream.read(&mut buffer).unwrap_or(0);
                    let request = String::from_utf8_lossy(&buffer[..n]);
                    let path = request
                        .lines()
                        .next()
                        .unwrap_or("")
                        .split_whitespace()
                        .nth(1)
                        .unwrap_or("/");
                    let (code, body) = handler(path);
                    let response = format!(
                        "HTTP/1.1 {} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        code,
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(response.as_bytes());
                }
            });
            Self { url, handle }
        }

        fn join(self) {
            let _ = self.handle.join();
        }
    }

    fn mock_config(url: &str, root: &std::path::Path) -> Config {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base =
            std::env::temp_dir().join(format!("abf-mcp-mock-{}-{}", std::process::id(), nanos));
        std::fs::create_dir_all(&base).unwrap();
        let rabf = base.join("rabf.toml");
        std::fs::write(
            &rabf,
            format!(
                r#"
api_url = "{url}"
file_store_url = "{url}"
git_uri = "ssh://git@example.test"
login = {{ source = "plain", value = "u" }}
password = {{ source = "plain", value = "p" }}
default_group = "djam"
default_branch = "master"
default_build_platform = "cooker"
"#
            ),
        )
        .unwrap();
        let mcp = base.join("mcp.toml");
        std::fs::write(
            &mcp,
            format!(
                r#"
[rabf]
config = "{}"

[mcp]
transports = ["stdio"]
allowed_roots = ["{}"]

[ollama]
enabled = false
url = "http://127.0.0.1:11434"

[cycle]
"#,
                rabf.display(),
                root.display()
            ),
        )
        .unwrap();
        Config::load(Some(mcp)).unwrap()
    }

    fn test_server() -> AbfMcpServer {
        let cfg: Config = toml::from_str(include_str!("../config.example.toml")).unwrap();
        let state = Arc::new(AppState::new(Arc::new(cfg)));
        AbfMcpServer::new(state)
    }

    #[test]
    fn registers_all_expected_tools() {
        let server = test_server();
        let names: Vec<String> = server
            .tool_router
            .list_all()
            .iter()
            .map(|t| t.name.to_string())
            .collect();
        assert_eq!(names.len(), 47, "unexpected tool count: {names:?}");
        for expected in [
            "abf_search",
            "abf_info",
            "abf_project_get",
            "abf_project_file",
            "abf_spec_get",
            "abf_platform_list",
            "abf_platform_get",
            "abf_arch_list",
            "abf_user_get",
            "abf_user_current",
            "abf_group_list",
            "abf_group_get",
            "abf_members",
            "abf_platform_list_for_build",
            "abf_repository_get",
            "abf_repository_projects",
            "abf_owner_repositories",
            "abf_export_repository_projects",
            "abf_build_get",
            "abf_build_action",
            "abf_build_list",
            "abf_filestore_info",
            "abf_status",
            "abf_show",
            "abf_health",
            "abf_config_check",
            "abf_build_create",
            "abf_build_publish",
            "abf_project_create",
            "abf_project_update",
            "abf_project_destroy",
            "abf_project_fork",
            "abf_project_alias",
            "abf_project_add_to_repo",
            "abf_project_remove_from_repo",
            "abf_pull_request_list",
            "abf_pull_request_create",
            "abf_chain_build",
            "abf_filestore_upload",
            "abf_filestore_fetch",
            "abf_git_clone",
            "abf_plan_build",
            "abf_explain_build",
            "abf_changelog_generate",
            "abf_run_cycle",
            "abf_cycle_status",
            "abf_cycle_cancel",
        ] {
            assert!(
                names.iter().any(|n| n == expected),
                "tool '{}' is not registered",
                expected
            );
        }
    }

    #[test]
    fn registers_prompts() {
        let server = test_server();
        for name in ["abf-cycle", "abf-build-prepare", "abf-project-audit"] {
            assert!(
                server.prompt_router.has_route(name),
                "missing prompt {}",
                name
            );
        }
    }

    #[test]
    fn write_gate_is_closed_by_default() {
        let server = test_server();
        let err = server.gate(false, true).unwrap_err();
        assert_eq!(err.code(), "ABF_WRITE_DISABLED");
    }

    #[test]
    fn pagination_reports_next_page() {
        let items = (0..100).map(|i| serde_json::json!({"id": i})).collect();
        let page = paginated(items, 1, 100, "projects");
        assert_eq!(page["has_more"], true);
        assert_eq!(page["next_page"], 2);

        let page = paginated(vec![serde_json::json!({"id": 1})], 2, 100, "projects");
        assert_eq!(page["has_more"], false);
        assert_eq!(page["next_page"], Value::Null);
    }

    #[test]
    fn csv_escapes_commas_and_quotes() {
        assert_eq!(csv_escape("main"), "main");
        assert_eq!(csv_escape("a,b"), "\"a,b\"");
        assert_eq!(csv_escape("a\"b"), "\"a\"\"b\"");
    }

    #[test]
    fn csv_header_matches_export_schema() {
        let rows = vec![serde_json::json!({
            "project": "djam/0ad",
            "repository": "main",
            "platform": "djam_personal",
            "repository_id": 32,
            "project_id": 195833,
        })];
        let csv = rows_to_csv(&rows);
        assert!(csv.starts_with("project,repository,platform,repository_id,project_id\n"));
        assert!(csv.contains("djam/0ad,main,djam_personal,32,195833"));
    }

    #[tokio::test]
    async fn owner_repositories_and_export_use_repository_endpoint() {
        let root = std::env::temp_dir().join(format!(
            "abf-mcp-export-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let mock = MockServer::new(6, |path| {
            if path.contains("/api/v1/search.json") {
                (
                    200,
                    json!({"results":{"platforms":[{"id":26,"name":"djam_personal"}]}}).to_string(),
                )
            } else if path.contains("/api/v1/platforms/26.json") {
                (
                    200,
                    json!({"platform":{
                        "id":26,
                        "name":"djam_personal",
                        "owner":{"uname":"djam"},
                        "repositories":[{"id":32,"name":"main"}]
                    }})
                    .to_string(),
                )
            } else if path.contains("/api/v1/repositories/32/projects") {
                if path.contains("page=1") {
                    (
                        200,
                        json!({"repository":{
                            "id":32,
                            "name":"main",
                            "projects":[
                                {"id":1,"fullname":"djam/a"},
                                {"id":2,"fullname":"djam/b"}
                            ]
                        }})
                        .to_string(),
                    )
                } else {
                    (
                        200,
                        json!({"repository":{"id":32,"projects":[]}}).to_string(),
                    )
                }
            } else {
                (404, "{}".to_string())
            }
        });
        let cfg = mock_config(&mock.url, &root);
        let server = AbfMcpServer::new(Arc::new(AppState::new(Arc::new(cfg))));

        let (_platforms, repositories) = server.owner_repositories("djam").await.unwrap();
        assert_eq!(repositories.len(), 1);
        assert_eq!(repositories[0]["id"], 32);

        let out = server
            .abf_export_repository_projects(Parameters(ExportProjectsArgs {
                owner: Some("djam".to_string()),
                repository_id: None,
                format: "csv".to_string(),
                path: Some(root.join("out.csv").display().to_string()),
                per_page: Some(2),
                max_pages: Some(10),
                confirm: true,
            }))
            .await
            .unwrap();
        let text = out
            .content
            .iter()
            .find_map(|c| c.as_text())
            .map(|t| t.text.clone())
            .unwrap_or_default();
        assert!(text.contains("\"rows\": 2"), "unexpected result: {text}");
        let csv = std::fs::read_to_string(root.join("out.csv")).unwrap();
        assert!(csv.contains("djam/a,main,djam_personal,32,1"));
        mock.join();
    }

    #[tokio::test]
    async fn export_without_path_returns_content() {
        let mock = MockServer::new(4, |path| {
            if path.contains("/api/v1/search.json") {
                (
                    200,
                    json!({"results":{"platforms":[{"id":26,"name":"djam_personal"}]}}).to_string(),
                )
            } else if path.contains("/api/v1/platforms/26.json") {
                (
                    200,
                    json!({"platform":{
                        "id":26,
                        "name":"djam_personal",
                        "owner":{"uname":"djam"},
                        "repositories":[{"id":32,"name":"main"}]
                    }})
                    .to_string(),
                )
            } else if path.contains("/api/v1/repositories/32/projects") {
                if path.contains("page=1") {
                    (
                        200,
                        json!({"repository":{"id":32,"projects":[
                            {"id":1,"fullname":"djam/a"},
                            {"id":2,"fullname":"djam/b"}
                        ]}})
                        .to_string(),
                    )
                } else {
                    (
                        200,
                        json!({"repository":{"id":32,"projects":[]}}).to_string(),
                    )
                }
            } else {
                (404, "{}".to_string())
            }
        });
        let cfg = mock_config(
            &mock.url,
            &std::env::temp_dir().join(format!("abf-mcp-inline-{}", std::process::id())),
        );
        let server = AbfMcpServer::new(Arc::new(AppState::new(Arc::new(cfg))));
        let out = server
            .abf_export_repository_projects(Parameters(ExportProjectsArgs {
                owner: Some("djam".to_string()),
                repository_id: None,
                format: "csv".to_string(),
                path: None,
                per_page: Some(2),
                max_pages: Some(10),
                confirm: false,
            }))
            .await
            .unwrap();
        let text = out
            .content
            .iter()
            .find_map(|c| c.as_text())
            .map(|t| t.text.clone())
            .unwrap_or_default();
        assert!(text.contains("\"content\""), "unexpected result: {text}");
        assert!(text.contains("project,repository,platform"));
        mock.join();
    }

    #[test]
    fn extracts_spec_paths_from_branch_listing() {
        let html = r#"
            <a href="/djam/0ad/src/branch/rosa2016.1/0ad.spec">0ad.spec</a>
            <a href="/djam/0ad/src/branch/rosa2016.1/README.md">README.md</a>
            <a href="/djam/0ad/src/branch/rosa2016.1/0ad.spec?raw=1">again</a>
        "#;
        assert_eq!(extract_spec_paths(html), vec!["0ad.spec".to_string()]);
    }

    #[test]
    fn detects_anubis_challenge() {
        assert!(is_anubis("<h1>Making sure you're not a bot!</h1>"));
        assert!(!is_anubis("Name: 0ad\nVersion: 0.28.0\n"));
    }

    #[test]
    fn raw_url_encodes_branch_slashes() {
        assert_eq!(
            raw_file_url(
                "https://abf.example",
                "djam",
                "0ad",
                "back/port",
                "0ad.spec"
            ),
            "https://abf.example/djam/0ad/raw/back%2Fport/0ad.spec"
        );
    }

    #[tokio::test]
    async fn project_file_reads_raw_text_without_clone() {
        let mock = MockServer::new(3, |path| {
            if path.contains("/api/v1/projects/get_id.json") {
                (200, json!({"project":{"id":1}}).to_string())
            } else if path.contains("/api/v1/projects/1.json") {
                (
                    200,
                    json!({"project":{
                        "id":1,
                        "fullname":"djam/0ad",
                        "default_branch":"rosa2016.1"
                    }})
                    .to_string(),
                )
            } else if path.contains("/djam/0ad/raw/rosa2016.1/0ad.spec") {
                (200, "Name: 0ad\nVersion: 0.28.0\nRelease: 1\n".to_string())
            } else {
                (404, "{}".to_string())
            }
        });
        let cfg = mock_config(
            &mock.url,
            &std::env::temp_dir().join(format!("abf-mcp-file-{}", std::process::id())),
        );
        let server = AbfMcpServer::new(Arc::new(AppState::new(Arc::new(cfg))));
        let out = server
            .abf_project_file(Parameters(ProjectFileArgs {
                project: "djam/0ad".to_string(),
                path: "0ad.spec".to_string(),
                branch: None,
                max_bytes: None,
            }))
            .await
            .unwrap();
        let text = out
            .content
            .iter()
            .find_map(|c| c.as_text())
            .map(|t| t.text.clone())
            .unwrap_or_default();
        assert!(text.contains("Name: 0ad"), "unexpected result: {text}");
        mock.join();
    }
}
