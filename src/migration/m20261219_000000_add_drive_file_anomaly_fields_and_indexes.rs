use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            r#"
            ALTER TABLE "drive_file"
            ADD COLUMN "shadowed_by_library_file_id" INTEGER REFERENCES "library_file"("id") ON DELETE SET NULL
            "#,
        )
        .await?;
        db.execute_unprepared(
            r#"
            ALTER TABLE "drive_file"
            ADD COLUMN "media_item_id" INTEGER REFERENCES "media_item"("id") ON DELETE SET NULL
            "#,
        )
        .await?;
        db.execute_unprepared(
            r#"
            CREATE INDEX IF NOT EXISTS "idx-drive-file-is-orphaned"
            ON "drive_file" ("media_item_id", "id")
            WHERE "is_orphaned" = 1
            "#,
        )
        .await?;
        db.execute_unprepared(
            r#"
            CREATE INDEX IF NOT EXISTS "idx-drive-file-shadowed-winner"
            ON "drive_file" ("shadowed_by_library_file_id", "id")
            WHERE "shadowed_by_library_file_id" IS NOT NULL
            "#,
        )
        .await?;
        db.execute_unprepared(
            r#"
            CREATE INDEX IF NOT EXISTS "idx-drive-file-shadowed-item"
            ON "drive_file" ("media_item_id", "id")
            WHERE "shadowed_by_library_file_id" IS NOT NULL
            "#,
        )
        .await?;
        db.execute_unprepared(
            r#"
            CREATE INDEX IF NOT EXISTS "idx-drive-file-active-non-dir"
            ON "drive_file" ("drive_id", "id")
            WHERE "is_dir" = 0 AND "sync_state" = 'active' AND "is_orphaned" = 0
            "#,
        )
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for idx in [
            "idx-drive-file-active-non-dir",
            "idx-drive-file-shadowed-item",
            "idx-drive-file-shadowed-winner",
            "idx-drive-file-is-orphaned",
        ] {
            db.execute_unprepared(&format!(r#"DROP INDEX IF EXISTS "{idx}""#))
                .await?;
        }
        db.execute_unprepared(r#"ALTER TABLE "drive_file" DROP COLUMN "media_item_id""#)
            .await?;
        db.execute_unprepared(
            r#"ALTER TABLE "drive_file" DROP COLUMN "shadowed_by_library_file_id""#,
        )
        .await?;
        Ok(())
    }
}
