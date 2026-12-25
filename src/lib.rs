use clap::Parser;

pub mod cli;
pub mod runtime;

pub async fn run() -> bigbrother_domain::error::AppResult<()> {
    let cli = cli::Cli::parse();
    cli::run(cli).await
}
