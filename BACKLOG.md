# Бэклог `abf-mcp`

Статусы: `done` — реализовано, `next` — следующий этап, `todo` — запланировано,
`idea` — без обязательств.

## Этап 1 — MCP-сервер (done)

- 45 инструментов, 3 промпта, ресурсы `abf://config` и `abf://cycle/{id}`.
- stdio + Streamable HTTP, Bearer-токен.
- ABF-настройки — в конфиге `rabf`; пути API — в `src/endpoints.rs`.
- Гейты записи, песочница путей, полный цикл `plan → build → poll → explain →
  publish → changelog` с моделями Ollama в роли советников.
- Тесты: 11 в `abf-mcp`, 37 в `rabf`; clippy `-D warnings`; release-сборка.

### 0.2.0 — по сессии «Check abf connection» (done)

- `abf_repository_projects` — прямой список проектов репозитория вместо
  обхода всех страниц и N+1 запросов.
- `abf_owner_repositories` — владелец → personal-платформы → репозитории.
- `abf_export_repository_projects` — CSV/JSON с серверной пагинацией.
- `next_page`/`has_more`/`per_page` в списках.
- Фолбэк платформ на `/search` и понятные коды `ABF_AUTH`/`ABF_NOT_FOUND`.

---

## Этап 2 — Агентский режим с tool calling (`next`)

**Цель.** Дать Ollama-модели возможность самостоятельно вызывать инструменты
`abf_*` через `/api/chat` с массивом `tools`, когда это понадобится после
первого этапа. Сейчас модель — советник; в агентском режиме она становится
исполнителем верхнего уровня, но **не обходит** политики безопасности сервера.

### Конфигурация (предлагаемая)

```toml
[agent]
enabled = false                 # по умолчанию выключено
model = "qwen2.5:7b"            # модель с поддержкой tools
max_rounds = 12                 # защита от бесконечного цикла
timeout_sec = 120
allow_write = false             # даже если mcp.enable_write = true
allowed_tools = ["abf_*"]       # allowlist, можно сузить
```

`[agent].model` — отдельно от `[ollama.models]` (роли planner/explainer/changelog
остаются советниками).

### Как работает

1. Сервер собирает JSON Schema инструментов из MCP-реестра (те же описания и
   схемы, что видит клиент).
2. Вызывает Ollama `/api/chat` с `tools`.
3. Если модель вернула `tool_calls`, сервер выполняет их через тот же
   диспетчер, что и MCP `tools/call`, и возвращает результаты в чат.
4. Цикл повторяется до финального текстового ответа, `max_rounds` или
   отмены.
5. Каждый write-tool проходит `Policy`: `mcp.enable_write`, `confirm`,
   `allowed_roots`. Агентский режим не может повысить свои права.

### Новые точки входа

- инструмент `abf_agent_run` (вход: цель/проект, `confirm`, лимиты);
- ресурс `abf://agent/{id}` — состояние агентского прогона;
- промпт `abf-agent` — инструкция по постановке цели.

### Задачи

- [ ] `[agent]` в конфиге + валидация (модель, лимиты, allowlist).
- [ ] Проверка поддержки tools у модели (пробный `/api/chat` или явный
      `supports_tools = true`).
- [ ] Сборка `tools` из MCP-реестра и цикл `/api/chat`.
- [ ] Диспетчер tool-call → существующие обработчики без дублирования логики.
- [ ] Политики: write-gate, confirm, allowlist, лимит раундов/времени, отмена.
- [ ] Аудит: кто/что вызвал, аргументы (с маскированием секретов), результат.
- [ ] Тесты с mock-Ollama: `tool_calls`, несколько раундов, отказ write,
      превышение `max_rounds`, отмена.
- [ ] Документация и пример конфига.

### Критерии приёмки

- Модель получает список tools и может вызвать read-tool без дополнительных
  флагов.
- Write-tools недоступны, если `mcp.enable_write = false` или
  `[agent].allow_write = false`.
- Destructive-tools требуют `confirm`, даже если вызваны моделью.
- `max_rounds`, `timeout_sec` и отмена работают; зацикливание невозможно.
- Логи сборки и spec считаются недоверенным вводом (prompt injection) —
  они не могут расширить права агента.

### Риски и меры

| Риск | Мера |
|---|---|
| Модель вызывает опасные действия | allowlist + write-gate + confirm |
| Prompt injection из логов/спеки | недоверенный ввод, права не меняются |
| Бесконечный цикл | `max_rounds`, `timeout_sec`, отмена |
| Модель без tool support | явная проверка/флаг, ошибка `OLLAMA_NO_TOOLS` |
| Разрастание контекста | лимит раундов и размера tool-результатов |

---

## Прочие задачи бэклога

### P1 — корректность данных

- [ ] `fresh = true` для `abf_build_get` / `abf_build_list` /
      `abf_status`: обход ETag-кэша, чтобы статус сборки не был устаревшим.
- [ ] Проверка всех эндпоинтов на аутентифицированном живом ABF
      (`get_id`, `platforms_for_build`, `refs_list`, `search`, `info`,
      `publish`) и фиксация форм ответов.
- [ ] Уточнить `abf_show` (build-repos / save-to-repos) по реальным данным.

### P2 — функциональность

- [ ] Bearer-токен HTTP из `keyring`/`vault` (сейчас только `plain`/`env`).
- [ ] MCP Tasks extension для `abf_run_cycle` (вместо ручного polling).
- [ ] Локальные инструменты: `mock`, `rpmbuild`, `copy`, `create` из SRPM —
      с явной пометкой «локальные системные зависимости».
- [ ] `abf_clean` (анализ spec/`.abf.yml`) как отдельный инструмент.
- [ ] Пакетирование: RPM spec, Dockerfile, CI (fmt/clippy/test/release).

### P3 — интеграции и удобство

- [ ] OpenCode skill/plugin с готовыми промптами и примерами.
- [ ] Локализация промптов (ru/en).
- [ ] Метрики/трейсинг MCP-вызовов (OpenTelemetry, опционально).
- [ ] Кэш ответов инструментов с TTL и инвалидацией.
