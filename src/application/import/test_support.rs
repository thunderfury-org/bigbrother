use std::sync::Arc;

use crate::{
    application::ports::{
        DriveRegistry, LibraryGateway, RegisteredDrive,
        media_library::test_support::InMemoryMediaLibraryRepo,
    },
    domain::drive::DriveProviderKind,
};

pub(super) type InMemoryMediaLibraryRepository = InMemoryMediaLibraryRepo;

pub(super) struct SingleDriveRegistry {
    drive: RegisteredDrive,
}

impl SingleDriveRegistry {
    pub(super) fn pan123(
        drive_id: &str,
        remote_path: &str,
        gateway: impl LibraryGateway + 'static,
    ) -> Self {
        Self {
            drive: RegisteredDrive {
                drive_id: drive_id.to_owned(),
                name: drive_id.to_owned(),
                provider: DriveProviderKind::Pan123,
                priority: 100,
                remote_path: remote_path.to_owned(),
                capabilities: DriveProviderKind::Pan123.capabilities(),
                gateway: Arc::new(gateway),
            },
        }
    }
}

impl DriveRegistry for SingleDriveRegistry {
    fn list_enabled_drives(&self) -> Vec<RegisteredDrive> {
        vec![self.drive.clone()]
    }

    fn get_drive(&self, drive_id: &str) -> Option<RegisteredDrive> {
        (self.drive.drive_id == drive_id).then(|| self.drive.clone())
    }
}
