use sea_orm_migration::{prelude::*, schema::*};

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(DriveSyncState::Table)
                    .if_not_exists()
                    .col(pk_auto(DriveSyncState::Id))
                    .col(string(DriveSyncState::DriveId))
                    .col(string(DriveSyncState::Status))
                    .col(timestamp(DriveSyncState::StartedAt))
                    .col(timestamp(DriveSyncState::FinishedAt))
                    .col(text_null(DriveSyncState::Error))
                    .col(big_integer(DriveSyncState::ScannedFiles).default(0))
                    .col(big_integer(DriveSyncState::ScannedDirs).default(0))
                    .col(big_integer(DriveSyncState::UpsertedFiles).default(0))
                    .col(big_integer(DriveSyncState::PrunedFiles).default(0))
                    .col(integer(DriveSyncState::StrmCreated).default(0))
                    .col(integer(DriveSyncState::StrmModified).default(0))
                    .col(integer(DriveSyncState::StrmDeleted).default(0))
                    .col(integer(DriveSyncState::StrmUnchanged).default(0))
                    .col(integer(DriveSyncState::SkippedUnmatched).default(0))
                    .col(timestamp(DriveSyncState::CreatedAt))
                    .col(timestamp(DriveSyncState::UpdatedAt))
                    .index(
                        Index::create()
                            .unique()
                            .name("idx-drive-sync-state-drive-id")
                            .col(DriveSyncState::DriveId),
                    )
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(
                Table::drop()
                    .table(DriveSyncState::Table)
                    .if_exists()
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum DriveSyncState {
    Table,
    Id,
    DriveId,
    Status,
    StartedAt,
    FinishedAt,
    Error,
    ScannedFiles,
    ScannedDirs,
    UpsertedFiles,
    PrunedFiles,
    StrmCreated,
    StrmModified,
    StrmDeleted,
    StrmUnchanged,
    SkippedUnmatched,
    CreatedAt,
    UpdatedAt,
}
