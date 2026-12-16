#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Genre {
    pub id: u32,
    pub name: String,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct MovieDetail {
    pub id: u32,
    pub title: String,
    pub adult: bool,
    pub genres: Vec<Genre>,
    pub original_language: String,
    pub original_title: String,
    pub origin_country: Vec<String>,
    pub release_date: String,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SearchMovieResult {
    pub id: u32,
    pub title: String,
    pub original_title: String,
    pub release_date: String,
    pub poster_path: Option<String>,
    pub overview: String,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Season {
    pub id: u32,
    pub name: String,
    pub episode_count: u32,
    pub season_number: u32,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct TvDetail {
    pub id: u32,
    pub name: String,
    pub first_air_date: String,
    pub number_of_episodes: u32,
    pub number_of_seasons: u32,
    pub origin_country: Vec<String>,
    pub original_language: String,
    pub original_name: String,
    pub genres: Vec<Genre>,
    pub seasons: Vec<Season>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SearchTvResult {
    pub id: u32,
    pub name: String,
    pub original_name: String,
    pub first_air_date: String,
    pub poster_path: Option<String>,
    pub overview: String,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct LibraryFile {
    pub file_id: String,
    pub file_name: String,
    pub is_dir: bool,
    pub size: u64,
    pub hash: String,
    pub provider_meta_json: Option<String>,
}
