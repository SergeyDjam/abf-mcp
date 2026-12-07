//! MCP-сервер ABF. Конфиг читается один раз при запуске.

mod api;
mod config;
mod cycle;
mod endpoints;
mod error;
mod ollama;
mod tools;

use crate::config::Config;
use crate::cycle::AppState;
use crate::tools::AbfMcpServer;
use rmcp::ServiceExt;
use std::path::PathBuf;
use std::sync::Arc;

const USAGE: &str = "\
abf-mcp — MCP server for ABF

USAGE:
    abf-mcp [CONFIG_PATH]
    abf-mcp --version
    abf-mcp --help

The config path can also be set with ABF_MCP_CONFIG.
ABF connection settings are read from the rabf config.";

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    if let Some(arg) = std::env::args().nth(1) {
        match arg.as_str() {
            "-V" | "--version" => {
                println!("abf-mcp {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "-h" | "--help" => {
                println!("{}", USAGE);
                return Ok(());
            }
            _ => {}
        }
    }

    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_target(false)
        .init();

    let path = std::env::args().nth(1).map(PathBuf::from);
    let config = Arc::new(Config::load(path)?);
    let state = Arc::new(AppState::new(config.clone()));

    let mut tasks = Vec::new();
    if config.mcp.transports.iter().any(|t| t == "stdio") {
        use std::io::IsTerminal;
        if std::io::stdin().is_terminal() {
            eprintln!(
                "abf-mcp: stdio transport is waiting for an MCP client on stdin; \
                 HTTP is not enabled (add \"http\" to mcp.transports to listen on a port)"
            );
        }
        let service = AbfMcpServer::new(state.clone())
            .serve(rmcp::transport::stdio())
            .await?;
        tasks.push(tokio::spawn(async move { service.waiting().await }));
    }
    if config.mcp.transports.iter().any(|t| t == "http") {
        serve_http(state.clone()).await?;
    }
    if tasks.is_empty() {
        return Err("no transport configured".into());
    }
    for task in tasks {
        let _ = task.await;
    }
    Ok(())
}

async fn serve_http(state: Arc<AppState>) -> Result<(), Box<dyn std::error::Error>> {
    use axum::response::IntoResponse;
    use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
    use rmcp::transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService,
    };

    let state_for_factory = state.clone();
    let service = StreamableHttpService::new(
        move || Ok(AbfMcpServer::new(state_for_factory.clone())),
        Arc::new(LocalSessionManager::default()),
        StreamableHttpServerConfig::default(),
    );
    let expected_token = state.config.bearer_token();
    let auth = axum::middleware::from_fn(
        move |req: axum::extract::Request, next: axum::middleware::Next| {
            let expected = expected_token.clone();
            async move {
                if let Some(expected) = expected {
                    let supplied = req
                        .headers()
                        .get(axum::http::header::AUTHORIZATION)
                        .and_then(|v| v.to_str().ok())
                        .and_then(|v| v.strip_prefix("Bearer "))
                        .unwrap_or("");
                    if supplied != expected {
                        return axum::http::StatusCode::UNAUTHORIZED.into_response();
                    }
                }
                next.run(req).await
            }
        },
    );
    let protected = axum::Router::new()
        .route("/mcp", axum::routing::any_service(service))
        .layer(auth);
    // `/health` намеренно без Bearer-токена: удобно для проверки, что порт слушается.
    let app = axum::Router::new()
        .merge(protected)
        .route("/health", axum::routing::get(health));
    let addr = format!(
        "{}:{}",
        state.config.mcp.http_host, state.config.mcp.http_port
    );
    tracing::info!(
        "ABF MCP HTTP transport listening on http://{}/mcp (health: /health)",
        addr
    );
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}

async fn health() -> axum::Json<serde_json::Value> {
    axum::Json(serde_json::json!({
        "status": "ok",
        "name": "abf-mcp",
        "version": env!("CARGO_PKG_VERSION"),
    }))
}
