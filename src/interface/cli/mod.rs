pub(crate) mod config;
mod context;
mod handler;
mod logger;
pub(crate) mod server;
mod telegram_export;

use bigbrother_infra::DatabaseConnection;

use bigbrother_domain::error::AppResult;
use clap::{Args, Parser, Subcommand};

#[derive(Parser)]
#[command(version, about, long_about = None)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Subcommand)]
pub enum Commands {
    Server(DataDirArgs),
    /// 同步媒体库文件（远程网盘 -> 本地 DB -> .strm/字幕）
    Sync(SyncArgs),
    Share(ShareArgs),
    SearchFiles(SearchFilesArgs),
    TelegramExport(TelegramExportArgs),
    /// 网盘授权与认证测试
    Auth(AuthArgs),
}

#[derive(Args)]
pub struct SyncArgs {
    #[command(flatten)]
    pub data_dir: DataDirArgs,
    /// 指定单个启用网盘 ID（省略时同步所有已启用网盘）
    #[arg(long)]
    pub drive: Option<String>,
}

#[derive(Args)]
pub struct AuthArgs {
    #[command(subcommand)]
    pub command: AuthCommands,
}

#[derive(Subcommand)]
pub enum AuthCommands {
    /// 测试 123 云盘（pan123）认证并获取/刷新 Token
    Pan123(Pan123AuthArgs),
    /// 通过 115 App 扫码完成 115 网盘（pan115）授权并验证连接
    Pan115(Pan115AuthArgs),
    /// 通过夸克 App 扫码完成夸克网盘（quark）TV OpenAPI 授权并验证连接
    Quark(QuarkAuthArgs),
}

#[derive(Args)]
pub struct Pan123AuthArgs {
    #[command(flatten)]
    pub data_dir: DataDirArgs,
    /// 指定目标 pan123 网盘 ID（存在多个 pan123 网盘时必填）
    #[arg(long)]
    pub drive: Option<String>,
    /// 强制清除本地缓存并重新发起授权
    #[arg(short, long)]
    pub force: bool,
}

#[derive(Args)]
pub struct Pan115AuthArgs {
    #[command(flatten)]
    pub data_dir: DataDirArgs,
    /// 指定目标 pan115 网盘 ID（存在多个 pan115 网盘时必填）
    #[arg(long)]
    pub drive: Option<String>,
    /// 仅授权 OpenAPI Token（不保存网页 Cookie；不用于 115 分享转存）
    #[arg(long)]
    pub openapi_only: bool,
}

#[derive(Args)]
pub struct QuarkAuthArgs {
    #[command(flatten)]
    pub data_dir: DataDirArgs,
    /// 指定目标 quark 网盘 ID（存在多个 quark 网盘时必填）
    #[arg(long)]
    pub drive: Option<String>,
}

#[derive(Args)]
pub struct ShareArgs {
    #[command(subcommand)]
    pub command: ShareCommands,
}

#[derive(Args)]
pub struct TelegramExportArgs {
    #[command(subcommand)]
    pub command: TelegramExportCommands,
}

#[derive(Subcommand)]
pub enum ShareCommands {
    /// 列出分享链接中的文件
    List(ShareListArgs),
    /// 导入分享链接中的媒体文件
    Import(ImportShareUrlArgs),
    /// 解析分享链接中的文件名并查询 TMDB 信息
    Parse(ParseArgs),
}

#[derive(Subcommand)]
pub enum TelegramExportCommands {
    /// 从 Telegram Desktop 导出文件建立文件索引
    Index(TelegramExportIndexArgs),
}

#[derive(Args)]
pub struct DataDirArgs {
    /// data directory
    #[arg(short = 'D', long, default_value_t = String::from("./data"))]
    pub data_dir: String,
}

#[derive(Args)]
pub struct ImportShareUrlArgs {
    #[command(flatten)]
    pub data_dir: DataDirArgs,
    #[arg(short, long)]
    pub verbose: bool,
    #[arg(short = 'd', long)]
    pub description: Option<String>,
    pub url: String,
}

#[derive(Args)]
pub struct ShareListArgs {
    #[command(flatten)]
    pub data_dir: DataDirArgs,
    pub url: String,
}

#[derive(Args)]
pub struct ParseArgs {
    #[command(flatten)]
    pub data_dir: DataDirArgs,
    #[arg(short = 'd', long)]
    pub description: Option<String>,
    pub url: String,
}

#[derive(Args)]
pub struct SearchFilesArgs {
    #[command(flatten)]
    pub data_dir: DataDirArgs,
    #[arg(short, long, default_value_t = 20)]
    pub limit: u64,
    pub keyword: String,
}

#[derive(Args)]
pub struct TelegramExportIndexArgs {
    #[command(flatten)]
    pub data_dir: DataDirArgs,
    #[arg(short, long)]
    pub input: String,
    #[arg(short, long)]
    pub verbose: bool,
    #[arg(long, default_value_t = 300)]
    pub delay_ms: u64,
    #[arg(long)]
    pub retry_all: bool,
}

pub async fn run(cli: Cli) -> AppResult<()> {
    match cli.command {
        Commands::Server(args) => server::run(&args.data_dir).await,
        Commands::Sync(args) => {
            handler::run_sync(args.data_dir.data_dir.as_str(), args.drive.as_deref()).await
        }
        Commands::Share(args) => match args.command {
            ShareCommands::List(args) => {
                handler::run_share_list(args.data_dir.data_dir.as_str(), &args.url).await
            }
            ShareCommands::Import(args) => {
                handler::run_import_share_url(
                    args.data_dir.data_dir.as_str(),
                    &args.url,
                    args.verbose,
                    args.description,
                )
                .await
            }
            ShareCommands::Parse(args) => {
                handler::run_share_parse(
                    args.data_dir.data_dir.as_str(),
                    &args.url,
                    args.description,
                )
                .await
            }
        },
        Commands::SearchFiles(args) => {
            handler::run_search_files(args.data_dir.data_dir.as_str(), &args.keyword, args.limit)
                .await
        }
        Commands::TelegramExport(args) => match args.command {
            TelegramExportCommands::Index(args) => {
                handler::run_telegram_export_index(
                    args.data_dir.data_dir.as_str(),
                    args.input.as_str(),
                    args.verbose,
                    args.delay_ms,
                    args.retry_all,
                )
                .await
            }
        },
        Commands::Auth(args) => match args.command {
            AuthCommands::Pan123(args) => {
                handler::run_auth_pan123(
                    args.data_dir.data_dir.as_str(),
                    args.drive.as_deref(),
                    args.force,
                )
                .await
            }
            AuthCommands::Pan115(args) => {
                handler::run_auth_pan115(
                    args.data_dir.data_dir.as_str(),
                    args.drive.as_deref(),
                    args.openapi_only,
                )
                .await
            }
            AuthCommands::Quark(args) => {
                handler::run_auth_quark(args.data_dir.data_dir.as_str(), args.drive.as_deref())
                    .await
            }
        },
    }
}

async fn connect_db(db_dir: &str) -> AppResult<DatabaseConnection> {
    if !std::fs::exists(db_dir)? {
        std::fs::create_dir_all(db_dir)?;
    }
    let db_path = std::path::Path::new(db_dir).join("data.db");
    bigbrother_infra::db::connect_sqlite_file(&db_path).await
}

#[cfg(test)]
#[path = "cli_tests.rs"]
mod tests;
