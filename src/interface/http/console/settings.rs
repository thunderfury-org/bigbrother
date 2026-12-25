use std::sync::Arc;

use axum::Router;

use crate::{
    application::{
        drive_auth::DriveAuthorizationService, integration_check::IntegrationCheckService,
    },
    interface::{
        config_coordinator::ConfigCoordinator,
        http::{
            config::{self, ConfigState},
            drive_auth::{self, DriveAuthState},
            integration_check::{self, IntegrationCheckState},
        },
    },
};

pub(crate) struct SettingsDeps {
    pub(crate) config_coordinator: Option<Arc<ConfigCoordinator>>,
    pub(crate) drive_auth: Option<DriveAuthorizationService>,
    pub(crate) integration_check: Option<IntegrationCheckService>,
}

pub(crate) fn router(deps: SettingsDeps) -> Router {
    let config_router = config::router(ConfigState {
        config_coordinator: deps.config_coordinator,
    });
    let drive_auth_router = drive_auth::router(DriveAuthState {
        drive_auth: deps.drive_auth,
    });
    let integration_check_router = integration_check::router(IntegrationCheckState {
        integration_check: deps.integration_check,
    });

    Router::new()
        .merge(config_router)
        .merge(drive_auth_router)
        .merge(integration_check_router)
}
