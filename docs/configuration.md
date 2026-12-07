# Конфигурация

## Два уровня настроек

1. **ABF** — адреса, FileStore, логин/пароль, группа, платформа, git URI.
   Живут в конфиге `rabf`: `~/.config/abf/config.toml` или `~/.abfcfg`.
2. **MCP** — транспорт, гейты записи, Ollama, параметры цикла.
   Живут в TOML `abf-mcp`.

Пути ABF API — не настройка: они заданы в `src/endpoints.rs`.

## Запуск

```sh
ABF_MCP_CONFIG=/etc/abf-mcp.toml abf-mcp
# или
abf-mcp /etc/abf-mcp.toml
```

`abf-mcp --version` и `abf-mcp --help` не читают конфиг.

## `[rabf]`

```toml
[rabf]
# Необязательно. Если не задано — штатный поиск rabf:
# ~/.config/abf/config.toml, затем ~/.abfcfg
config = "/home/user/.config/abf/config.toml"
```

Поддерживается TOML (`.toml`) и классический INI (`~/.abfcfg`).

## `[mcp]`

| Ключ | По умолчанию | Описание |
|---|---|---|
| `transports` | `["stdio"]` | `stdio` и/или `http` |
| `http_host` | `127.0.0.1` | адрес HTTP-транспорта |
| `http_port` | `8223` | порт HTTP-транспорта |
| `bearer_token` | — | `SecretSpec` для `Authorization: Bearer` |
| `enable_write` | `false` | разрешить write-tools |
| `allowed_roots` | `[]` | каталоги для file/git-операций |
| `max_response_bytes` | `1048576` | лимит текстового ответа tool |

`transports` принимает только `stdio` и `http`; неизвестное значение — ошибка
старта. Если указан только `stdio`, HTTP‑порт не открывается.

`bearer_token` для HTTP резолвится только из `plain`/`env` (без keyring/Vault
в сетевом middleware).

HTTP‑эндпоинты:

- `POST /mcp` — Streamable HTTP MCP (ответ SSE);
- `GET /health` — без авторизации, возвращает `{status,name,version}`;
- `GET /` — `404` (веб‑интерфейса нет).

## `[ollama]`

| Ключ | По умолчанию | Описание |
|---|---|---|
| `enabled` | `false` | включить LLM-инструменты |
| `url` | — | адрес Ollama |
| `models.planner` | — | модель плана |
| `models.explainer` | — | модель диагностики |
| `models.changelog` | — | модель changelog |
| `timeout_sec` | `30` | таймаут запроса |
| `max_tokens` | — | `num_predict` |
| `temperature` | `0.2` | температура |

При `enabled = true` все три роли обязательны. Tool-calling моделям не нужен:
используется `/api/generate`, для planner/explainer — `format = "json"`.

## `[cycle]`

| Ключ | По умолчанию | Описание |
|---|---|---|
| `poll_interval_sec` | `15` | интервал опроса статуса |
| `timeout_sec` | `3600` | общий таймаут цикла |
| `max_retries` | `2` | зарезервировано для повторов |
| `state_dir` | `/tmp/abf_cache/cycles` | каталог состояний |

## Секреты (`SecretSpec`)

```toml
[password]
source = "env"        # plain | env | keyring | keepassxc | kpx | vault
value = "ABF_PASSWORD"
```

## Пример

Полный шаблон: [`../config.example.toml`](../config.example.toml).
