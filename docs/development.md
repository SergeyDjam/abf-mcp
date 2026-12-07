# Разработка

## Требования

- Rust 1.85+ (edition 2021).
- Настроенный `rabf` для интеграционных проверок (не обязателен для юнит-тестов).

## Сборка и проверки

```sh
cargo fmt --all
cargo build --release
cargo test --release
cargo clippy --all-targets --locked -- -D warnings
```

`abf-mcp` использует `rabf` как path-зависимость; при изменениях в `rabf`
проверяйте оба crate.

## CI

Workflow: `.github/workflows/ci.yml`.

- `test` — fmt, build, test, clippy.
- `build-gnu` — x86_64/i686/aarch64.
- `build-musl-static` — x86_64/i686/aarch64/armv7 через `cross`.
- `build-alpine` — нативная musl-сборка.
- `docker` — сборка образа.
- `release` — артефакты и `SHA256SUMS` по тегам `v*` / `abf-mcp-v*`.

Если `rabf` не лежит рядом (`../rabf`), workflow клонирует его из
`SergeyDjam/rabf` (по умолчанию) в `../rabf`.

Переопределение через repository variables:

```
RABF_REPOSITORY=SergeyDjam/rabf   # owner/repo или полный URL, это дефолт
RABF_REF=main                     # необязательно; пусто = default branch
```

Логика вынесена в composite action
`.github/actions/prepare-rabf/action.yml`.

## Docker

```sh
# из каталога, где лежат rabf/ и abf-mcp/
# если rabf нет рядом:
# git clone https://github.com/SergeyDjam/rabf
docker build -f abf-mcp/Dockerfile -t abf-mcp .
docker run --rm -p 8223:8223 \
  -v "$PWD/abf-mcp/config.toml:/etc/abf-mcp/config.toml:ro" \
  -v "$PWD/rabf-config.toml:/etc/abf/config.toml:ro" abf-mcp
```

В контейнере `[mcp].http_host = "0.0.0.0"`, `[rabf].config =
"/etc/abf/config.toml"`. Порт по умолчанию — **8223**.

## systemd

Unit: `packaging/abf-mcp.service`.

```sh
sudo install -Dm755 target/release/abf-mcp /usr/local/bin/abf-mcp
sudo useradd --system --user-group --home /var/lib/abf-mcp --shell /usr/sbin/nologin abf-mcp
sudo install -Dm644 packaging/abf-mcp.service /etc/systemd/system/abf-mcp.service
sudo install -Dm644 config.toml /etc/abf-mcp/config.toml
sudo systemctl daemon-reload && sudo systemctl enable --now abf-mcp
```

`ProtectHome=true`: конфиг `rabf` держите в `/etc/abf/config.toml` и указывайте
`[rabf].config`.

## Структура

```
src/
  main.rs       — CLI (--version/--help), выбор транспорта
  config.rs     — настройки MCP + загрузка конфига rabf
  endpoints.rs  — пути ABF API
  api.rs        — обёртка над rabf::api::ApiClient
  error.rs      — AppError и коды
  ollama.rs     — клиент Ollama
  cycle.rs      — состояние и полный цикл
  tools.rs      — инструменты, промпты, ресурсы, ServerHandler
docs/           — архитектура, конфигурация, инструменты
Dockerfile      — multi-stage образ (порт 8223)
packaging/      — systemd unit
.github/        — CI
```

## Версионирование

- **SemVer** (`MAJOR.MINOR.PATCH`).
- Версия хранится в `Cargo.toml` и попадает в `serverInfo` MCP и `--version`.
- Каждое изменение поведения сопровождается записью в `CHANGELOG.md`
  (формат Keep a Changelog).
- До 1.0.0 допустимы ломающие изменения в `MINOR`, но они всё равно
  фиксируются в CHANGELOG.

### Порядок релиза

1. Обновить `version` в `Cargo.toml`.
2. Перенести пункты из `[Unreleased]` в новую секцию `CHANGELOG.md`.
3. `cargo fmt --all && cargo build --release && cargo test --release &&`
   `cargo clippy --all-targets --locked -- -D warnings`.
4. Тег: `abf-mcp-vX.Y.Z`.
5. Приложить `target/release/abf-mcp` и `SHA256SUMS`.

## Тесты

- Юнит-тесты: `src/**` (`#[cfg(test)]`).
- Контрактные проверки путей: `endpoints::tests`.
- Загрузка конфига `rabf`: `config::tests::rabf_config_is_loaded_from_rabf_level`.
- Регистрация инструментов и промптов: `tools::tests`.
- Политики записи: `tools::tests::write_gate_is_closed_by_default`.

## Документация

- `README.md` — быстрый старт и обзор.
- `docs/architecture.md` — компоненты и поток данных.
- `docs/opencode-desktop.md` — подключение к OpenCode Desktop.
- `docs/configuration.md` — полный справочник конфига.
- `docs/tools.md` — инструменты, аргументы, коды ошибок.
- `BACKLOG.md` — следующий этап (tool calling) и прочие задачи.
