use clap::Parser;

mod application;
mod infrastructure;
mod interface;
mod migration;
mod util;

pub async fn run() -> bigbrother_domain::error::AppResult<()> {
    let cli = interface::cli::Cli::parse();
    interface::cli::run(cli).await
}
