use crate::ports::{
    MetadataCatalog, MetadataCatalogHandle, SubscriptionCreateInput, SubscriptionRecord,
    SubscriptionRepo, SubscriptionRepository,
};
use bigbrother_domain::error::{AppError, AppResult};
use bigbrother_domain::subscription::SubscriptionMediaType;

#[derive(Clone)]
pub struct SubscriptionCandidate {
    pub tmdb_id: u32,
    pub media_type: SubscriptionMediaType,
    pub title: String,
    pub original_title: String,
    pub year: Option<String>,
    pub poster_path: Option<String>,
    pub overview: Option<String>,
}

#[derive(Clone)]
pub struct ManageSubscriptionsService {
    repo: SubscriptionRepo,
    metadata_catalog: MetadataCatalogHandle,
}

impl ManageSubscriptionsService {
    pub fn new(
        repo: impl SubscriptionRepository + 'static,
        metadata_catalog: impl MetadataCatalog + 'static,
    ) -> Self {
        Self {
            repo: std::sync::Arc::new(repo),
            metadata_catalog: std::sync::Arc::new(metadata_catalog),
        }
    }

    pub async fn list(&self) -> AppResult<Vec<SubscriptionRecord>> {
        let records = self.repo.list_all().await?;
        let mut out = Vec::with_capacity(records.len());
        for mut record in records {
            if needs_display_backfill(&record)
                && let Err(error) = self.backfill_display(&mut record).await
            {
                tracing::warn!(
                    error = %error,
                    tmdb_id = record.tmdb_id,
                    "subscription display backfill failed"
                );
            }
            out.push(record);
        }
        Ok(out)
    }

    pub async fn create(&self, mut input: SubscriptionCreateInput) -> AppResult<i64> {
        let has_title = input.title_zh.as_deref().is_some_and(|t| !t.is_empty())
            || input.title_en.as_deref().is_some_and(|t| !t.is_empty());
        if !has_title {
            return Err(AppError::InvalidParameter(
                "at least one of title_zh or title_en must be non-empty".into(),
            ));
        }
        input.year = normalize_optional(input.year);
        input.poster_path = normalize_optional(input.poster_path);
        input.overview = normalize_optional(input.overview);
        self.repo.create(&input).await
    }

    pub async fn delete(&self, id: i64) -> AppResult<()> {
        self.repo.delete(id).await
    }

    pub async fn candidates(&self, query: &str) -> AppResult<Vec<SubscriptionCandidate>> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(Vec::new());
        }

        let (movies, tvs) = tokio::join!(
            self.metadata_catalog.search_movie(query, ""),
            self.metadata_catalog.search_tv(query, "")
        );

        let movies = movies?;
        let tvs = tvs?;

        let mut candidates = Vec::with_capacity(movies.len() + tvs.len());

        for movie in movies {
            candidates.push(SubscriptionCandidate {
                tmdb_id: movie.id,
                media_type: SubscriptionMediaType::Movie,
                title: movie.title,
                original_title: movie.original_title,
                year: year_from_date(&movie.release_date),
                poster_path: normalize_optional(movie.poster_path),
                overview: nonempty_text(movie.overview),
            });
        }

        for tv in tvs {
            candidates.push(SubscriptionCandidate {
                tmdb_id: tv.id,
                media_type: SubscriptionMediaType::Tv,
                title: tv.name,
                original_title: tv.original_name,
                year: year_from_date(&tv.first_air_date),
                poster_path: normalize_optional(tv.poster_path),
                overview: nonempty_text(tv.overview),
            });
        }

        Ok(candidates)
    }

    async fn backfill_display(&self, record: &mut SubscriptionRecord) -> AppResult<()> {
        let query = record
            .title_zh
            .as_deref()
            .filter(|title| !title.is_empty())
            .or(record.title_en.as_deref().filter(|title| !title.is_empty()))
            .unwrap_or("");
        if query.is_empty() {
            return Ok(());
        }

        let (year, poster_path, overview) = match record.media_type {
            SubscriptionMediaType::Movie => {
                let hits = self.metadata_catalog.search_movie(query, "").await?;
                let Some(hit) = hits.into_iter().find(|hit| hit.id == record.tmdb_id) else {
                    return Ok(());
                };
                (
                    year_from_date(&hit.release_date),
                    normalize_optional(hit.poster_path),
                    nonempty_text(hit.overview),
                )
            }
            SubscriptionMediaType::Tv => {
                let hits = self.metadata_catalog.search_tv(query, "").await?;
                let Some(hit) = hits.into_iter().find(|hit| hit.id == record.tmdb_id) else {
                    return Ok(());
                };
                (
                    year_from_date(&hit.first_air_date),
                    normalize_optional(hit.poster_path),
                    nonempty_text(hit.overview),
                )
            }
        };

        if year.is_none() && poster_path.is_none() && overview.is_none() {
            return Ok(());
        }

        self.repo
            .update_display(
                record.id,
                year.clone(),
                poster_path.clone(),
                overview.clone(),
            )
            .await?;
        record.year = year;
        record.poster_path = poster_path;
        record.overview = overview;
        Ok(())
    }
}

fn needs_display_backfill(record: &SubscriptionRecord) -> bool {
    record.year.is_none() && record.poster_path.is_none() && record.overview.is_none()
}

fn year_from_date(date: &str) -> Option<String> {
    let year = date.get(..4)?;
    if year.len() == 4 && year.chars().all(|c| c.is_ascii_digit()) {
        Some(year.to_owned())
    } else {
        None
    }
}

fn normalize_optional(value: Option<String>) -> Option<String> {
    value.and_then(nonempty_text)
}

fn nonempty_text(value: String) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

#[cfg(test)]
#[path = "manage_tests.rs"]
mod tests;
