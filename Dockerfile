# syntax=docker/dockerfile:1

FROM --platform=$BUILDPLATFORM node:24-alpine AS web-builder
ENV PNPM_HOME="/pnpm"
ENV PATH="$PNPM_HOME:$PATH"
RUN npm install -g pnpm@11 && pnpm config set store-dir /pnpm/store
WORKDIR /web
COPY web/package.json web/pnpm-lock.yaml web/pnpm-workspace.yaml web/.npmrc ./
RUN --mount=type=cache,id=pnpm-store,target=/pnpm/store \
    pnpm install --frozen-lockfile
COPY web ./
RUN pnpm build

FROM lukemathwalker/cargo-chef:latest-rust-1.100.1-alpine AS chef
RUN apk add --no-cache musl-dev gcc g++ make cmake perl
WORKDIR /app

FROM chef AS planner
COPY Cargo.toml Cargo.lock ./
COPY .cargo ./.cargo
COPY crates ./crates
COPY src ./src
RUN cargo chef prepare --recipe-path recipe.json

FROM chef AS builder
COPY --from=planner /app/recipe.json recipe.json
RUN --mount=type=cache,id=cargo-registry,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=cargo-git,target=/usr/local/cargo/git,sharing=locked \
    cargo chef cook --release --recipe-path recipe.json

COPY Cargo.toml Cargo.lock ./
COPY .cargo ./.cargo
COPY crates ./crates
COPY src ./src
COPY --from=web-builder /web/dist /app/web/dist
RUN --mount=type=cache,id=cargo-registry,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=cargo-git,target=/usr/local/cargo/git,sharing=locked \
    cargo build --release --bin bigbrother

FROM alpine:3.20
WORKDIR /app

# 安装运行时必要的库（HTTPS 证书与时区数据）
RUN apk add --no-cache ca-certificates tzdata

# 创建非 root 用户（出于安全考虑）
RUN addgroup -g 1001 appuser && \
    adduser -D -u 1001 -G appuser appuser
RUN mkdir -p /app/data && chown -R appuser:appuser /app

# 从编译阶段拷贝二进制文件
COPY --from=builder --chown=appuser:appuser /app/target/release/bigbrother ./

USER appuser

# 数据卷挂载
VOLUME ["/app/data"]

# 运行命令
CMD ["/app/bigbrother", "server"]
