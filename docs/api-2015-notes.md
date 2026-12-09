# Заметки по ABF API (документация 2015 года)

Источник: `/config/home/projects/ABF/abf-doc-master/content/abf/api/`.
Документация старая (2015), часть ответов описана через ERB-заготовки
(`<%= json(:...) %>`), поэтому схемы проверялись по живым ответам ABF и по
`abf-console-client` / `packaging-tools`.

## Что подтвердилось

- `GET /api/v1/repositories/:id/projects.json` — проекты репозитория лежат в
  `{"repository": {"projects": [...]}}`. Ошибка 0.2.0 (чтение верхнеуровневого
  `projects`) исправлена в 0.2.1.
- `GET /api/v1/projects/get_id.json?name=&owner=`.
- `GET /api/v1/projects/:id/refs_list.json`.
- `GET /api/v1/build_lists/:id.json`, `POST /api/v1/build_lists.json`.
- `PUT /api/v1/build_lists/:id/publish.json` (а не GET).
- `GET /api/v1/search.json?type=&query=`.
- Пагинация: `page`, `per_page` (максимум 100); в ответе бывает `Link`
  header (`next`/`last`/`prev`/`first`). Наш клиент сейчас использует
  `has_more`/`next_page` по размеру страницы; `Link` можно добавить позже.
- Rate limit: 2000 запросов/час (заголовки `X-RateLimit-*`).

## Добавлено в MCP 0.4.0

| Endpoint | Инструмент |
|---|---|
| `GET /api/v1/user.json` | `abf_user_current` |
| `GET /api/v1/groups.json` | `abf_group_list` |
| `GET /projects|groups|platforms/{id}/members.json` | `abf_members` |
| `GET /platforms/platforms_for_build.json` | `abf_platform_list_for_build` |
| `GET /pull_requests.json`, `/projects/{id}/pull_requests.json` | `abf_pull_request_list` |
| `PUT /build_lists/{id}/{cancel,publish_into_testing,rerun_tests,reject_publish,create_container}.json` | `abf_build_action` |
| `filter[...]` для build_lists | `abf_build_list.filters` |

## Что сознательно не добавлено

- **`GET /repositories/:id/packages.csv`** — только owner/admin и
  **один запрос на платформу раз в 15 минут**. Добавлять без кэша опасно;
  в бэклоге.
- **Управление группами/платформами/участниками** (create/update/destroy,
  add/remove member, update role, signatures, repo lock) — write-операции,
  пока не нужны; бэклог.
- **`/user/notifiers.json`, update current user** — персональные настройки,
  не для агента.
- **PR merge/update/commits/files** — можно добавить позже; сейчас есть
  list + create.
- **`platforms/:id/clone.json`, `clear.json`** — опасные операции, бэклог.

## Расхождения и осторожность

- Документация говорит, что все URL заканчиваются `.json`. На практике
  сторонний `packaging-tools` использует
  `/api/v1/repositories/10/projects` **без** `.json`. MCP пробует `.json`,
  затем plain-endpoint.
- `GET /api/v1/platforms.json` на `abf.rosa.ru` периодически отдаёт 500;
  `abf_platform_list`/`abf_show`/`abf_info(platforms)` имеют fallback на
  `search?type=platforms`.
- Статусы публикации в документации: `0, 8000, 11000, 12000, 14000`;
  текущий `abf-console-client` дополнительно разрешает `6000`. MCP следует
  поведению клиента (`0/6000/8000/11000/12000`).
- `auto_create_container` в документации по умолчанию `false`, а
  `abf-console-client`/`rabf` ставят `true`; MCP использует `rabf`.

## Проверено на живом abf.rosa.ru (2026-12-07)

| Endpoint / инструмент | Результат |
|---|---|
| `abf_health` | ✅ `0.4.0`, `server_url`, `abf_url`, credentials |
| `GET /user.json` → `abf_user_current` | ✅ id 28, `djam`, 2357 проектов |
| `GET /groups.json` → `abf_group_list` | ✅ 19 групп |
| `GET /projects/195833/members.json` → `abf_members` | ✅ 1 участник |
| `GET /platforms/platforms_for_build.json` | ✅ 10 платформ |
| `GET /repositories/32/projects.json` | ✅ проекты `djam/*`, пагинация работает |
| `GET /build_lists.json?filter[...]` | ✅ фильтры и project build lists |
| `GET /pull_requests.json?filter=all` | ✅ список PR |
| `GET /projects/195833/pull_requests.json` | ⚠️ 404 (у проекта нет PR либо endpoint недоступен) |

Вывод: `pull_request_list` полезен глобально с `filter: "all"`;
project-specific вариант нужно проверять на проектах, где PR точно есть.

## Чтение файлов без clone (0.5.0)

Документация 2015 года не описывает чтение отдельного файла, но git-фронтенд
ABF отдаёт raw-URL:

```
GET {abf_url}/{owner}/{project}/raw/{branch}/{path}
```

С Basic Auth это работает без клонирования:

- `abf_project_file({ project, path, branch? })` — один файл;
- `abf_spec_get({ project, branch?, path? })` — ищет `<project>.spec`, затем
  сканирует HTML-листинг ветки `/{owner}/{project}/src/branch/{branch}/`.

Важно: на `abf.rosa.ru` raw-URL и web-листинг закрыты **Anubis** (HTML-челлендж
даже с Basic Auth). Инструменты детектируют это и переходят на git-fallback:
bare-клон с `--filter=blob:none` в `/tmp/abf_cache/git` + `git show`. Это
дороже raw-URL, но не требует полного рабочего clone на каждый файл и
переиспользует кэш.

## Рекомендации на будущее

- Захватывать `Link` header в `rabf::ApiClient`, чтобы пагинация была точной.
- Добавить `abf_repository_packages` с кэшем и предупреждением о лимите
  15 минут.
- Добавить read-only `abf_project_members`/`abf_group_members` уже покрыто
  `abf_members`.
- Проверить на живом ABF новые endpoint’ы (`user.json`, `groups.json`,
  `members.json`, `pull_requests.json`, `build_lists/.../cancel.json`) и
  зафиксировать фактический JSON в тестах.
