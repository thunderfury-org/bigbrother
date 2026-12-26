use std::time::Duration;

use chrono::{DateTime, Utc};
use sea_orm::DatabaseConnection;

use crate::{entity::event, error_conversions::map_db_err};
use bigbrother_domain::error::AppResult;

const MAX_LAST_ERROR_CHARS: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventStatus {
    Pending,
    Succeeded,
    DeadLetter,
}

impl EventStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => event::EVENT_STATUS_PENDING,
            Self::Succeeded => event::EVENT_STATUS_SUCCEEDED,
            Self::DeadLetter => event::EVENT_STATUS_DEAD_LETTER,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EventPruneCounts {
    pub succeeded_deleted: u64,
    pub dead_letter_deleted: u64,
}

impl EventPruneCounts {
    pub const fn total(self) -> u64 {
        self.succeeded_deleted + self.dead_letter_deleted
    }
}

#[derive(Debug, Clone)]
pub struct EventRecord {
    pub id: i64,
    pub payload: String,
    pub attempts: u32,
    pub next_attempt_at: DateTime<Utc>,
}

#[derive(Clone)]
pub struct SeaOrmEventStore {
    db: DatabaseConnection,
}

impl SeaOrmEventStore {
    pub fn new(db: DatabaseConnection) -> Self {
        Self { db }
    }

    pub async fn append(&self, name: &str, payload: &str) -> AppResult<()> {
        self.append_at(name, payload, Utc::now()).await
    }

    pub async fn append_at(
        &self,
        name: &str,
        payload: &str,
        next_attempt_at: DateTime<Utc>,
    ) -> AppResult<()> {
        event::add_record_at(&self.db, name, payload, next_attempt_at)
            .await
            .map_err(map_db_err)?;
        Ok(())
    }

    pub async fn list_due(
        &self,
        name: &str,
        now: DateTime<Utc>,
        limit: u64,
    ) -> AppResult<Vec<EventRecord>> {
        Ok(event::list_due_records(&self.db, name, now, limit)
            .await
            .map_err(map_db_err)?
            .into_iter()
            .map(into_event_record)
            .collect())
    }

    pub async fn list_pending(&self, name: &str, limit: u64) -> AppResult<Vec<EventRecord>> {
        Ok(event::list_pending_records(&self.db, name, limit)
            .await
            .map_err(map_db_err)?
            .into_iter()
            .map(into_event_record)
            .collect())
    }

    pub async fn next_pending_attempt_at(&self, name: &str) -> AppResult<Option<DateTime<Utc>>> {
        event::next_pending_attempt_at(&self.db, name)
            .await
            .map_err(map_db_err)
    }

    pub async fn mark_succeeded(&self, id: i64) -> AppResult<()> {
        event::mark_succeeded(&self.db, id)
            .await
            .map_err(map_db_err)?;
        Ok(())
    }

    pub async fn reschedule(
        &self,
        id: i64,
        attempts: u32,
        next_attempt_at: DateTime<Utc>,
        last_error: &str,
    ) -> AppResult<()> {
        let attempts_i32 = i32::try_from(attempts).unwrap_or(i32::MAX);
        let sanitized = sanitize_and_truncate_error(last_error);
        event::reschedule_record(&self.db, id, attempts_i32, next_attempt_at, &sanitized)
            .await
            .map_err(map_db_err)?;
        Ok(())
    }

    pub async fn mark_dead_letter(
        &self,
        id: i64,
        attempts: u32,
        last_error: &str,
    ) -> AppResult<()> {
        let attempts_i32 = i32::try_from(attempts).unwrap_or(i32::MAX);
        let sanitized = sanitize_and_truncate_error(last_error);
        event::mark_dead_letter(&self.db, id, attempts_i32, &sanitized)
            .await
            .map_err(map_db_err)?;
        Ok(())
    }

    pub async fn prune_terminal(
        &self,
        now: DateTime<Utc>,
        succeeded_retention: Duration,
        dead_letter_retention: Duration,
    ) -> AppResult<EventPruneCounts> {
        let succeeded_cutoff =
            now - chrono::Duration::from_std(succeeded_retention).unwrap_or(chrono::Duration::MAX);
        let dead_letter_cutoff = now
            - chrono::Duration::from_std(dead_letter_retention).unwrap_or(chrono::Duration::MAX);

        let succeeded_deleted = event::delete_terminal_before(
            &self.db,
            EventStatus::Succeeded.as_str(),
            succeeded_cutoff,
        )
        .await
        .map_err(map_db_err)?;
        let dead_letter_deleted = event::delete_terminal_before(
            &self.db,
            EventStatus::DeadLetter.as_str(),
            dead_letter_cutoff,
        )
        .await
        .map_err(map_db_err)?;

        Ok(EventPruneCounts {
            succeeded_deleted,
            dead_letter_deleted,
        })
    }
}

fn into_event_record(record: crate::entity::model::event::Model) -> EventRecord {
    EventRecord {
        id: record.id,
        payload: record.payload,
        attempts: u32::try_from(record.attempts).unwrap_or(0),
        next_attempt_at: record.next_attempt_at,
    }
}

pub(crate) fn sanitize_and_truncate_error(raw: &str) -> String {
    let sanitized = bigbrother_clients::sanitize_error_message(raw, &[]);
    let trimmed = sanitized.trim();
    if trimmed.chars().count() <= MAX_LAST_ERROR_CHARS {
        return trimmed.to_owned();
    }
    let keep = MAX_LAST_ERROR_CHARS.saturating_sub(3);
    let prefix: String = trimmed.chars().take(keep).collect();
    format!("{prefix}...")
}
