use clap::Parser;

mod application;
mod domain;
pub mod error;
mod infrastructure;
mod interface;
mod migration;
mod util;

pub async fn run() -> error::AppResult<()> {
    let cli = interface::cli::Cli::parse();
    interface::cli::run(cli).await
}
