# Changelog

Все значимые изменения в `abf-mcp` фиксируются здесь.
Формат основан на [Keep a Changelog](https://keepachangelog.com/ru/1.1.0/),
версии следуют [Semantic Versioning](https://semver.org/lang/ru/).

## [Unreleased]

### Planned

- Агентский режим с tool calling (`/api/chat` + `tools`) — см. `BACKLOG.md`.

### Changed

- CI: `rabf` по умолчанию клонируется из `SergeyDjam/rabf` в `../rabf`
  (composite action `.github/actions/prepare-rabf`). Переопределяется
  переменными `RABF_REPOSITORY` / `RABF_REF`.

## [0.5.0] — 2026-12-08

### Added

- `abf_project_file` — чтение одного файла из git-проекта ABF через raw-URL
  с Basic Auth, без `git clone`.
- `abf_spec_get` — чтение `*.spec` из корня ветки: пробует `<project>.spec`,
  затем сканирует HTML-листинг ветки; можно передать `path` явно.
- Fallback на git, если raw-URL закрыт Anubis/бот-защитой: bare-кэш
  `--filter=blob:none` в `/tmp/abf_cache/git` + `git show`.
- Обновлены skill и команды OpenCode: `/abf-file`, `/abf-spec`.

## [0.4.2] — 2026-12-08

### Changed

- Проект позиционируется как независимый ABF MCP: убраны привязки к
  конкретному дистрибутиву/вендору. `abf-console-client` упоминается только
  как эталон для сверки API.
- `abf_git_clone`: убран special-case для одного вендора; имя проекта всегда
  приводится к `[owner/]project`.
- Метаданные Cargo, ссылки CHANGELOG и systemd `Documentation` переведены на
  репозиторий проекта.

## [0.4.1] — 2026-12-08

### Added

- `Dockerfile` — multi-stage сборка, `EXPOSE 8223`, healthcheck `/health`,
  непривилегированный пользователь.
- `packaging/abf-mcp.service` — systemd unit с sandboxing.
- CI адаптирован под `abf-mcp`: fmt/build/test/clippy, GNU/musl/Alpine
  сборки, Docker-образ, release-артефакты и `SHA256SUMS`.
  Для отдельного репозитория `rabf` задаётся `RABF_REPOSITORY`.

### Changed

- Порт HTTP по умолчанию изменён с `8123` на **`8223`** во всех конфигах,
  примерах и документации.

## [0.4.0] — 2026-12-07

Сверка с документацией ABF API 2015 года (`abf-doc-master`).

### Added

- `abf_user_current` — `GET /api/v1/user.json`: текущий аккаунт без угадывания логина.
- `abf_group_list` — `GET /api/v1/groups.json`: группы пользователя.
- `abf_members` — участники проекта/группы/платформы
  (`/projects|groups|platforms/{id}/members.json`).
- `abf_platform_list_for_build` — `/platforms/platforms_for_build.json`.
- `abf_pull_request_list` — `/pull_requests.json` или
  `/projects/{id}/pull_requests.json` с фильтрами.
- `abf_build_action` — `cancel`, `publish_testing`, `rerun_tests`,
  `reject_publish`, `create_container` через
  `/build_lists/{id}/<action>.json`.
- `abf_build_list`: фильтры `filter[status]`, `filter[arch_id]`,
  `filter[project_name]`, `filter[ownership]`, `filter[save_to_*]`,
  `filter[build_for_platform_id]`, `filter[updated_at_*]`, `per_page`.

### Notes

- Документация 2015 года подтвердила структуру
  `{"repository":{"projects":[...]}}` и наличие
  `/repositories/{id}/projects.json`.
- `packages.csv` (лимит: один запрос на платформу раз в 15 минут) и
  write-управление группами/платформами/участниками пока не добавлены.
- Подробный разбор: `docs/api-2015-notes.md`.

## [0.3.0] — 2026-12-07

### Added

- `abf_health` — проверка подключения MCP/ABF: `status`, `version`,
  `server_url`, `abf_url`, `transports`, `credentials_configured`.
  Это первый инструмент для запроса «проверь подключение к ABF».
- MCP `instructions` теперь содержат URL сервера и явные правила:
  `abf_health` первым, без сканирования портов, без browser/webfetch/shell,
  только `tools.abf.*`, без N+1 и обхода всех страниц.
- `abf_config_check` отдаёт `mcp_version` и `server_url`.

### Changed

- Описания `abf_health`/`abf_config_check` явно направляют агента к MCP,
  а не к HTTP-поиску и браузеру.

## [0.2.2] — 2026-12-07

### Changed

- `abf_export_repository_projects`: `path` теперь необязателен. Без `path`
  CSV/JSON возвращается прямо в ответе (`content`), что работает даже когда
  сервер и рабочая директория агента находятся в разных файловых
  пространствах. С `path` файл пишется в `mcp.allowed_roots`, как раньше.

## [0.2.1] — 2026-12-07

### Fixed

- `abf_repository_projects`: ABF отдаёт проекты внутри `repository.projects`
  (а не в корне ответа). В 0.2.0 список всегда был пустым.
- `abf_export_repository_projects` использует то же извлечение и больше не
  экспортирует пустой файл.
- Добавлен fallback на plain-endpoint `/repositories/{id}/projects` для
  инсталляций, где `.json`-вариант не поддерживается (некоторые ABF).

## [0.2.0] — 2026-12-07

Исправления по сессии «Check abf connection»: перечисление репозиториев
владельца больше не требует обхода всех страниц проектов и N+1 запросов.

### Added

- `abf_repository_projects` — проекты репозитория через
  `/api/v1/repositories/{id}/projects.json` с пагинацией.
- `abf_owner_repositories` — владелец → personal-платформы → репозитории
  (без сканирования 338 страниц глобального списка).
- `abf_export_repository_projects` — выгрузка проектов владельца/репозитория
  в CSV/JSON с серверной пагинацией, дедупликацией и записью в
  `mcp.allowed_roots`.
- `per_page` и `next_page`/`has_more` в `abf_info` и
  `abf_repository_projects`.
- Фолбэк `abf_platform_list`/`abf_show`/`abf_info(platforms)` на
  `/search?type=platforms` при недоступном `/platforms.json`.

### Changed

- `abf_info(kind="repositories")` теперь возвращает понятную ошибку
  `ABF_BAD_REQUEST` с указанием использовать `abf_owner_repositories`
  или `abf_repository_projects` (глобального списка репозиториев в ABF нет).
- `abf_export_repository_projects` не требует `mcp.enable_write`: это
  локальная запись файла, достаточно `confirm = true` и `allowed_roots`.
- HTTP-ошибки ABF маппятся в `ABF_AUTH`, `ABF_FORBIDDEN`, `ABF_NOT_FOUND`,
  `ABF_RATE_LIMIT` вместо общего `ABF_API`.

### Fixed

- Неполный/«плавающий» обход списка проектов при сборе репозиториев владельца.
- Ложное впечатление, что «репозиториев свыше 2000»: у personal-платформы
  обычно один репозиторий (`main`), а тысячи — это привязки проектов к нему.

## [0.1.0] — 2026-12-05

Первый публичный этап: MCP-сервер поверх `rabf`.

### Added

- 35 инструментов: справочники, проекты, сборки, публикация, FileStore,
  git clone, Ollama-планирование/диагностика/changelog и полный цикл.
- 3 промпта: `abf-cycle`, `abf-build-prepare`, `abf-project-audit`.
- Ресурсы: `abf://config` и шаблон `abf://cycle/{id}`.
- Транспорты stdio и Streamable HTTP (`POST /mcp`), опциональный Bearer-токен.
- Единый конфиг MCP-сервера: `[rabf]`, `[mcp]`, `[ollama]`, `[cycle]`.
- Гейты записи: `mcp.enable_write`, `confirm = true` для destructive-tools.
- Песочница путей `mcp.allowed_roots`.
- Полный цикл `plan → build → poll → explain → publish → changelog`
  с сохранением состояния в `[cycle].state_dir`.
- Детерминированные пути ABF API в `src/endpoints.rs`.
- Загрузка ABF-настроек из штатного конфига `rabf` без дублирования.
- `--version` / `--help`; serverInfo с именем и версией `abf-mcp`.

### Security

- Write-операции выключены по умолчанию.
- Секреты не попадают в ответы инструментов.
- HTTP-транспорт может быть защищён Bearer-токеном.
- Логи сборки и spec считаются недоверенным вводом (prompt injection).

### Tests

- 11 тестов: конфиг, загрузка из `rabf`, эндпоинты, состояние цикла,
  регистрация инструментов/промптов, write-gate.

[Unreleased]: https://github.com/SergeyDjam/abf-mcp/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/SergeyDjam/abf-mcp/releases/tag/v0.1.0
