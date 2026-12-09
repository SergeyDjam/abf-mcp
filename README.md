# abf-mcp — MCP‑сервер для ABF

Версия **0.5.0** · [CHANGELOG](CHANGELOG.md) · [GPLv3](LICENSE) ·
[Бэклог](BACKLOG.md)

MCP‑сервер для сборочной фермы ABF. Даёт AI‑агентам типизированный доступ к
ABF API, FileStore, git‑операциям и полному циклу сборки с использованием
моделей Ollama.

Эталонный клиент для сверки API — `abf-console-client`. Ядро HTTP‑клиента
переиспользуется из [`rabf`](../rabf) — отдельной копии API‑логики нет.

## Возможности

- **47 инструментов**: справочники, проекты, сборки, публикация, FileStore,
  git clone, Ollama‑планирование/диагностика/changelog, полный цикл и
  серверное перечисление проектов владельца/репозитория с экспортом CSV/JSON.
- **3 промпта**: `abf-cycle`, `abf-build-prepare`, `abf-project-audit`.
- **Ресурсы**: `abf://config`, шаблон `abf://cycle/{id}`.
- **Два транспорта**: stdio (по умолчанию) и Streamable HTTP.
- **Разделение настроек**: ABF‑параметры (адреса, секреты, группа, платформа)
  остаются в конфиге `rabf`; TOML MCP‑сервера содержит только транспорт, гейты
  записи, Ollama и параметры цикла. Пути ABF API — детерминированная часть
  протокола и заданы в `src/endpoints.rs`.
- **Fail fast**: отсутствие обязательного ключа — ошибка запуска.
- **Гейты записи**: write‑операции выключены по умолчанию; destructive‑tools
  требуют `confirm = true`.
- **Песочница путей**: `abf_filestore_upload`, `abf_filestore_fetch` и
  `abf_git_clone` работают только внутри `mcp.allowed_roots`.
- **Чтение файлов без clone**: `abf_project_file` и `abf_spec_get` получают
  файл/spec по raw-URL ABF с Basic Auth; если raw закрыт Anubis — git-fallback
  через кэш `git show`.

## Сборка и тесты

```sh
cargo build --release
cargo test
cargo clippy --all-targets -- -D warnings
```

## Запуск

```sh
ABF_MCP_CONFIG=/etc/abf-mcp.toml ./target/release/abf-mcp
# или
./target/release/abf-mcp /etc/abf-mcp.toml
```

Конфиг читается **один раз** при старте. Полный пример:
[`config.example.toml`](config.example.toml).

Перед запуском должен быть настроен `rabf` (`~/.config/abf/config.toml` или
`~/.abfcfg`) либо путь к его конфигу указан в `[rabf].config`.

### Docker

Контекст сборки должен содержать **и `rabf/`, и `abf-mcp/`**:

```sh
# из каталога, где лежат rabf/ и abf-mcp/
# если rabf нет рядом:
# git clone https://github.com/SergeyDjam/rabf
docker build -f abf-mcp/Dockerfile -t abf-mcp .

docker run --rm -p 8223:8223 \
  -v "$PWD/abf-mcp/config.toml:/etc/abf-mcp/config.toml:ro" \
  -v "$PWD/rabf-config.toml:/etc/abf/config.toml:ro" \
  abf-mcp
```

В контейнере в `[mcp]` укажите `http_host = "0.0.0.0"`
(иначе `127.0.0.1` будет виден только внутри контейнера) и:

```toml
[rabf]
config = "/etc/abf/config.toml"
```

### systemd

```sh
sudo install -Dm755 target/release/abf-mcp /usr/local/bin/abf-mcp
sudo useradd --system --user-group --home /var/lib/abf-mcp --shell /usr/sbin/nologin abf-mcp
sudo install -Dm644 packaging/abf-mcp.service /etc/systemd/system/abf-mcp.service
sudo install -Dm644 config.toml /etc/abf-mcp/config.toml
sudo systemctl daemon-reload
sudo systemctl enable --now abf-mcp
```

`abf-mcp.service` использует `ProtectHome=true`, поэтому конфиг `rabf` должен
быть доступен из `/etc`, например:

```toml
[rabf]
config = "/etc/abf/config.toml"
```

Проверка:

```sh
systemctl status abf-mcp
journalctl -u abf-mcp -f
curl -s http://127.0.0.1:8223/health
```

### Транспорты

```toml
[mcp]
transports = ["stdio"]              # или ["stdio", "http"]
http_host = "127.0.0.1"
http_port = 8223
bearer_token = { source = "env", value = "ABF_MCP_TOKEN" }
```

HTTP‑эндпоинт: `POST http://<host>:<port>/mcp`. Если задан `bearer_token`,
требуется заголовок `Authorization: Bearer <token>`.

Проверка, что порт слушается:

```sh
curl -s http://127.0.0.1:8223/health
# {"status":"ok","name":"abf-mcp","version":"0.5.0"}
```

Ручной MCP‑запрос:

```sh
curl -sS -X POST http://127.0.0.1:8223/mcp \
  -H 'Content-Type: application/json' \
  -H 'Accept: application/json, text/event-stream' \
  -d '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"curl","version":"1"}}}'
```

Важно:

- `GET /` всегда возвращает `404` — это не веб‑интерфейс.
- `GET /health` — единственный диагностический GET.
- `POST /mcp` — рабочий эндпоинт; ответ идёт в формате SSE
  (`text/event-stream`), поэтому в `Accept` должны быть оба типа.
- Если в `transports` указан только `stdio`, порт **не открывается** вообще;
  `curl` получит `Connection refused`. Добавьте `"http"` в список.

### Подключение в OpenCode Desktop

OpenCode V2 использует `mcp.servers` (не `mcp.<name>`) и `disabled` вместо
`enabled`. Конфиг общий для Desktop, TUI и CLI: глобальный
`~/.config/opencode/opencode.json(c)` или проектный `opencode.json(c)`.
Изменения подхватываются без перезапуска.

**Локальный stdio‑сервер:**

```jsonc title="~/.config/opencode/opencode.jsonc"
{
  "$schema": "https://opencode.ai/config.json",
  "mcp": {
    "servers": {
      "abf": {
        "type": "local",
        "command": ["/opt/abf-mcp/abf-mcp"],
        "environment": {
          "ABF_MCP_CONFIG": "/etc/abf-mcp.toml"
        }
      }
    }
  }
}
```

**Удалённый Streamable HTTP:**

```jsonc title="~/.config/opencode/opencode.jsonc"
{
  "$schema": "https://opencode.ai/config.json",
  "mcp": {
    "servers": {
      "abf": {
        "type": "remote",
        "url": "http://127.0.0.1:8223/mcp",
        "oauth": false,
        "headers": {
          "Authorization": "Bearer {env:ABF_MCP_TOKEN}"
        }
      }
    }
  }
}
```

Без Bearer‑токена уберите `headers` (и оставьте `"oauth": false`).

**Через CLI:**

```sh
# stdio
opencode mcp add abf --global --env ABF_MCP_CONFIG=/etc/abf-mcp.toml \
  -- /opt/abf-mcp/abf-mcp

# HTTP с Bearer-токеном
opencode mcp add abf --global \
  --url http://127.0.0.1:8223/mcp \
  --header 'Authorization=Bearer {env:ABF_MCP_TOKEN}'

opencode mcp list
```

Для HTTP после добавления через CLI проверьте, что в конфиге у сервера стоит
`"oauth": false` (иначе OpenCode попытается выполнить OAuth‑обнаружение).

Проверка подключения в Desktop: `/mcps` → `abf` → `connected`.
Подробные примеры и ограничения: [`docs/opencode-desktop.md`](docs/opencode-desktop.md).

## Конфигурация

### `[rabf]` — откуда брать настройки ABF

ABF‑URL, FileStore, логин/пароль, git URI, группа и платформа настраиваются
**в `rabf`** (`~/.config/abf/config.toml` или `~/.abfcfg`) — MCP их не
дублирует.

```toml
[rabf]
# Необязательно. Если не задано — штатный поиск rabf.
config = "/home/user/.config/abf/config.toml"
```

Источники секретов — те же, что в `rabf`: `plain`, `env`, `keyring`,
`keepassxc`, `kpx`, `vault`.

### Пути ABF API

Пути `/api/v1/...` — детерминированная часть протокола ABF, поэтому они
записаны в коде (`src/endpoints.rs`), а не в конфиге. Пользователь не может
случайно сломать их, а разные версии ABF при необходимости поддерживаются
изменением кода, а не конфигурации.

### `[ollama]` — модели по ролям

```toml
[ollama]
enabled = true
url = "http://127.0.0.1:11434"
models = { planner = "llama3.1:8b", explainer = "llama3.1:8b", changelog = "qwen2.5-coder:7b" }
```

При `enabled = false` LLM‑инструменты возвращают ошибку `OLLAMA_DISABLED`.

**Нужен ли `tools_calling` для модели?** Нет. Модели используются как
советники: `planner` предлагает план, `explainer` объясняет ошибку,
`changelog` генерирует текст. Действия (build/publish/upload) выполняет
детерминированный код MCP‑сервера, поэтому модели не вызывают инструменты.
Ollama вызывается через `/api/generate`; для `planner`/`explainer` включается
`format = "json"`, чтобы ответ был валидным JSON.

Если когда‑нибудь понадобится **серверный tool‑loop** (модель сама выбирает
инструменты через `/api/chat` с `tools`), это будет отдельный режим: понадобится
модель с поддержкой tool‑calling и явный флаг в конфиге. В текущей архитектуре
такой флаг был бы недостоверным — он ни на что не влияет.

### `[cycle]` — полный цикл

```toml
[cycle]
poll_interval_sec = 15
timeout_sec = 3600
max_retries = 2
state_dir = "/tmp/abf_cache/cycles"
```

## Инструменты

### Чтение

| Инструмент | Назначение |
|---|---|
| `abf_search` | поиск users/groups/platforms/projects |
| `abf_info` | списки с фильтрами и `-o` |
| `abf_project_get` | проект + git refs |
| `abf_project_file` | один файл из git-проекта (raw, без clone) |
| `abf_spec_get` | `.spec` из корня ветки (без clone) |
| `abf_platform_list` / `abf_platform_get` | платформы |
| `abf_platform_list_for_build` | платформы, доступные для сборки |
| `abf_arch_list` | архитектуры |
| `abf_user_get` / `abf_user_current` | пользователь / текущий аккаунт |
| `abf_group_get` / `abf_group_list` | группа / группы аккаунта |
| `abf_members` | участники проекта/группы/платформы |
| `abf_pull_request_list` | pull requests с фильтрами |
| `abf_repository_get` | репозиторий |
| `abf_owner_repositories` | владелец → платформы → репозитории |
| `abf_repository_projects` | проекты репозитория (пагинация) |
| `abf_build_get` / `abf_build_list` | сборки (фильтры `status`, `arch_id`, `ownership`, …) |
| `abf_build_action` | cancel / publish_testing / rerun_tests / reject_publish / create_container |
| `abf_filestore_info` | проверка SHA1 в FileStore |
| `abf_status` | краткий статус сборок |
| `abf_show` | производная информация |
| `abf_health` | проверка подключения MCP/ABF (первый вызов) |
| `abf_config_check` | санитизированный конфиг (без секретов) |

### Запись (гейт `enable_write`, destructive → `confirm`)

| Инструмент | Назначение |
|---|---|
| `abf_build_create` | создать задачи сборки |
| `abf_build_publish` | публикация (PUT `publish.json`) |
| `abf_chain_build` | последовательная сборка |
| `abf_project_create` / `abf_project_update` / `abf_project_destroy` | проекты |
| `abf_project_fork` / `abf_project_alias` | fork/alias |
| `abf_project_add_to_repo` / `abf_project_remove_from_repo` | репозитории |
| `abf_pull_request_create` | pull request |

### Локальные / FileStore

| Инструмент | Назначение |
|---|---|
| `abf_filestore_upload` | загрузка файла → `{path, sha1}` |
| `abf_filestore_fetch` | скачивание с докачкой (`Range`) |
| `abf_git_clone` | clone с поддержкой `git@host:path` |
| `abf_export_repository_projects` | экспорт проектов владельца/репозитория в CSV/JSON (в ответ или в файл) |

### Ollama и полный цикл

| Инструмент | Роль модели |
|---|---|
| `abf_plan_build` | `planner` |
| `abf_explain_build` | `explainer` |
| `abf_changelog_generate` | `changelog` |
| `abf_run_cycle` | полный цикл в фоне: plan → build → poll → explain → publish → changelog |
| `abf_cycle_status` / `abf_cycle_cancel` | состояние/отмена цикла |

`abf_run_cycle` возвращает `cycle_id` сразу; состояние сохраняется в
`[cycle].state_dir` и доступно через `abf_cycle_status` или ресурс
`abf://cycle/{id}`.

## Безопасность

- `mcp.enable_write = false` по умолчанию.
- Destructive‑tools требуют `confirm = true`.
- `mcp.allowed_roots` ограничивает файловые операции (пустая строка = любые пути,
  не рекомендуется).
- Секреты никогда не попадают в ответы инструментов; `abf_config_check`
  возвращает только флаги.
- HTTP‑транспорт опционально защищён Bearer‑токеном.
- `abf_build_publish` помечен `destructiveHint`, хотя в API это PUT.

## Изменения в `rabf`

Для работы MCP внесены и проверены тестами:

1. Настройки ABF загружаются штатным `AbfConfig::load()` (TOML → INI), без
   дублирования в MCP-конфиге.
2. `RefCell` → `Arc<Mutex>` в кэше секретов (`AbfConfig: Sync`).
3. `publish` — PUT `{"nothing": 1}`, статусы `0/6000/8000/11000/12000`.
4. Корректная докачка FileStore (`Range` + append) без бага эталона с `'wb'`.
5. Алиас ветки `rosa2023.1 → rosa13`.

## Документация

- [`docs/architecture.md`](docs/architecture.md) — компоненты, поток данных,
  политики безопасности, цикл сборки.
- [`docs/opencode-desktop.md`](docs/opencode-desktop.md) — подключение к
  OpenCode Desktop (stdio и HTTP, CLI, диагностика).
- [`docs/configuration.md`](docs/configuration.md) — полный справочник конфига.
- [`docs/tools.md`](docs/tools.md) — 47 инструментов, аргументы, коды ошибок.
- [`docs/healthcheck.md`](docs/healthcheck.md) — smoke-проверка и сценарий
  «репозитории владельца».
- [`docs/api-2015-notes.md`](docs/api-2015-notes.md) — сверка с документацией
  ABF API 2015 года: что подтвердилось, что добавлено, что не добавлено.
- [`docs/development.md`](docs/development.md) — сборка, тесты, версионирование,
  порядок релиза.
- [`CHANGELOG.md`](CHANGELOG.md) — история изменений.
- [`BACKLOG.md`](BACKLOG.md) — следующий этап и отложенные задачи.

## Бэклог

Следующий этап — **агентский режим с tool calling** для Ollama (`/api/chat` +
`tools`), с сохранением всех политик безопасности. Полный список задач,
конфигурация и критерии приёмки: [`BACKLOG.md`](BACKLOG.md).

## Лицензия

GPL‑3.0-only, как и `rabf`.
