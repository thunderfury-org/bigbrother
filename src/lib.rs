use clap::Parser;

mod interface;
mod util;

pub async fn run() -> bigbrother_domain::error::AppResult<()> {
    let cli = interface::cli::Cli::parse();
    interface::cli::run(cli).await
}
