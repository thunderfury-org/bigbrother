use sea_orm_migration::{prelude::*, schema::*};

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(MediaItem::Table)
                    .if_not_exists()
                    .col(pk_auto(MediaItem::Id))
                    .col(string(MediaItem::MediaType))
                    .col(integer(MediaItem::TmdbId))
                    .col(text(MediaItem::Title))
                    .col(text_null(MediaItem::OriginalTitle))
                    .col(string_null(MediaItem::Year))
                    .col(string_null(MediaItem::Category))
                    .col(string_null(MediaItem::Subcategory))
                    .col(text(MediaItem::LibraryDirRelPath))
                    .col(timestamp(MediaItem::CreatedAt))
                    .col(timestamp(MediaItem::UpdatedAt))
                    .index(
                        Index::create()
                            .unique()
                            .name("idx-media-item-type-tmdb")
                            .col(MediaItem::MediaType)
                            .col(MediaItem::TmdbId),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .if_not_exists()
                    .name("idx-media-item-rel-path")
                    .table(MediaItem::Table)
                    .col(MediaItem::LibraryDirRelPath)
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(MediaSeason::Table)
                    .if_not_exists()
                    .col(pk_auto(MediaSeason::Id))
                    .col(big_integer(MediaSeason::MediaItemId))
                    .col(integer(MediaSeason::SeasonNumber))
                    .col(text(MediaSeason::RelPath))
                    .col(timestamp(MediaSeason::CreatedAt))
                    .col(timestamp(MediaSeason::UpdatedAt))
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk-media-season-item")
                            .from(MediaSeason::Table, MediaSeason::MediaItemId)
                            .to(MediaItem::Table, MediaItem::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .index(
                        Index::create()
                            .unique()
                            .name("idx-media-season-item-num")
                            .col(MediaSeason::MediaItemId)
                            .col(MediaSeason::SeasonNumber),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(MediaEpisode::Table)
                    .if_not_exists()
                    .col(pk_auto(MediaEpisode::Id))
                    .col(big_integer(MediaEpisode::MediaItemId))
                    .col(big_integer(MediaEpisode::MediaSeasonId))
                    .col(integer(MediaEpisode::SeasonNumber))
                    .col(integer(MediaEpisode::EpisodeNumber))
                    .col(integer_null(MediaEpisode::SecondEpisodeNumber))
                    .col(timestamp(MediaEpisode::CreatedAt))
                    .col(timestamp(MediaEpisode::UpdatedAt))
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk-media-episode-item")
                            .from(MediaEpisode::Table, MediaEpisode::MediaItemId)
                            .to(MediaItem::Table, MediaItem::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk-media-episode-season")
                            .from(MediaEpisode::Table, MediaEpisode::MediaSeasonId)
                            .to(MediaSeason::Table, MediaSeason::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .index(
                        Index::create()
                            .unique()
                            .name("idx-media-episode-slot")
                            .col(MediaEpisode::MediaItemId)
                            .col(MediaEpisode::SeasonNumber)
                            .col(MediaEpisode::EpisodeNumber),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .if_not_exists()
                    .name("idx-media-episode-season")
                    .table(MediaEpisode::Table)
                    .col(MediaEpisode::MediaSeasonId)
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(DriveFile::Table)
                    .if_not_exists()
                    .col(pk_auto(DriveFile::Id))
                    .col(string(DriveFile::DriveId))
                    .col(string(DriveFile::RemoteFileId))
                    .col(string_null(DriveFile::ParentRemoteFileId))
                    .col(text(DriveFile::FileName))
                    .col(text(DriveFile::RemotePath))
                    .col(boolean(DriveFile::IsDir))
                    .col(big_integer(DriveFile::Size))
                    .col(string_null(DriveFile::HashType))
                    .col(string_null(DriveFile::HashValue))
                    .col(text_null(DriveFile::ProviderMetaJson))
                    .col(string(DriveFile::SyncState))
                    .col(big_integer_null(DriveFile::SyncGeneration))
                    .col(boolean(DriveFile::IsOrphaned).default(false))
                    .col(text_null(DriveFile::OrphanedReason))
                    .col(timestamp(DriveFile::CreatedAt))
                    .col(timestamp(DriveFile::UpdatedAt))
                    .index(
                        Index::create()
                            .unique()
                            .name("idx-drive-file-drive-remote-id")
                            .col(DriveFile::DriveId)
                            .col(DriveFile::RemoteFileId),
                    )
                    .to_owned(),
            )
            .await?;

        for (name, cols) in [
            (
                "idx-drive-file-drive-path",
                vec![DriveFile::DriveId, DriveFile::RemotePath],
            ),
            (
                "idx-drive-file-drive-parent",
                vec![DriveFile::DriveId, DriveFile::ParentRemoteFileId],
            ),
            (
                "idx-drive-file-orphaned",
                vec![DriveFile::DriveId, DriveFile::IsOrphaned],
            ),
        ] {
            let mut idx = Index::create();
            idx.if_not_exists().name(name).table(DriveFile::Table);
            for col in cols {
                idx.col(col);
            }
            manager.create_index(idx.to_owned()).await?;
        }

        manager
            .create_index(
                Index::create()
                    .if_not_exists()
                    .name("idx-drive-file-remote-id")
                    .table(DriveFile::Table)
                    .col(DriveFile::RemoteFileId)
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(LibraryFile::Table)
                    .if_not_exists()
                    .col(pk_auto(LibraryFile::Id))
                    .col(big_integer(LibraryFile::MediaItemId))
                    .col(big_integer_null(LibraryFile::MediaEpisodeId))
                    .col(string(LibraryFile::FileRole))
                    .col(string_null(LibraryFile::SubtitleLang))
                    .col(text(LibraryFile::LogicalRelPath))
                    .col(text(LibraryFile::FileName))
                    .col(string(LibraryFile::Extension))
                    .col(big_integer(LibraryFile::Size))
                    .col(string_null(LibraryFile::HashType))
                    .col(string_null(LibraryFile::HashValue))
                    .col(string_null(LibraryFile::Resolution))
                    .col(string_null(LibraryFile::Quality))
                    .col(string_null(LibraryFile::VideoCodec))
                    .col(string_null(LibraryFile::AudioCodec))
                    .col(string_null(LibraryFile::Hdr))
                    .col(string_null(LibraryFile::ReleaseGroup))
                    .col(big_integer(LibraryFile::ActiveDriveFileId))
                    .col(timestamp(LibraryFile::CreatedAt))
                    .col(timestamp(LibraryFile::UpdatedAt))
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk-library-file-media-item")
                            .from(LibraryFile::Table, LibraryFile::MediaItemId)
                            .to(MediaItem::Table, MediaItem::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk-library-file-media-episode")
                            .from(LibraryFile::Table, LibraryFile::MediaEpisodeId)
                            .to(MediaEpisode::Table, MediaEpisode::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk-library-file-active-drive-file")
                            .from(LibraryFile::Table, LibraryFile::ActiveDriveFileId)
                            .to(DriveFile::Table, DriveFile::Id)
                            .on_delete(ForeignKeyAction::Restrict),
                    )
                    .index(
                        Index::create()
                            .unique()
                            .name("idx-library-file-active-drive-file")
                            .col(LibraryFile::ActiveDriveFileId),
                    )
                    .index(
                        Index::create()
                            .unique()
                            .name("idx-library-file-logical-rel-path")
                            .col(LibraryFile::LogicalRelPath),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .if_not_exists()
                    .name("idx-library-file-media-slot")
                    .table(LibraryFile::Table)
                    .col(LibraryFile::MediaItemId)
                    .col(LibraryFile::MediaEpisodeId)
                    .col(LibraryFile::FileRole)
                    .to_owned(),
            )
            .await?;

        let db = manager.get_connection();
        db.execute_unprepared(
            r#"
            CREATE UNIQUE INDEX IF NOT EXISTS "idx-library-file-unique-movie-video"
            ON "library_file" ("media_item_id")
            WHERE "media_episode_id" IS NULL AND "file_role" = 'video';
            "#,
        )
        .await?;
        db.execute_unprepared(
            r#"
            CREATE UNIQUE INDEX IF NOT EXISTS "idx-library-file-unique-episode-video"
            ON "library_file" ("media_episode_id")
            WHERE "media_episode_id" IS NOT NULL AND "file_role" = 'video';
            "#,
        )
        .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for table in [
            LibraryFile::Table.into_iden(),
            DriveFile::Table.into_iden(),
            MediaEpisode::Table.into_iden(),
            MediaSeason::Table.into_iden(),
            MediaItem::Table.into_iden(),
        ] {
            manager
                .drop_table(Table::drop().table(table).if_exists().to_owned())
                .await?;
        }
        Ok(())
    }
}

#[derive(DeriveIden)]
enum MediaItem {
    Table,
    Id,
    MediaType,
    TmdbId,
    Title,
    OriginalTitle,
    Year,
    Category,
    Subcategory,
    LibraryDirRelPath,
    CreatedAt,
    UpdatedAt,
}

#[derive(DeriveIden)]
enum MediaSeason {
    Table,
    Id,
    MediaItemId,
    SeasonNumber,
    RelPath,
    CreatedAt,
    UpdatedAt,
}

#[derive(DeriveIden)]
enum MediaEpisode {
    Table,
    Id,
    MediaItemId,
    MediaSeasonId,
    SeasonNumber,
    EpisodeNumber,
    SecondEpisodeNumber,
    CreatedAt,
    UpdatedAt,
}

#[derive(DeriveIden)]
enum DriveFile {
    Table,
    Id,
    DriveId,
    RemoteFileId,
    ParentRemoteFileId,
    FileName,
    RemotePath,
    IsDir,
    Size,
    HashType,
    HashValue,
    ProviderMetaJson,
    SyncState,
    SyncGeneration,
    IsOrphaned,
    OrphanedReason,
    CreatedAt,
    UpdatedAt,
}

#[derive(DeriveIden)]
enum LibraryFile {
    Table,
    Id,
    MediaItemId,
    MediaEpisodeId,
    FileRole,
    SubtitleLang,
    LogicalRelPath,
    FileName,
    Extension,
    Size,
    HashType,
    HashValue,
    Resolution,
    Quality,
    VideoCodec,
    AudioCodec,
    Hdr,
    ReleaseGroup,
    ActiveDriveFileId,
    CreatedAt,
    UpdatedAt,
}
