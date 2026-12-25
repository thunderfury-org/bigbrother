use std::sync::Arc;

use bigbrother_domain::drive::{DriveCapabilities, DriveProviderKind};

use super::LibraryGatewayHandle;

// Fields and `get_drive` are consumed by downstream multi-drive routing/sync (#217-#220).
#[allow(dead_code)]
#[derive(Clone)]
pub struct RegisteredDrive {
    pub drive_id: String,
    pub name: String,
    pub provider: DriveProviderKind,
    pub priority: i32,
    pub remote_path: String,
    pub capabilities: DriveCapabilities,
    pub gateway: LibraryGatewayHandle,
}

pub trait DriveRegistry: Send + Sync {
    fn list_enabled_drives(&self) -> Vec<RegisteredDrive>;
    fn get_drive(&self, drive_id: &str) -> Option<RegisteredDrive>;
    // Interim ADR-0006 (#216): consumed by #218/#219 primary-drive workflows.
    #[allow(dead_code)]
    fn get_primary_drive(&self) -> Option<RegisteredDrive> {
        self.list_enabled_drives().into_iter().next()
    }
}

pub type DriveRegistryHandle = Arc<dyn DriveRegistry>;
