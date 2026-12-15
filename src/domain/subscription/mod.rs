pub(crate) type SubscriptionMediaType = crate::domain::media::MediaType;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_type_round_trips_through_string() {
        for mt in [SubscriptionMediaType::Movie, SubscriptionMediaType::Tv] {
            assert_eq!(SubscriptionMediaType::from_str(mt.as_str()), Some(mt));
        }
    }

    #[test]
    fn unknown_media_type_string_returns_none() {
        assert_eq!(SubscriptionMediaType::from_str("nope"), None);
    }
}
