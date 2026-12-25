use clap::Parser;

pub mod cli;
pub mod runtime;

pub use runtime::{
    EndpointOverrides, ServerRuntimeOptions, connect_db, run_auth_pan115_with_endpoints,
    run_auth_quark_with_endpoints, run_with_shutdown, run_with_shutdown_with_options,
};

pub async fn run() -> bigbrother_domain::error::AppResult<()> {
    bigbrother_clients::install_rustls_ring_provider();
    let cli = cli::Cli::parse();
    cli::run(cli).await
}
