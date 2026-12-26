use sea_orm_migration::prelude::*;

const EVENT_TABLE: &str = "event";
const LEGACY_INDEX_NAME: &str = "idx-name-ack";
const NEW_INDEX_NAME: &str = "idx-event-name-status-next-attempt";
const SEND_NOTIFICATION: &str = "SendNotification";
const SEND_TELEGRAM_REPLY: &str = "SendTelegramReply";

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();

        if !manager.has_column(EVENT_TABLE, "status").await? {
            db.execute_unprepared(
                r#"ALTER TABLE "event" ADD COLUMN "status" VARCHAR NOT NULL DEFAULT 'pending'"#,
            )
            .await?;
        }
        if !manager.has_column(EVENT_TABLE, "attempts").await? {
            db.execute_unprepared(
                r#"ALTER TABLE "event" ADD COLUMN "attempts" INTEGER NOT NULL DEFAULT 0"#,
            )
            .await?;
        }
        if !manager.has_column(EVENT_TABLE, "next_attempt_at").await? {
            db.execute_unprepared(
                r#"ALTER TABLE "event" ADD COLUMN "next_attempt_at" TIMESTAMP NOT NULL DEFAULT '1970-01-01 00:00:00+00:00'"#,
            )
            .await?;
        }
        if !manager.has_column(EVENT_TABLE, "last_error").await? {
            db.execute_unprepared(r#"ALTER TABLE "event" ADD COLUMN "last_error" TEXT NULL"#)
                .await?;
        }

        let has_ack = manager.has_column(EVENT_TABLE, "ack").await?;
        if has_ack {
            db.execute_unprepared(
                r#"
                UPDATE "event"
                SET "status" = CASE WHEN "ack" != 0 THEN 'succeeded' ELSE 'pending' END,
                    "next_attempt_at" = "create_time"
                "#,
            )
            .await?;
        }

        db.execute_unprepared(&format!(
            r#"
            UPDATE "event"
            SET "name" = '{SEND_TELEGRAM_REPLY}'
            WHERE "name" = '{SEND_NOTIFICATION}'
              AND "status" = 'pending'
              AND json_valid("payload")
              AND json_extract("payload", '$.reply_to') IS NOT NULL
            "#
        ))
        .await?;

        if has_ack {
            db.execute_unprepared(&format!(r#"DROP INDEX IF EXISTS "{LEGACY_INDEX_NAME}""#))
                .await?;
            db.execute_unprepared(r#"ALTER TABLE "event" DROP COLUMN "ack""#)
                .await?;
        }

        db.execute_unprepared(&format!(
            r#"
            CREATE INDEX IF NOT EXISTS "{NEW_INDEX_NAME}"
            ON "event" ("name", "status", "next_attempt_at", "id")
            "#
        ))
        .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();

        db.execute_unprepared(&format!(r#"DROP INDEX IF EXISTS "{NEW_INDEX_NAME}""#))
            .await?;

        if !manager.has_column(EVENT_TABLE, "ack").await? {
            db.execute_unprepared(
                r#"ALTER TABLE "event" ADD COLUMN "ack" BOOLEAN NOT NULL DEFAULT 0"#,
            )
            .await?;
        }

        if manager.has_column(EVENT_TABLE, "status").await? {
            db.execute_unprepared(
                r#"
                UPDATE "event"
                SET "ack" = CASE WHEN "status" = 'pending' THEN 0 ELSE 1 END
                "#,
            )
            .await?;
        }

        db.execute_unprepared(&format!(
            r#"
            UPDATE "event"
            SET "name" = '{SEND_NOTIFICATION}'
            WHERE "name" = '{SEND_TELEGRAM_REPLY}'
              AND "ack" = 0
            "#
        ))
        .await?;

        for column in ["last_error", "next_attempt_at", "attempts", "status"] {
            if manager.has_column(EVENT_TABLE, column).await? {
                db.execute_unprepared(&format!(r#"ALTER TABLE "event" DROP COLUMN "{column}""#))
                    .await?;
            }
        }

        db.execute_unprepared(&format!(
            r#"
            CREATE INDEX IF NOT EXISTS "{LEGACY_INDEX_NAME}"
            ON "event" ("name", "ack")
            "#
        ))
        .await?;

        Ok(())
    }
}
