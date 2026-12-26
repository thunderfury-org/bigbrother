use sea_orm_migration::prelude::*;

const LEGACY_EVENT_NAME: &str = "SendTelegramMessage";
const NEW_EVENT_NAME: &str = "SendNotification";

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let update = Query::update()
            .table(Event::Table)
            .value(Event::Name, NEW_EVENT_NAME)
            .and_where(Expr::col(Event::Name).eq(LEGACY_EVENT_NAME))
            .and_where(Expr::col(Event::Ack).eq(false))
            .to_owned();
        manager.exec_stmt(update).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let update = Query::update()
            .table(Event::Table)
            .value(Event::Name, LEGACY_EVENT_NAME)
            .and_where(Expr::col(Event::Name).eq(NEW_EVENT_NAME))
            .and_where(Expr::col(Event::Ack).eq(false))
            .to_owned();
        manager.exec_stmt(update).await
    }
}

#[derive(DeriveIden)]
enum Event {
    Table,
    Name,
    Ack,
}
