# Проверка работоспособности abf-mcp

Чек-лист: сервер поднят, MCP-инструменты доступны, аккаунт и данные ABF
читаются. Выполнять по порядку.

Сервер: `http://127.0.0.1:8223` (HTTP-транспорт `/mcp`, health `/health`).
Настройка OpenCode: `/config/home/.config/opencode/opencode.jsonc` →
`mcp.servers.abf.url = http://127.0.0.1:8223/mcp`.

## 1. Подключение MCP (первый вызов)

```js
await tools.abf.abf_health({})
```

Ожидаемо:

```json
{
  "status": "ok",
  "server": "abf-mcp",
  "version": "0.5.0",
  "server_url": "http://127.0.0.1:8223/mcp",
  "abf_url": "https://abf.rosa.ru",
  "credentials_configured": true
}
```

Не сканируй порты и не используй `browser`/`webfetch` для этой проверки.
Если нужен HTTP-health: `GET http://127.0.0.1:8223/health` (порт **8223**).

## 2. Конфигурация и учётные данные

```js
await tools.abf.abf_config_check({})
```

Ожидаемо:

| Ключ | Значение |
|---|---|
| `abf_url` | `https://abf.rosa.ru` |
| `file_store_url` | `https://file-store.rosa.ru` |
| `git_uri` | `git@abf.rosa.ru:` |
| `default_group` | `djam` |
| `default_build_platform` | `rosa2016.1` |
| `write_enabled` | `false` |
| `transports` | `["http"]` |
| `allowed_roots` | содержит каталог для экспорта |
| `ollama_enabled` | `true` |
| `ollama_models` | `planner`, `explainer`, `changelog` |
| `credentials_configured` | `true` |

`write_enabled: false` — ожидаемо: ABF write-инструменты заблокированы.
Локальный экспорт (`abf_export_repository_projects`) при этом работает.

## 3. Архитектуры

```js
await tools.abf.abf_arch_list({})
```

Ожидаемо: 7 записей — `i586`, `x86_64`, `aarch64`, `i686`, `e2kv4`, `riscv64`,
`loongarch64`.

## 4. Аккаунт

```js
await tools.abf.abf_user_current({})
```

Ожидаемо: текущий аккаунт с `id`, `uname`, `name`, `own_projects_count`.
Если нужен конкретный пользователь:
`abf_user_get({ login: 'djam' })` → id 28, `own_projects_count: 2357`.

Поиск: `await tools.abf.abf_search({ kind: 'users', query: 'djam' })`.

## 5. Репозитории владельца (главный сценарий)

```js
await tools.abf.abf_owner_repositories({ owner: 'djam' })
```

Ожидаемо: платформа `djam_personal` (id 26) и репозиторий
`{ id: 32, name: "main", platform: "djam_personal" }`.

Больше **не нужно** листать 338 страниц `/projects.json` и вызывать
`abf_project_get` для каждого проекта.

## 6. Проекты репозитория

```js
await tools.abf.abf_repository_projects({ repository_id: 32, page: 1, per_page: 100 })
```

Ожидаемо: непустой `items`, `has_more`, `next_page`. Листать по `next_page`,
пока `has_more = true`.

## 7. Файл и spec без clone

```js
await tools.abf.abf_project_file({
  project: 'djam/0ad',
  path: '0ad.spec',
  branch: 'rosa2016.1',
})

await tools.abf.abf_spec_get({ project: 'djam/0ad', branch: 'rosa2016.1' })
```

Ожидаемо: `content` с текстом spec, `bytes`, `truncated: false`.
Для одного файла не нужен `abf_git_clone`.

## 8. Экспорт CSV/JSON

```js
// Вариант 1: файл на стороне сервера (path внутри mcp.allowed_roots)
await tools.abf.abf_export_repository_projects({
  owner: 'djam',
  format: 'csv',
  path: '/tmp/djam_repos.csv',
  confirm: true,
})

// Вариант 2: content прямо в ответе (работает при разных FS)
await tools.abf.abf_export_repository_projects({
  owner: 'djam',
  format: 'csv',
})
```

Ожидаемо: `{ format, rows, repositories, pages_fetched, truncated }` и либо
`path`, либо `content`. CSV начинается с
`project,repository,platform,repository_id,project_id`.

Инструмент сам обходит страницы и дедуплицирует проекты. `enable_write` не
требуется; `path` должен быть внутри `mcp.allowed_roots`.

## Известные сбои (ожидаемые)

| Вызов | Результат | Причина |
|---|---|---|
| `abf_info({ kind: 'repositories' })` | `ABF_BAD_REQUEST` | глобального `/api/v1/repositories.json` нет; использовать owner/repository tools |
| `abf_platform_list({})` | работает через fallback | `/api/v1/platforms.json` может отдавать 500 |
| `abf_show({ kind: 'build-platforms' })` | работает через fallback | тот же upstream-эндпоинт |
| `abf_build_create(...)` и др. write | `ABF_WRITE_DISABLED` | `enable_write = false` в конфиге |

## Один запрос целиком (Code Mode)

```js
const out = {};
for (const [name, fn] of Object.entries({
  health: async () => {
    const r = await fetch('http://127.0.0.1:8223/health');
    return { status: r.status, body: await r.text() };
  },
  config: () => tools.abf.abf_config_check({}),
  arches: () => tools.abf.abf_arch_list({}),
  user: () => tools.abf.abf_user_get({ login: 'djam' }),
  owner_repos: () => tools.abf.abf_owner_repositories({ owner: 'djam' }),
  repo_projects: () => tools.abf.abf_repository_projects({ repository_id: 32, page: 1 }),
})) {
  try { out[name] = await fn(); }
  catch (e) { out[name] = { error: e.message }; }
}
return JSON.stringify(out, null, 2);
```

## Критерий успеха

- шаг 1 вернул `200` и `status: "ok"` (version 0.5.0);
- шаги 2–8 вернули данные без `error`;
- ожидаемые ошибки из таблицы «Известные сбои» не учитываются.

Если всё выполнено — `abf-mcp` работоспособен и готов к интеграции.
