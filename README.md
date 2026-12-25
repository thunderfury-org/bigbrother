# BigBrother

BigBrother 是一个使用 Rust 编写的自托管媒体库管理服务，用于将云盘分享资源导入多网盘媒体库，并将远程媒体库同步为本地 `.strm` 与字幕文件供播放器播放。整体以**单二进制、单 Docker 镜像、内嵌 Web 控制台、本地 SQLite** 的方式交付。

## 主要功能

- **多网盘媒体库**：支持 123 云盘（`pan123`）、115 网盘（`pan115`）与夸克网盘（`quark`）的多实例管理、优先级路由、秒传/转存去重与媒体库同步
- **多种导入来源**：支持从 Telegram 私聊/频道消息、Web 控制台、CLI 导入分享链接、`fslink` 与 `.json` 文件（最大 10 MB），并支持 Pan1 分享社区（`sources.sites`）检索与回复
- **订阅门控与重扫**：频道消息按订阅规则过滤导入，支持基于文件索引的订阅重扫
- **媒体解析与元数据**：正则与语言识别解析媒体名，结合 TMDB 查询元数据；可选接入 OpenAI 兼容 LLM 提取疑难标题
- **本地 STRM 播放与 Emby 联动**：提供 HTTP 302 直链重定向服务（默认 `:3100`）、可选 Emby 代理（默认 `:8097`）及本地变更通知
- **多渠道通知**：支持 Telegram 与 `ntfy` 渠道异步投递，配置变更支持热重载
- **内嵌 Web 控制台**：基于 Svelte 5，默认监听 `0.0.0.0:3200`，覆盖导入记录、文件索引、媒体库、订阅与 5 个设置标签页

## 环境要求

- Rust 工具链与 Cargo（workspace `edition = 2024`）
- Node.js 与 `pnpm`（构建与检查 `web/` 控制台时需要）
- 可写的数据目录，用于存放配置、SQLite 数据库、缓存与日志
- 按需准备：网盘账号/授权凭据、TMDB API Key、Telegram Bot Token / User ID、`ntfy` 地址等

## 配置说明

运行时配置位于 `<data-dir>/config/config.yaml`。如果文件不存在，服务会使用默认配置启动（Web 控制台默认启用，端口 `3200`）；相关业务功能需填入对应配置后可用。

可将仓库中的 [`config/config.yaml`](config/config.yaml) 复制到 `./data/config/config.yaml`（或通过 `--data-dir` / `-D` 指定目录），配置分为 6 个功能区块：

1. `drives`：多网盘实例（`pan123` / `pan115` / `quark`）、优先级与远端目录
2. `sources`：Telegram 入站来源、Pan1 社区站点与 `pan115` 解析限流
3. `notifications`：多渠道异步通知（Telegram / `ntfy`）
4. `metadata`：TMDB API Key 与可选 OpenAI 兼容 LLM 配置
5. `media`：本地 STRM 根目录、播放重定向服务（默认 `3100`）、Emby 通知与代理（默认 `8097`）
6. `console`：Web 控制台监听开关与地址（默认 `0.0.0.0:3200`，为防自锁在 Web 中只读，修改需编辑文件并重启）

## 启动与常用命令

启动服务：

```bash
cargo run -- server --data-dir ./data
```

启动时会自动：

- 在 `<data-dir>/db/data.db` 创建 SQLite 数据库并执行待应用的 SeaORM 迁移
- 启动事件总线、缓存清理与后台任务
- 启动播放重定向 HTTP 服务（默认 `0.0.0.0:3100`）
- 启动 Web 控制台（`console.enable` 为 `true` 时，默认 `0.0.0.0:3200`）
- 按配置启用 Telegram 轮询、Emby 代理与变更通知

其他 CLI 子命令（`--help` 查看完整参数）：

```bash
cargo run -- sync --data-dir ./data [--drive <id>]
cargo run -- share <list|import|parse> --data-dir ./data ...
cargo run -- search-files --data-dir ./data ...
cargo run -- telegram-export index --data-dir ./data ...
cargo run -- auth <pan123|pan115|quark> --data-dir ./data [--drive <id>]
```

## Telegram Bot 用法

配置 `sources.telegram` 后，Bot 会处理来自 `user_id` 的私聊消息，并按订阅规则监听频道消息。支持输入：

- `pan123`、`pan115`、`quark` 分享链接
- `fslink` 文本行
- 最大 10 MB 的 `.json` 文档

## STRM 重定向播放流程

同步媒体库后，远端网盘文件会写入本地 SQLite 媒体索引并在 `media.local_path` 下生成 `.strm` 文件（及字幕），指向本地重定向服务：

```text
http://<advertise-base-url>/<strm-path-prefix>/<remote/path>?file_id=<id>
```

播放器请求该 URL 时，BigBrother 按数据库绑定的网盘实例解析实时下载链接，缓存结果并返回 HTTP 302 重定向。

## 项目结构

采用根包 Cargo Workspace（`bigbrother` + `crates/` 下 8 个内部库 crate）：

- `crates/domain`：错误类型（`AppError`/`AppResult`）、领域模型、分享链接/`fslink` 解析、`ntfy` 校验
- `crates/clients`：第三方协议客户端（零内部 crate 依赖）
- `crates/config`：`AppConfig` 与 `ConfigCoordinator`
- `crates/application`：按业务能力组织的应用用例与 `ports/`
- `crates/infra`：SeaORM 迁移、SQLite 仓储、缓存、`EventBus` 与端口适配器（唯一依赖 `sea-orm`）
- `crates/web-assets`：通过 `rust-embed` 内嵌 `web/dist`
- `crates/http`：Web 控制台子路由、媒体 302 服务与 Emby 代理（零 `infra`/`sea-orm`/`teloxide`）
- `crates/telegram`：Telegram 入站轮询、文档暂存与交互命令（零 `infra`/`sea-orm`/`axum`）
- `src/`：薄 CLI 入口（`src/cli/`）与组合根（`src/runtime/`）
- `tests/e2e/`：单一全栈 E2E 集成测试二进制（`tests/e2e/main.rs`）
- `web/`：Svelte 5 控制台前端

## 开发与校验

```bash
make build          # 构建 web/dist 与 debug 二进制
make build-release  # 构建 web/dist 与 release 二进制
make fmt            # 格式化 Rust 代码
make lint           # fmt + clippy(--workspace) + check_arch.sh + web pnpm check
make test           # cargo test --workspace + web pnpm test
```

常用定向测试与检查：

```bash
cargo check --bin bigbrother
cargo test --workspace --lib
cargo test --test e2e
cargo test -p <crate> <filter>
```

辅助脚本：

- [`tools/generate_entity.sh`](tools/generate_entity.sh)：重新生成 SeaORM 实体（输出至 `crates/infra/src/entity/model`）
- [`tools/check_arch.sh`](tools/check_arch.sh)：检查内联测试模块 300 行上限与空 `LEGACY_INLINE_TEST_ALLOWLIST`

## 发布

详见 [`docs/agents/release.md`](docs/agents/release.md)。

## 许可证

MIT
