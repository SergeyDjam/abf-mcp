# Подключение к OpenCode Desktop

Примеры для OpenCode V2 (Desktop, TUI и CLI используют один и тот же конфиг).
Серверы MCP описываются в `mcp.servers`; поле `enabled` из V1 заменено на
`disabled`.

## Предварительно

1. Собран `abf-mcp`:
   ```sh
   cargo build --release
   ```
2. Настроен `rabf` (`~/.config/abf/config.toml` или `~/.abfcfg`) либо указан
   `[rabf].config` в конфиге MCP.
3. Создан конфиг MCP, например `/etc/abf-mcp.toml`
   (шаблон — [`../config.example.toml`](../config.example.toml)).

## Где лежит конфиг OpenCode

- Глобальный: `~/.config/opencode/opencode.json` или `opencode.jsonc`.
- Проектный: `opencode.json(c)` в каталоге проекта или
  `.opencode/opencode.json(c)`.

Проектный конфиг имеет приоритет над глобальным. Изменения применяются без
перезапуска; при необходимости используйте `/reload`.

## Вариант 1: локальный stdio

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

Если конфиг MCP передан аргументом, `environment` можно не задавать:

```jsonc
"command": ["/opt/abf-mcp/abf-mcp", "/etc/abf-mcp.toml"]
```

Для секретов, которые `rabf` берёт из окружения (`source = "env"`), добавьте
их в `environment` — Desktop, запущенный из GUI, может не унаследовать
переменные оболочки:

```jsonc
"environment": {
  "ABF_MCP_CONFIG": "/etc/abf-mcp.toml",
  "ABF_LOGIN": "{env:ABF_LOGIN}",
  "ABF_PASSWORD": "{env:ABF_PASSWORD}"
}
```

## Вариант 2: удалённый Streamable HTTP

В конфиге `abf-mcp`:

```toml
[mcp]
transports = ["http"]          # или ["stdio", "http"]
http_host = "127.0.0.1"
http_port = 8223
bearer_token = { source = "env", value = "ABF_MCP_TOKEN" }
```

В OpenCode:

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

Без Bearer‑токена:

```jsonc
{
  "type": "remote",
  "url": "http://127.0.0.1:8223/mcp",
  "oauth": false
}
```

`oauth: false` обязателен: `abf-mcp` не использует OAuth, иначе OpenCode
попытается выполнить OAuth‑обнаружение.

## Добавление через CLI

```sh
# локальный stdio
opencode mcp add abf --global \
  --env ABF_MCP_CONFIG=/etc/abf-mcp.toml \
  -- /opt/abf-mcp/abf-mcp

# удалённый HTTP с Bearer-токеном
opencode mcp add abf --global \
  --url http://127.0.0.1:8223/mcp \
  --header 'Authorization=Bearer {env:ABF_MCP_TOKEN}'
```

`--global` добавляет сервер во все проекты; без него — в текущий проект.

После добавления HTTP‑сервера через CLI проверьте, что в конфиге стоит
`"oauth": false` — иначе OpenCode попытается выполнить OAuth‑обнаружение.

## Проверка

```sh
opencode mcp list
```

В Desktop: `/mcps` → `abf` → статус `connected`. Если сервер помечен
`needs authentication`, значит включён OAuth — для `abf-mcp` нужно
`"oauth": false`.

Быстрая проверка HTTP вне OpenCode:

```sh
curl -s http://127.0.0.1:8223/health
# {"status":"ok","name":"abf-mcp","version":"0.4.0"}
```

## Имена инструментов

OpenCode добавляет имя сервера к имени инструмента:
`<server>_<tool>`. При имени сервера `abf` инструмент `abf_search` доступен
как `abf_abf_search` (в Code Mode — `tools.abf.abf_search(...)`).
Промпты становятся командами вида `/abf:abf-cycle`.

## Ограничение прав (опционально)

Основной гейт — `mcp.enable_write = false` и `confirm = true`. Дополнительно
можно скрыть write‑инструменты на стороне OpenCode:

```jsonc
{
  "permissions": [
    {
      "action": "abf_abf_build_*",
      "resource": "*",
      "effect": "deny"
    },
    {
      "action": "abf_abf_project_*",
      "resource": "*",
      "effect": "deny"
    }
  ]
}
```

Шаблоны матчатся по нормализованному имени `<server>_<tool>`.

## Диагностика

| Симптом | Причина / решение |
|---|---|
| `Connection refused` на `http://…/mcp` | в `[mcp].transports` нет `"http"`, либо сервер не запущен |
| `GET /` → `404` | это нормально: MCP слушает `POST /mcp`, диагностика — `GET /health` |
| Сервер «висит» в терминале | stdio‑режим ждёт MCP‑клиента; запускайте через OpenCode |
| `needs authentication` | выставьте `"oauth": false` |
| Инструменты не появились | проверьте `opencode mcp list` и `/mcps`; имя сервера должно быть уникальным |
| ABF‑запросы падают с `ABF_CONFIG` | не настроен `rabf` или неверный `ABF_MCP_CONFIG` |
| Файловые инструменты отказывают | путь вне `mcp.allowed_roots` |
