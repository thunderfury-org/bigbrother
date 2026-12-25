use crate::ports::SubscriptionRepository;
use bigbrother_domain::{import::inner::Media, subscription::SubscriptionMediaType};

pub(crate) async fn description_matches_subscription(
    repo: &dyn SubscriptionRepository,
    description: &str,
) -> bool {
    let subscriptions = match repo.list_all().await {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!(error = %e, "failed to load subscriptions for prefilter");
            return false;
        }
    };
    if subscriptions.is_empty() {
        return false;
    }
    subscriptions.iter().any(|s| {
        s.title_zh
            .as_deref()
            .is_some_and(|t| !t.is_empty() && description.contains(t))
            || s.title_en
                .as_deref()
                .is_some_and(|t| !t.is_empty() && description.contains(t))
    })
}

pub(crate) fn media_subscription_key(media: &Media) -> (u32, SubscriptionMediaType) {
    match media {
        Media::Movie { detail, .. } => (detail.id, SubscriptionMediaType::Movie),
        Media::Tv { detail, .. } => (detail.id, SubscriptionMediaType::Tv),
    }
}

pub(crate) fn media_matches_subscription(
    media: &Media,
    tmdb_id: u32,
    media_type: &SubscriptionMediaType,
) -> bool {
    media_subscription_key(media) == (tmdb_id, *media_type)
}

pub(crate) async fn filter_by_subscription(
    repo: &dyn SubscriptionRepository,
    groups: Vec<Media>,
) -> Vec<Media> {
    let mut filtered = Vec::new();
    for media in groups {
        let (tmdb_id, media_type) = media_subscription_key(&media);
        match repo.find_by_tmdb_id(tmdb_id, &media_type).await {
            Ok(Some(_)) => filtered.push(media),
            Ok(None) => {}
            Err(e) => {
                tracing::warn!(tmdb_id, error = %e, "subscription lookup failed, skipping media");
            }
        }
    }
    filtered
}

#[cfg(test)]
#[path = "import_filter_tests.rs"]
mod tests;
