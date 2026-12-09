# Справочник инструментов

Всего 47 инструментов. `readOnlyHint` — безопасное чтение; `destructiveHint` —
изменяет состояние и требует `enable_write = true` и `confirm = true`.

## Чтение

| Инструмент | Аргументы | Назначение |
|---|---|---|
| `abf_search` | `kind`, `query` | поиск users/groups/platforms/projects |
| `abf_info` | `kind`, `filters?`, `output?`, `page?`, `per_page?` | списки `platforms/projects/users/groups`; возвращает `next_page`/`has_more` |
| `abf_owner_repositories` | `owner` | владелец → personal-платформы → репозитории |
| `abf_repository_projects` | `repository_id`, `page?`, `per_page?` | проекты репозитория (серверная пагинация) |
| `abf_project_get` | `name`, `include_refs?` | проект `[owner/]name` + git refs |
| `abf_project_file` | `project`, `path`, `branch?`, `max_bytes?` | один файл через raw-URL, без clone |
| `abf_spec_get` | `project`, `branch?`, `path?` | `.spec` из корня ветки, без clone |
| `abf_platform_list` | `kind?` | платформы (фильтр по типу) |
| `abf_platform_get` | `id` | платформа по id |
| `abf_platform_list_for_build` | — | платформы, доступные для сборки |
| `abf_arch_list` | — | архитектуры |
| `abf_user_get` | `id?` / `login?` | пользователь |
| `abf_user_current` | — | текущий аккаунт (`/user.json`) |
| `abf_group_get` | `id` | группа |
| `abf_group_list` | — | группы аккаунта |
| `abf_members` | `kind`, `id` | участники project/group/platform |
| `abf_repository_get` | `id` | репозиторий |
| `abf_build_get` | `id` | задача сборки, логи, статус |
| `abf_build_list` | `project?`, `page?`, `per_page?`, `filters[]` | список сборок с `filter[...]` |
| `abf_pull_request_list` | `project?`, `filter?`, `status?`, `sort?`, `direction?`, `since?`, `page?`, `per_page?` | список PR |
| `abf_filestore_info` | `sha1` | есть ли файл в FileStore |
| `abf_status` | `ids[]` | краткий статус сборок |
| `abf_show` | `kind?` | build-platforms / save-to-platforms и т.п. |
| `abf_health` | — | проверка подключения: version/server_url/abf_url/credentials |
| `abf_config_check` | — | санитизированный конфиг (без секретов) |

## Запись (нужен `confirm = true`)

| Инструмент | Аргументы | Назначение |
|---|---|---|
| `abf_build_create` | `project`, `branch?`/`tag?`/`commit?`, `save_to_repository?`, `arches[]`, `repositories[]`, `build_lists[]`, `auto_publish_status?`, `skip_personal`, `testing`, `no_extra_tests`, `auto_create_container?`, `no_cached_chroot`, `save_chroot`, `update_type?`, `external_nodes?`, `confirm` | создать задачи сборки |
| `abf_build_action` | `id`, `action`, `confirm` | cancel/publish_testing/rerun_tests/reject_publish/create_container |
| `abf_build_publish` | `ids[]`, `confirm` | публикация (PUT `publish.json`) |
| `abf_project_create` | `name`, `owner?`, `owner_id`, `owner_type?`, `description?`, `visibility`, `confirm` | создать проект |
| `abf_project_update` | `project`, `name?`, `description?`, `visibility?`, `branch?`, `confirm` | обновить настройки |
| `abf_project_destroy` | `project`, `confirm` | удалить проект |
| `abf_project_fork` | `source`, `target`, `confirm` | fork |
| `abf_project_alias` | `source`, `target`, `confirm` | alias |
| `abf_project_add_to_repo` | `repository_id`, `project`, `confirm` | добавить в репозиторий |
| `abf_project_remove_from_repo` | `repository_id`, `project`, `confirm` | убрать из репозитория |
| `abf_pull_request_create` | `project`, `dest?`, `from_ref`, `to_ref`, `title`, `body`, `confirm` | pull request |
| `abf_chain_build` | `projects[]`, `branch?`, `arches[]`, `timeout`, `confirm` | последовательная сборка |

## Локальные / FileStore

| Инструмент | Аргументы | Назначение |
|---|---|---|
| `abf_filestore_upload` | `path`, `confirm` | загрузка файла → `{path, sha1}` |
| `abf_filestore_fetch` | `hashes[]`, `directory?`, `only[]` | скачивание с докачкой |
| `abf_git_clone` | `project`, `branch?`, `directory?` | clone в `allowed_roots` |
| `abf_export_repository_projects` | `owner?` / `repository_id?`, `format`, `path?`, `per_page?`, `max_pages?`, `confirm` | CSV/JSON: без `path` — `content` в ответе, с `path` — файл в `allowed_roots`; без `enable_write` |

## Ollama и цикл

| Инструмент | Аргументы | Роль модели |
|---|---|---|
| `abf_plan_build` | `project`, `branch?`, `arches[]` | `planner` |
| `abf_explain_build` | `id` | `explainer` |
| `abf_changelog_generate` | `project`, `git_log` | `changelog` |
| `abf_run_cycle` | `project`, `branch?`, `arches[]`, `auto_publish`, `confirm` | полный цикл в фоне |
| `abf_cycle_status` | `cycle_id` | — |
| `abf_cycle_cancel` | `cycle_id` | — |

## Коды ошибок

| Код | Причина |
|---|---|
| `ABF_CONFIG` | ошибка конфигурации MCP |
| `ABF_API` | ошибка ABF API |
| `ABF_AUTH` | ABF требует авторизации (HTTP 401) |
| `ABF_FORBIDDEN` | нет прав (HTTP 403) |
| `ABF_NOT_FOUND` | ресурс не найден (HTTP 404) |
| `ABF_RATE_LIMIT` | превышен лимит (HTTP 429) |
| `ABF_NETWORK` | сетевая ошибка |
| `ABF_JSON` | некорректный JSON |
| `OLLAMA_DISABLED` | `[ollama].enabled = false` |
| `OLLAMA_ERROR` | ошибка Ollama |
| `ABF_WRITE_DISABLED` | `mcp.enable_write = false` |
| `ABF_CONFIRM_REQUIRED` | destructive-tool без `confirm = true` |
| `ABF_PATH_NOT_ALLOWED` | путь вне `allowed_roots` |
| `ABF_CYCLE` | ошибка цикла |
| `ABF_BAD_REQUEST` | некорректные аргументы |

## Промпты

- `abf-cycle` — полный цикл.
- `abf-build-prepare` — подготовка параметров сборки.
- `abf-project-audit` — аудит проекта.

## Ресурсы

- `abf://config` — санитизированные настройки.
- `abf://cycle/{id}` — состояние цикла.
