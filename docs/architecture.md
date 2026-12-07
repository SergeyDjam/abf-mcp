# Архитектура

## Обзор

`abf-mcp` — автономная утилита, которая работает поверх библиотеки `rabf` и
предоставляет ABF как MCP-сервер.

```
MCP client (OpenCode / Claude / Cursor)
        │  MCP (stdio или Streamable HTTP)
        ▼
┌──────────────────────────────────────────────┐
│ abf-mcp                                      │
│  ├─ tools.rs        — 45 tools, 3 prompts    │
│  ├─ config.rs       — только настройки MCP   │
│  ├─ endpoints.rs    — пути ABF API (код)     │
│  ├─ api.rs          — обёртка над rabf       │
│  ├─ ollama.rs       — модели-советники       │
│  └─ cycle.rs        — полный цикл сборки     │
└──────────────────────────────────────────────┘
        │  rabf::api::ApiClient (blocking + rustls)
        ▼
   ABF API / FileStore / git
```

## Границы ответственности

| Слой | Отвечает за |
|---|---|
| `rabf` | ABF-адреса, секреты, группу, платформу, HTTP-клиент, FileStore, git, spec |
| `abf-mcp` | MCP-протокол, инструменты, политики, Ollama, оркестрация цикла |
| MCP-клиент | решение, какие инструменты вызвать; финальные подтверждения |

ABF-настройки **не дублируются** в MCP-конфиге: `abf-mcp` вызывает
`AbfConfig::load_toml` / `load_legacy_ini` / `load` из `rabf`.

## Пути ABF API

Пути `/api/v1/...` — детерминированная часть протокола. Они заданы в
`src/endpoints.rs` и не являются пользовательской настройкой. Это защищает от
случайной поломки конфигурации и упрощает поддержку разных версий ABF.

## Перечисление репозиториев владельца

```
abf_owner_repositories(owner)
  → /search?type=platforms&query=<owner>
  → /platforms/{id}.json → repositories[]
  → результат: { id, name, platform }

abf_repository_projects(repository_id, page)
  → /repositories/{id}/projects.json?page=&per_page=
```

Это заменяет старый обход всех страниц `/projects.json` и N+1 запросов
`/projects/{id}.json`. Экспорт CSV/JSON (`abf_export_repository_projects`)
листает `/repositories/{id}/projects.json` внутри одного вызова.

## Транспорты

- **stdio** (по умолчанию) — клиент запускает `abf-mcp` дочерним процессом.
- **Streamable HTTP** — `POST /mcp`; при заданном `[mcp].bearer_token`
  требуется `Authorization: Bearer <token>`. Диагностический `GET /health`
  доступен без токена и возвращает `{status,name,version}`; `GET /` — `404`.

Конфиг читается один раз при старте. `--version` и `--help` работают без
конфига.

## Политики безопасности

1. `mcp.enable_write = false` по умолчанию — write-tools возвращают
   `ABF_WRITE_DISABLED`.
2. Destructive-tools требуют `confirm = true` — иначе `ABF_CONFIRM_REQUIRED`.
3. `mcp.allowed_roots` ограничивает upload/fetch/clone; пустой список означает
   «любые пути» и не рекомендуется.
4. Секреты не сериализуются в ответы; `abf_config_check` показывает только
   флаги.
5. Вывод сборок, логи и spec считаются недоверенным вводом.

## Роль Ollama

Модели — **советники**, а не исполнители:

- `planner` — предлагает план сборки (JSON);
- `explainer` — объясняет ошибку сборки (JSON);
- `changelog` — генерирует текст `%changelog`.

Tool-calling моделям не нужен: действия выполняет детерминированный код.
Агентский режим с вызовом инструментов моделью — следующий этап, см.
[`../BACKLOG.md`](../BACKLOG.md).

## Цикл сборки

```
plan (Ollama) → build (rabf) → poll (ABF API)
   ├─ success → [confirm] publish → changelog (Ollama) → done
   ├─ failure → explain (Ollama) → анализ → retry/stop
   └─ timeout/cancel → aborted
```

Состояние цикла хранится в `[cycle].state_dir` и доступно через
`abf_cycle_status` или `abf://cycle/{id}`. `abf_run_cycle` возвращает
`cycle_id` сразу и работает в фоне.
