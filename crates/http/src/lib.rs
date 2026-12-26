use std::future::Future;

use axum::Router;
use trace_id::TraceIdLayer;
use tracing::info;

use bigbrother_domain::error::AppResult;

pub mod community;
pub mod config;
pub mod console;
pub mod console_assets;
pub mod drive_auth;
pub mod emby_proxy;
pub mod emby_webhook;
pub mod integration_check;
pub mod library;
pub mod library_workbench;
pub mod log;
pub mod media;
pub mod media_dirs;
pub mod share;
pub mod subscription;

#[cfg(test)]
pub(crate) mod test_support;

pub async fn run(
    name: &'static str,
    addr: String,
    app: Router,
    mut shutdown_rx: tokio::sync::watch::Receiver<bool>,
    os_shutdown: impl Future<Output = ()> + Send + 'static,
) -> AppResult<()> {
    info!("Starting {name} at {}", addr);

    let app = app
        .layer(log::LogLayer)
        .layer(TraceIdLayer::new_high_performance());

    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            tokio::select! {
                _ = os_shutdown => {}
                _ = shutdown_rx.wait_for(|&s| s) => {
                    info!("Shutdown signal received for {name}...");
                }
            }
        })
        .await?;
    info!("{name} has shutdown gracefully.");
    Ok(())
}
