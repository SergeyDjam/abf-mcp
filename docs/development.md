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
