use chrono::{DateTime, Utc};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DbErr, EntityTrait, QueryFilter, QueryOrder,
    QuerySelect, sea_query::Expr,
};

use super::model::event;

pub const EVENT_STATUS_PENDING: &str = "pending";
pub const EVENT_STATUS_SUCCEEDED: &str = "succeeded";
pub const EVENT_STATUS_DEAD_LETTER: &str = "dead_letter";

pub async fn list_due_records<C>(
    db: &C,
    name: &str,
    now: DateTime<Utc>,
    limit: u64,
) -> Result<Vec<event::Model>, DbErr>
where
    C: ConnectionTrait,
{
    event::Entity::find()
        .filter(event::Column::Name.eq(name))
        .filter(event::Column::Status.eq(EVENT_STATUS_PENDING))
        .filter(event::Column::NextAttemptAt.lte(now))
        .order_by_asc(event::Column::NextAttemptAt)
        .order_by_asc(event::Column::Id)
        .limit(limit)
        .all(db)
        .await
}

pub async fn list_pending_records<C>(
    db: &C,
    name: &str,
    limit: u64,
) -> Result<Vec<event::Model>, DbErr>
where
    C: ConnectionTrait,
{
    event::Entity::find()
        .filter(event::Column::Name.eq(name))
        .filter(event::Column::Status.eq(EVENT_STATUS_PENDING))
        .order_by_asc(event::Column::NextAttemptAt)
        .order_by_asc(event::Column::Id)
        .limit(limit)
        .all(db)
        .await
}

pub async fn next_pending_attempt_at<C>(db: &C, name: &str) -> Result<Option<DateTime<Utc>>, DbErr>
where
    C: ConnectionTrait,
{
    let next = event::Entity::find()
        .select_only()
        .column(event::Column::NextAttemptAt)
        .filter(event::Column::Name.eq(name))
        .filter(event::Column::Status.eq(EVENT_STATUS_PENDING))
        .order_by_asc(event::Column::NextAttemptAt)
        .order_by_asc(event::Column::Id)
        .into_tuple::<DateTime<Utc>>()
        .one(db)
        .await?;
    Ok(next)
}

pub async fn mark_succeeded<C>(db: &C, id: i64) -> Result<(), DbErr>
where
    C: ConnectionTrait,
{
    let now = Utc::now();
    event::Entity::update_many()
        .col_expr(event::Column::Status, Expr::value(EVENT_STATUS_SUCCEEDED))
        .col_expr(event::Column::UpdateTime, Expr::value(now))
        .filter(event::Column::Id.eq(id))
        .exec(db)
        .await?;
    Ok(())
}

pub async fn reschedule_record<C>(
    db: &C,
    id: i64,
    attempts: i32,
    next_attempt_at: DateTime<Utc>,
    last_error: &str,
) -> Result<(), DbErr>
where
    C: ConnectionTrait,
{
    let now = Utc::now();
    event::Entity::update_many()
        .col_expr(event::Column::Attempts, Expr::value(attempts))
        .col_expr(event::Column::NextAttemptAt, Expr::value(next_attempt_at))
        .col_expr(event::Column::LastError, Expr::value(Some(last_error)))
        .col_expr(event::Column::UpdateTime, Expr::value(now))
        .filter(event::Column::Id.eq(id))
        .exec(db)
        .await?;
    Ok(())
}

pub async fn mark_dead_letter<C>(
    db: &C,
    id: i64,
    attempts: i32,
    last_error: &str,
) -> Result<(), DbErr>
where
    C: ConnectionTrait,
{
    let now = Utc::now();
    event::Entity::update_many()
        .col_expr(event::Column::Status, Expr::value(EVENT_STATUS_DEAD_LETTER))
        .col_expr(event::Column::Attempts, Expr::value(attempts))
        .col_expr(event::Column::LastError, Expr::value(Some(last_error)))
        .col_expr(event::Column::UpdateTime, Expr::value(now))
        .filter(event::Column::Id.eq(id))
        .exec(db)
        .await?;
    Ok(())
}

pub async fn delete_terminal_before<C>(
    db: &C,
    status: &str,
    cutoff: DateTime<Utc>,
) -> Result<u64, DbErr>
where
    C: ConnectionTrait,
{
    let result = event::Entity::delete_many()
        .filter(event::Column::Status.eq(status))
        .filter(event::Column::UpdateTime.lte(cutoff))
        .exec(db)
        .await?;
    Ok(result.rows_affected)
}

pub async fn add_record_at<C>(
    db: &C,
    name: &str,
    payload: &str,
    next_attempt_at: DateTime<Utc>,
) -> Result<(), DbErr>
where
    C: ConnectionTrait,
{
    let now = Utc::now();
    let new_event = event::ActiveModel {
        name: sea_orm::ActiveValue::Set(name.to_owned()),
        payload: sea_orm::ActiveValue::Set(payload.to_owned()),
        status: sea_orm::ActiveValue::Set(EVENT_STATUS_PENDING.to_owned()),
        attempts: sea_orm::ActiveValue::Set(0),
        next_attempt_at: sea_orm::ActiveValue::Set(next_attempt_at),
        last_error: sea_orm::ActiveValue::Set(None),
        create_time: sea_orm::ActiveValue::Set(now),
        update_time: sea_orm::ActiveValue::Set(now),
        ..Default::default()
    };
    new_event.insert(db).await?;
    Ok(())
}
