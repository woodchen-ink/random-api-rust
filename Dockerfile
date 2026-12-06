# syntax=docker/dockerfile:1.7

# ---- 前端: React Router 预渲染产物 ----
FROM node:26-bookworm-slim AS web
WORKDIR /app/web
COPY web/package.json web/package-lock.json ./
RUN --mount=type=cache,target=/root/.npm npm ci
COPY web/ ./
RUN npm run build

# ---- 后端: Rust (glibc 动态链接, 运行阶段用 distroless/cc) ----
FROM rust:1.100-bookworm AS server
WORKDIR /app
COPY rust-toolchain.toml ./
COPY server/ ./server/
WORKDIR /app/server
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/app/server/target \
    cargo build --release --locked && cp target/release/random-api /usr/local/bin/random-api

# ---- 运行 ----
# 时区数据由 chrono-tz 编进二进制, 运行镜像无需 tzdata; TLS 走系统根证书 (distroless/cc 自带 /etc/ssl/certs)
FROM gcr.io/distroless/cc-debian12
# 与 Go 版保持一致: 工作目录 /root, 数据在 /root/data (data.db / stats.json), 端口 5003
WORKDIR /root
COPY --from=server /usr/local/bin/random-api ./random-api
COPY --from=web /app/web/build/client ./web/build/client
ENV TZ=Asia/Shanghai
EXPOSE 5003
ENTRYPOINT ["./random-api"]
