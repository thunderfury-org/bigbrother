use std::borrow::Cow;

use rust_embed::Embed;

#[derive(Embed)]
#[folder = "../../web/dist"]
struct Assets;

pub struct EmbeddedAsset {
    pub bytes: Cow<'static, [u8]>,
    pub mime: Cow<'static, str>,
}

pub fn get_asset(path: &str) -> Option<EmbeddedAsset> {
    let file = Assets::get(path)?;
    Some(EmbeddedAsset {
        bytes: file.data,
        mime: file.metadata.mimetype().to_owned().into(),
    })
}

#[cfg(test)]
mod tests {
    use super::get_asset;

    #[test]
    fn missing_asset_returns_none() {
        assert!(get_asset("__nonexistent_bigbrother_asset__").is_none());
    }
}
