use super::{AuthCommands, Cli, Commands, ShareCommands, TelegramExportCommands};
use crate::runtime::context::CliContext;
use clap::CommandFactory;
use clap::Parser;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

static TEMP_DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempCliDataDir {
    path: PathBuf,
}

impl TempCliDataDir {
    fn new() -> Self {
        let counter = TEMP_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("bigbrother-cli-{}-{counter}", std::process::id()));
        fs::create_dir_all(path.join("config")).unwrap();
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn write_config(&self, config: &str) {
        fs::write(self.path.join("config/config.yaml"), config).unwrap();
    }
}

impl Drop for TempCliDataDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[test]
fn verify_cli() {
    Cli::command().debug_assert()
}

#[test]
fn parses_sync_command_with_optional_drive() {
    let all = Cli::parse_from(["bigbrother", "sync", "--data-dir", "./data"]);
    match all.command {
        Commands::Sync(args) => {
            assert_eq!(args.data_dir.data_dir, "./data");
            assert_eq!(args.drive, None);
        }
        _ => panic!("expected sync command"),
    }

    let targeted = Cli::parse_from([
        "bigbrother",
        "sync",
        "-D",
        "./custom",
        "--drive",
        "pan123-main",
    ]);
    match targeted.command {
        Commands::Sync(args) => {
            assert_eq!(args.data_dir.data_dir, "./custom");
            assert_eq!(args.drive.as_deref(), Some("pan123-main"));
        }
        _ => panic!("expected sync command"),
    }
}

#[test]
fn parses_share_import_command() {
    let cli = Cli::parse_from([
        "bigbrother",
        "share",
        "import",
        "--verbose",
        "--data-dir",
        "./data",
        "https://www.123pan.com/s/test?pwd=pass",
    ]);

    match cli.command {
        Commands::Share(args) => match args.command {
            ShareCommands::Import(args) => {
                assert_eq!(args.data_dir.data_dir, "./data");
                assert!(args.verbose);
                assert_eq!(args.url, "https://www.123pan.com/s/test?pwd=pass");
            }
            _ => panic!("expected share import command"),
        },
        _ => panic!("expected share command"),
    }
}

#[test]
fn parses_share_import_description() {
    let cli = Cli::parse_from([
        "bigbrother",
        "share",
        "import",
        "--description",
        "from cli",
        "--data-dir",
        "./data",
        "https://www.123pan.com/s/test?pwd=pass",
    ]);

    match cli.command {
        Commands::Share(args) => match args.command {
            ShareCommands::Import(args) => {
                assert_eq!(args.description.as_deref(), Some("from cli"));
            }
            _ => panic!("expected share import command"),
        },
        _ => panic!("expected share command"),
    }
}

#[test]
fn parses_share_list_command() {
    let cli = Cli::parse_from([
        "bigbrother",
        "share",
        "list",
        "--data-dir",
        "./data",
        "https://115.com/s/test?rc=pass",
    ]);

    match cli.command {
        Commands::Share(args) => match args.command {
            ShareCommands::List(args) => {
                assert_eq!(args.data_dir.data_dir, "./data");
                assert_eq!(args.url, "https://115.com/s/test?rc=pass");
            }
            _ => panic!("expected share list command"),
        },
        _ => panic!("expected share command"),
    }
}

#[test]
fn parses_share_parse_command() {
    let cli = Cli::parse_from([
        "bigbrother",
        "share",
        "parse",
        "--description",
        "test desc",
        "--data-dir",
        "./data",
        "https://115.com/s/test?rc=pass",
    ]);

    match cli.command {
        Commands::Share(args) => match args.command {
            ShareCommands::Parse(args) => {
                assert_eq!(args.data_dir.data_dir, "./data");
                assert_eq!(args.description.as_deref(), Some("test desc"));
                assert_eq!(args.url, "https://115.com/s/test?rc=pass");
            }
            _ => panic!("expected share parse command"),
        },
        _ => panic!("expected share command"),
    }
}

#[test]
fn parses_search_files_command() {
    let cli = Cli::parse_from([
        "bigbrother",
        "search-files",
        "--limit",
        "50",
        "--data-dir",
        "./data",
        "movie",
    ]);

    match cli.command {
        Commands::SearchFiles(args) => {
            assert_eq!(args.keyword, "movie");
            assert_eq!(args.limit, 50);
        }
        _ => panic!("expected search-files command"),
    }
}

#[test]
fn parses_telegram_export_index_command() {
    let cli = Cli::parse_from([
        "bigbrother",
        "telegram-export",
        "index",
        "--data-dir",
        "./data",
        "--input",
        "/tmp/result.json",
        "--verbose",
        "--delay-ms",
        "250",
        "--retry-all",
    ]);

    match cli.command {
        Commands::TelegramExport(args) => match args.command {
            TelegramExportCommands::Index(args) => {
                assert_eq!(args.data_dir.data_dir, "./data");
                assert_eq!(args.input, "/tmp/result.json");
                assert!(args.verbose);
                assert_eq!(args.delay_ms, 250);
                assert!(args.retry_all);
            }
        },
        _ => panic!("expected telegram-export command"),
    }
}

#[test]
fn telegram_export_index_uses_default_delay_ms() {
    let cli = Cli::parse_from([
        "bigbrother",
        "telegram-export",
        "index",
        "--data-dir",
        "./data",
        "--input",
        "/tmp/result.json",
    ]);

    match cli.command {
        Commands::TelegramExport(args) => match args.command {
            TelegramExportCommands::Index(args) => {
                assert_eq!(args.delay_ms, 300);
                assert!(!args.retry_all);
                assert!(!args.verbose);
            }
        },
        _ => panic!("expected telegram-export command"),
    }
}

#[tokio::test]
async fn cli_context_initializes_and_reuses_db_connection() {
    let data_dir = TempCliDataDir::new();
    let ctx = CliContext::new(data_dir.path().to_str().unwrap()).unwrap();

    let first = ctx.db().await.unwrap().clone();
    let second = ctx.db().await.unwrap().clone();

    assert!(std::path::Path::new(&format!("{}/db/data.db", data_dir.path().display())).exists());
    assert_eq!(format!("{first:?}"), format!("{second:?}"));
}

#[tokio::test]
async fn cli_context_passes_pan115_request_interval_to_client() {
    let data_dir = TempCliDataDir::new();
    data_dir.write_config(
        r#"
sources:
  parsers:
    pan115:
      request_interval_ms: 900
"#,
    );

    let ctx = CliContext::new(data_dir.path().to_str().unwrap()).unwrap();

    assert_eq!(ctx.pan115().min_request_interval().await.as_millis(), 900);
}

#[tokio::test]
async fn cli_context_loads_legacy_config_with_pan189_section() {
    let data_dir = TempCliDataDir::new();
    data_dir.write_config(
        r#"
pan189:
  username: "legacy@189.cn"
  password: "legacy-password"
sources:
  parsers:
    pan115:
      request_interval_ms: 1200
"#,
    );

    let ctx = CliContext::new(data_dir.path().to_str().unwrap()).unwrap();
    assert_eq!(ctx.pan115().min_request_interval().await.as_millis(), 1200);
}

#[test]
fn parses_auth_pan123_command() {
    let cli = Cli::parse_from([
        "bigbrother",
        "auth",
        "pan123",
        "--data-dir",
        "./custom-data",
        "--drive",
        "pan123-main",
        "--force",
    ]);

    match cli.command {
        Commands::Auth(args) => match args.command {
            AuthCommands::Pan123(args) => {
                assert_eq!(args.data_dir.data_dir, "./custom-data");
                assert_eq!(args.drive.as_deref(), Some("pan123-main"));
                assert!(args.force);
            }
            AuthCommands::Pan115(_) | AuthCommands::Quark(_) => {
                panic!("expected pan123 subcommand")
            }
        },
        _ => panic!("expected auth pan123 command"),
    }
}

#[test]
fn parses_auth_pan115_command() {
    let cli = Cli::parse_from([
        "bigbrother",
        "auth",
        "pan115",
        "--data-dir",
        "./custom-data",
        "--drive",
        "pan115-main",
        "--openapi-only",
    ]);

    match cli.command {
        Commands::Auth(args) => match args.command {
            AuthCommands::Pan115(args) => {
                assert_eq!(args.data_dir.data_dir, "./custom-data");
                assert_eq!(args.drive.as_deref(), Some("pan115-main"));
                assert!(args.openapi_only);
            }
            AuthCommands::Pan123(_) | AuthCommands::Quark(_) => {
                panic!("expected pan115 subcommand")
            }
        },
        _ => panic!("expected auth pan115 command"),
    }
}

#[test]
fn parses_auth_quark_command() {
    let cli = Cli::parse_from([
        "bigbrother",
        "auth",
        "quark",
        "--data-dir",
        "./custom-data",
        "--drive",
        "quark-main",
    ]);

    match cli.command {
        Commands::Auth(args) => match args.command {
            AuthCommands::Quark(args) => {
                assert_eq!(args.data_dir.data_dir, "./custom-data");
                assert_eq!(args.drive.as_deref(), Some("quark-main"));
            }
            AuthCommands::Pan123(_) | AuthCommands::Pan115(_) => {
                panic!("expected quark subcommand")
            }
        },
        _ => panic!("expected auth quark command"),
    }
}

#[test]
fn render_terminal_qr_generates_unicode_blocks() {
    let rendered = super::handler::render_terminal_qr("https://115.com/qr/test").unwrap();
    assert!(!rendered.trim().is_empty());
    assert!(rendered.lines().count() >= 10);
}
