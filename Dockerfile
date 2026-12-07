# syntax=docker/dockerfile:1
# Build context must contain both `rabf/` and `abf-mcp/`:
#   docker build -f abf-mcp/Dockerfile -t abf-mcp .
# (from the parent directory of abf-mcp and rabf).

FROM rust:1.100-bookworm AS builder
WORKDIR /src
COPY rabf ./rabf
COPY abf-mcp/Cargo.toml abf-mcp/Cargo.lock ./abf-mcp/
COPY abf-mcp/src ./abf-mcp/src
COPY abf-mcp/config.example.toml ./abf-mcp/
WORKDIR /src/abf-mcp
RUN cargo build --release --locked

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/*

RUN useradd --system --user-group --create-home --home-dir /var/lib/abf-mcp \
        --shell /usr/sbin/nologin abf-mcp \
    && mkdir -p /etc/abf-mcp /etc/abf /var/lib/abf-mcp /tmp/abf_cache \
    && chown -R abf-mcp:abf-mcp /var/lib/abf-mcp /tmp/abf_cache

COPY --from=builder /src/abf-mcp/target/release/abf-mcp /usr/local/bin/abf-mcp
COPY abf-mcp/config.example.toml /etc/abf-mcp/config.example.toml

ENV ABF_MCP_CONFIG=/etc/abf-mcp/config.toml
ENV HOME=/var/lib/abf-mcp
WORKDIR /var/lib/abf-mcp
EXPOSE 8223

HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
    CMD curl -fsS http://127.0.0.1:8223/health || exit 1

USER abf-mcp
ENTRYPOINT ["/usr/local/bin/abf-mcp"]
CMD ["/etc/abf-mcp/config.toml"]
