use std::{
    collections::HashSet,
    sync::{Arc, Mutex},
};

use anyhow::{Context, Result, anyhow, bail};
use futures::future::try_join_all;
use reqwest::{cookie::Jar, header::SET_COOKIE};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};

use super::SEERR_URL;

#[derive(Clone)]
pub struct SeerrService {
    client: reqwest::Client,
    account: Arc<Mutex<Option<String>>>,
    session_cookie: Arc<Mutex<Option<String>>>,
}

fn append_unique_requests(
    requests: &mut Vec<SeerrMedia>,
    page_requests: Vec<SeerrMedia>,
    seen_request_ids: &mut HashSet<i64>,
) -> usize {
    let mut added = 0;
    for request in page_requests {
        let request_id = request
            .request_info
            .as_ref()
            .map_or(request.id, |info| info.id);
        if seen_request_ids.insert(request_id) {
            requests.push(request);
            added += 1;
        }
    }
    added
}

fn parse_request_details(value: Value, id: i64) -> Result<SeerrMedia> {
    let mut value = value;
    if let Some(object) = value.as_object_mut()
        && !object.contains_key("id")
    {
        object.insert("id".into(), json!(id));
    }
    parse_movie_media(value).context("Could not read Seerr request media details")
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeerrMedia {
    #[serde(deserialize_with = "deserialize_id")]
    pub id: i64,
    #[serde(default)]
    pub media_type: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub overview: Option<String>,
    #[serde(default)]
    pub poster_path: Option<String>,
    #[serde(default)]
    pub release_date: Option<String>,
    #[serde(default)]
    pub first_air_date: Option<String>,
    #[serde(default)]
    pub vote_average: Option<f64>,
    #[serde(default)]
    pub vote_count: Option<i64>,
    #[serde(default)]
    pub runtime: Option<i64>,
    #[serde(default)]
    pub tagline: Option<String>,
    #[serde(default)]
    pub budget: Option<i64>,
    #[serde(default)]
    pub revenue: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_vec_or_default")]
    pub genres: Vec<SeerrNamedValue>,
    #[serde(default, deserialize_with = "deserialize_vec_or_default")]
    pub production_companies: Vec<SeerrNamedValue>,
    #[serde(default)]
    pub credits: Option<SeerrCredits>,
    #[serde(default, deserialize_with = "deserialize_vec_or_default")]
    pub related_videos: Vec<SeerrVideo>,
    #[serde(default)]
    pub keywords: Option<SeerrKeywords>,
    #[serde(default)]
    pub homepage: Option<String>,
    #[serde(default)]
    pub ratings: Option<Value>,
    #[serde(default)]
    pub media_info: Option<SeerrMediaInfo>,
    #[serde(default, deserialize_with = "deserialize_vec_or_default")]
    pub seasons: Vec<SeerrSeason>,
    #[serde(skip)]
    pub request_info: Option<SeerrRequestInfo>,
}

#[derive(Debug, Clone)]
pub struct SeerrRequestInfo {
    pub id: i64,
    pub status: Option<u8>,
    pub requested_by: Option<String>,
}

impl SeerrRequestInfo {
    pub fn status_label(&self) -> Option<&'static str> {
        match self.status {
            Some(1) => Some("Pending approval"),
            Some(2) => Some("Approved"),
            Some(3) => Some("Declined"),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeerrSeason {
    #[serde(default)]
    pub season_number: i64,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub episode_count: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeerrNamedValue {
    #[serde(default, deserialize_with = "deserialize_string_or_default")]
    pub name: String,
    #[serde(default)]
    pub job: Option<String>,
    #[serde(default)]
    pub character: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct SeerrCredits {
    #[serde(default, deserialize_with = "deserialize_vec_or_default")]
    pub cast: Vec<SeerrNamedValue>,
    #[serde(default, deserialize_with = "deserialize_vec_or_default")]
    pub crew: Vec<SeerrNamedValue>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeerrVideo {
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default, deserialize_with = "deserialize_string_or_default")]
    pub key: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub r#type: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct SeerrKeywords {
    #[serde(default, deserialize_with = "deserialize_vec_or_default")]
    pub keywords: Vec<SeerrNamedValue>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeerrGenre {
    #[serde(deserialize_with = "deserialize_id")]
    pub id: i64,
    pub name: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeerrDiscoverPage {
    pub page: u32,
    pub total_pages: u32,
    pub results: Vec<SeerrMedia>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeerrKeyword {
    #[serde(deserialize_with = "deserialize_id")]
    pub id: i64,
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SeerrDiscoverFilters {
    pub genres: Vec<i64>,
    pub year_from: Option<i32>,
    pub year_to: Option<i32>,
    pub keywords: Vec<i64>,
    pub certification: Option<String>,
    pub certification_country: Option<String>,
    pub original_language: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeerrMediaInfo {
    #[serde(default, deserialize_with = "deserialize_optional_status")]
    pub status: Option<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SeerrRecommendationSeed {
    Movie(i64),
    Tv(i64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SeerrSeasonSelection {
    All,
    Selected(Vec<i64>),
}

impl SeerrRecommendationSeed {
    fn endpoint(self) -> String {
        match self {
            Self::Movie(id) => format!("movie/{id}/recommendations"),
            Self::Tv(id) => format!("tv/{id}/recommendations"),
        }
    }

    fn similar_endpoint(self) -> String {
        match self {
            Self::Movie(id) => format!("movie/{id}/similar"),
            Self::Tv(id) => format!("tv/{id}/similar"),
        }
    }

    fn media_type(self) -> &'static str {
        match self {
            Self::Movie(_) => "movie",
            Self::Tv(_) => "tv",
        }
    }
}

#[derive(Debug, Clone)]
pub struct SeerrAccount {
    pub name: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeerrQuickConnect {
    pub code: String,
    pub secret: String,
}

impl SeerrService {
    pub fn new(saved_cookie: Option<&str>, saved_username: Option<&str>) -> Result<Self> {
        let jar = Arc::new(Jar::default());
        let seerr_url = reqwest::Url::parse(SEERR_URL).context("Invalid Seerr server URL")?;
        if let Some(cookie) = saved_cookie.filter(|cookie| !cookie.is_empty()) {
            for line in cookie.lines().filter(|line| !line.trim().is_empty()) {
                jar.add_cookie_str(line, &seerr_url);
            }
        }
        let client = reqwest::Client::builder()
            .cookie_provider(jar)
            .build()
            .context("Could not create the Seerr connection")?;
        Ok(Self {
            client,
            account: Arc::new(Mutex::new(
                saved_username
                    .filter(|username| !username.trim().is_empty())
                    .map(str::to_owned),
            )),
            session_cookie: Arc::new(Mutex::new(
                saved_cookie
                    .filter(|cookie| !cookie.is_empty())
                    .map(str::to_owned),
            )),
        })
    }

    pub async fn login(&self, username: &str, password: &str) -> Result<SeerrAccount> {
        let response = self
            .client
            .post(format!("{SEERR_URL}/api/v1/auth/jellyfin"))
            .json(&jellyfin_login_payload(username, password))
            .send()
            .await
            .context("Could not reach Jadua Media requests")?;
        self.finish_login(response, username).await
    }

    pub async fn quick_connect_initiate(&self) -> Result<SeerrQuickConnect> {
        let response = self
            .client
            .post(format!(
                "{SEERR_URL}/api/v1/auth/jellyfin/quickconnect/initiate"
            ))
            .send()
            .await
            .map_err(reqwest::Error::without_url)
            .context("Could not start Seerr Quick Connect")?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            bail!(
                "This Seerr server does not support Quick Connect. Upgrade Seerr to version 3.4.0 or later."
            );
        }
        let quick_connect: SeerrQuickConnect =
            serde_json::from_value(read_json(response).await?)
                .context("Seerr returned an invalid Quick Connect response")?;
        anyhow::ensure!(
            !quick_connect.code.trim().is_empty() && !quick_connect.secret.trim().is_empty(),
            "Seerr returned an incomplete Quick Connect response"
        );
        Ok(quick_connect)
    }

    pub async fn quick_connect_authenticate(&self, secret: &str) -> Result<SeerrAccount> {
        let response = self
            .client
            .post(format!(
                "{SEERR_URL}/api/v1/auth/jellyfin/quickconnect/authenticate"
            ))
            .json(&json!({ "secret": secret }))
            .send()
            .await
            .map_err(reqwest::Error::without_url)
            .context("Could not complete Seerr Quick Connect")?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            bail!("The Seerr Quick Connect code expired or is no longer valid. Start again.");
        }
        self.finish_login(response, "Jellyfin user").await
    }

    async fn finish_login(
        &self,
        response: reqwest::Response,
        fallback_username: &str,
    ) -> Result<SeerrAccount> {
        let cookies = response
            .headers()
            .get_all(SET_COOKIE)
            .iter()
            .map(|value| {
                value
                    .to_str()
                    .map(str::to_owned)
                    .context("Seerr returned an invalid session cookie")
            })
            .collect::<Result<Vec<_>>>()?;
        let value = read_json(response).await?;
        let name = value
            .pointer("/user/displayName")
            .or_else(|| value.pointer("/user/username"))
            .or_else(|| value.pointer("/displayName"))
            .or_else(|| value.pointer("/username"))
            .and_then(Value::as_str)
            .unwrap_or(fallback_username)
            .to_string();
        let account = SeerrAccount { name };
        if let Ok(mut signed_in_as) = self.account.lock() {
            *signed_in_as = Some(account.name.clone());
        }
        if !cookies.is_empty()
            && let Ok(mut session_cookie) = self.session_cookie.lock()
        {
            *session_cookie = Some(cookies.join("\n"));
        }
        Ok(account)
    }

    pub fn signed_in_as(&self) -> Option<String> {
        self.account.lock().ok().and_then(|name| name.clone())
    }

    pub fn session_cookie(&self) -> Option<String> {
        self.session_cookie
            .lock()
            .ok()
            .and_then(|cookie| cookie.clone())
    }

    pub async fn logout(&self) -> Result<()> {
        let response = self
            .client
            .post(format!("{SEERR_URL}/api/v1/auth/logout"))
            .send()
            .await
            .context("Could not sign out of Seerr")?;
        let status = response.status();
        if !status.is_success() {
            bail!("Seerr sign-out returned HTTP {status}");
        }
        if let Ok(mut signed_in_as) = self.account.lock() {
            *signed_in_as = None;
        }
        if let Ok(mut session_cookie) = self.session_cookie.lock() {
            *session_cookie = None;
        }
        Ok(())
    }

    pub async fn discover_genres(&self, media_type: &str) -> Result<Vec<SeerrGenre>> {
        let endpoint = match media_type {
            "movie" => "discover/genreslider/movie",
            "tv" => "discover/genreslider/tv",
            _ => bail!("Unsupported Seerr category"),
        };
        let value = self.get_value(endpoint, &[]).await?;
        value
            .as_array()
            .ok_or_else(|| anyhow!("Seerr returned an unexpected {endpoint} response"))?
            .iter()
            .cloned()
            .map(serde_json::from_value)
            .collect::<std::result::Result<Vec<_>, _>>()
            .with_context(|| format!("Could not read Seerr {endpoint} results"))
    }

    pub async fn discover(
        &self,
        media_type: &str,
        page: u32,
        filters: &SeerrDiscoverFilters,
        sort_by: &str,
    ) -> Result<SeerrDiscoverPage> {
        let endpoint = match media_type {
            "movie" => "discover/movies",
            "tv" => "discover/tv",
            _ => bail!("Unsupported Seerr category"),
        };
        let query = discover_query(media_type, page, filters, sort_by)?;
        let query = query
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect::<Vec<_>>();
        let mut results: SeerrDiscoverPage =
            serde_json::from_value(self.get_value(endpoint, &query).await?)
                .with_context(|| format!("Could not read Seerr {endpoint} results"))?;
        for media in &mut results.results {
            media
                .media_type
                .get_or_insert_with(|| media_type.to_string());
        }
        Ok(results)
    }

    pub async fn search_keywords(&self, query: &str) -> Result<Vec<SeerrKeyword>> {
        let value = self
            .get_value("search/keyword", &[("query", query.trim()), ("page", "1")])
            .await?;
        let entries = value
            .get("results")
            .or_else(|| value.get("data"))
            .and_then(Value::as_array)
            .or_else(|| value.as_array())
            .ok_or_else(|| anyhow!("Seerr returned an unexpected keyword search response"))?;
        entries
            .iter()
            .cloned()
            .map(serde_json::from_value)
            .collect::<std::result::Result<Vec<_>, _>>()
            .context("Could not read Seerr keyword search results")
    }

    pub async fn recommendations(
        &self,
        seeds: &[SeerrRecommendationSeed],
    ) -> Result<Vec<SeerrMedia>> {
        let seed_ids = seeds
            .iter()
            .copied()
            .collect::<std::collections::HashSet<_>>();
        let lists = try_join_all(seeds.iter().copied().map(|seed| async move {
            let endpoint = seed.endpoint();
            let mut media = self.get_results(&endpoint, &[]).await?;
            for item in &mut media {
                item.media_type
                    .get_or_insert_with(|| seed.media_type().to_string());
            }

            Ok::<_, anyhow::Error>(media)
        }))
        .await?;

        let mut seen = seed_ids;
        let mut results = Vec::new();
        for media in lists.into_iter().flatten() {
            let seed = match media.media_type.as_deref() {
                Some("tv") => SeerrRecommendationSeed::Tv(media.id),
                _ => SeerrRecommendationSeed::Movie(media.id),
            };
            if seen.insert(seed) {
                results.push(media);
            }
        }
        Ok(results)
    }

    pub async fn movie_details(&self, id: i64) -> Result<SeerrMedia> {
        let details_endpoint = format!("movie/{id}");
        let ratings_endpoint = format!("movie/{id}/ratingscombined");
        let (value, ratings) = futures::join!(
            self.get_value(&details_endpoint, &[]),
            self.get_value(&ratings_endpoint, &[])
        );
        let value = value?;
        let ratings = match ratings {
            Ok(ratings) => Some(ratings),
            Err(error) => {
                log::warn!("Could not load Seerr movie ratings for {id}: {error:#}");
                None
            }
        };
        let top_level = parse_movie_media(value.clone());
        let nested = value.get("media").cloned().map(parse_movie_media);
        match (top_level, nested) {
            (Ok(top_level), Some(Ok(nested))) => {
                let mut details = merge_request_details(nested, top_level);
                details.ratings = ratings;
                Ok(details)
            }
            (Ok(mut details), _) | (Err(_), Some(Ok(mut details))) => {
                details.ratings = ratings;
                Ok(details)
            }
            (Err(top_level_error), Some(Err(nested_error))) => bail!(
                "Seerr returned an invalid movie details response. Top-level: {top_level_error}; nested media: {nested_error}"
            ),
            (Err(top_level_error), None) => bail!(
                "Seerr returned an invalid movie details response. Top-level: {top_level_error}"
            ),
        }
    }

    pub async fn tv_details(&self, id: i64) -> Result<SeerrMedia> {
        let value = self.get_value(&format!("tv/{id}"), &[]).await?;
        let value = value.get("media").cloned().unwrap_or(value);
        let mut details = parse_tv_media(value, id)?;
        details.media_type.get_or_insert_with(|| "tv".to_string());
        Ok(details)
    }

    pub async fn recommendation_lists(
        &self,
        seed: SeerrRecommendationSeed,
    ) -> Result<(Vec<SeerrMedia>, Vec<SeerrMedia>)> {
        let recommendations_endpoint = seed.endpoint();
        let similar_endpoint = seed.similar_endpoint();
        let (recommendations, similar) = futures::join!(
            self.get_results(&recommendations_endpoint, &[]),
            self.get_results(&similar_endpoint, &[])
        );
        let mut recommendations = recommendations?;
        let mut similar = match similar {
            Ok(similar) => similar,
            Err(error) => {
                log::warn!("Could not load Seerr similar titles for {seed:?}: {error:#}");
                Vec::new()
            }
        };
        for media in recommendations.iter_mut().chain(similar.iter_mut()) {
            media
                .media_type
                .get_or_insert_with(|| seed.media_type().to_string());
        }
        Ok((recommendations, similar))
    }

    pub async fn search(&self, query: &str) -> Result<Vec<SeerrMedia>> {
        let url = search_url(query)?;
        let response = self
            .client
            .get(url)
            .send()
            .await
            .context("Could not load Seerr search results")?;
        parse_results(read_json(response).await?, "search")
    }

    pub async fn requests(&self) -> Result<Vec<SeerrMedia>> {
        let mut requests = Vec::new();
        let mut seen_request_ids = HashSet::new();
        let mut page = 0;
        loop {
            let page_requests = parse_requests(self.request_page(page).await?)?;
            let page_size = page_requests.len();
            let newly_added =
                append_unique_requests(&mut requests, page_requests, &mut seen_request_ids);
            if page_size < 50 || newly_added == 0 {
                break;
            }
            page += 1;
        }
        let enriched = try_join_all(requests.into_iter().map(|requested| async move {
            let media_type = requested.media_type.as_deref().unwrap_or("movie");
            if !matches!(media_type, "movie" | "tv") {
                log::warn!(
                    "Skipping Seerr request {} with unsupported media type {media_type}",
                    requested.id
                );
                return anyhow::Ok(None);
            }
            let details = match self
                .get_value(&format!("{media_type}/{}", requested.id), &[])
                .await
            {
                Ok(value) => {
                    let value = value.get("media").cloned().unwrap_or(value);
                    match parse_request_details(value, requested.id) {
                        Ok(details) => details,
                        Err(error) => {
                            log::warn!(
                                "Could not read Seerr request media details for {} {}: {error:#}",
                                media_type,
                                requested.id
                            );
                            requested.clone()
                        }
                    }
                }
                Err(error) => {
                    log::warn!(
                        "Could not load Seerr request media details for {} {}: {error:#}",
                        media_type,
                        requested.id
                    );
                    requested.clone()
                }
            };
            let details = merge_request_details(requested, details);
            if details.display_title() == "Untitled" {
                log::warn!("Seerr request {} has no media title", details.id);
            }
            anyhow::Ok(Some(details))
        }))
        .await?;
        Ok(enriched.into_iter().flatten().collect())
    }

    async fn request_page(&self, page: u32) -> Result<Value> {
        let skip = (page * 50).to_string();
        self.get_value(
            "request",
            &[
                ("take", "50"),
                ("skip", skip.as_str()),
                ("filter", "all"),
                ("sort", "added"),
                ("sortDirection", "desc"),
            ],
        )
        .await
    }

    pub async fn update_request_status(&self, request_id: i64, approve: bool) -> Result<()> {
        let status = if approve { "approve" } else { "decline" };
        let response = self
            .client
            .post(format!("{SEERR_URL}/api/v1/request/{request_id}/{status}"))
            .send()
            .await
            .context("Could not update the Seerr request")?;
        let status_code = response.status();
        if !status_code.is_success() {
            let body = response.text().await.unwrap_or_default();
            bail!(
                "Seerr returned HTTP {status_code}: {}",
                body.chars().take(280).collect::<String>()
            );
        }
        Ok(())
    }

    pub async fn request_media(
        &self,
        media: &SeerrMedia,
        seasons: Option<SeerrSeasonSelection>,
    ) -> Result<()> {
        let media_type = media.media_type.as_deref().unwrap_or("movie");
        let payload = request_payload(media_type, media.id, seasons)?;
        let response = self
            .client
            .post(format!("{SEERR_URL}/api/v1/request"))
            .json(&payload)
            .send()
            .await
            .context("Could not submit the Seerr request")?;
        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            bail!(
                "Seerr returned HTTP {status}: {}",
                body.chars().take(280).collect::<String>()
            );
        }
        Ok(())
    }

    async fn get_results(&self, endpoint: &str, query: &[(&str, &str)]) -> Result<Vec<SeerrMedia>> {
        let value = self.get_value(endpoint, query).await?;
        parse_results(value, endpoint)
    }

    async fn get_value(&self, endpoint: &str, query: &[(&str, &str)]) -> Result<Value> {
        let response = self
            .client
            .get(format!("{SEERR_URL}/api/v1/{endpoint}"))
            .query(query)
            .send()
            .await
            .with_context(|| format!("Could not load Seerr {endpoint}"))?;
        read_json(response).await
    }
}

pub(crate) fn merge_request_details(requested: SeerrMedia, mut details: SeerrMedia) -> SeerrMedia {
    details.media_type = details.media_type.or(requested.media_type);
    details.title = details.title.or(requested.title);
    details.name = details.name.or(requested.name);
    details.overview = details.overview.or(requested.overview);
    details.poster_path = details.poster_path.or(requested.poster_path);
    details.release_date = details.release_date.or(requested.release_date);
    details.first_air_date = details.first_air_date.or(requested.first_air_date);
    details.vote_average = details.vote_average.or(requested.vote_average);
    details.vote_count = details.vote_count.or(requested.vote_count);
    details.runtime = details.runtime.or(requested.runtime);
    details.tagline = details.tagline.or(requested.tagline);
    details.budget = details.budget.or(requested.budget);
    details.revenue = details.revenue.or(requested.revenue);
    if details.genres.is_empty() {
        details.genres = requested.genres;
    }
    if details.production_companies.is_empty() {
        details.production_companies = requested.production_companies;
    }
    details.credits = details.credits.or(requested.credits);
    if details.related_videos.is_empty() {
        details.related_videos = requested.related_videos;
    }
    details.keywords = details.keywords.or(requested.keywords);
    details.homepage = details.homepage.or(requested.homepage);
    details.ratings = details.ratings.or(requested.ratings);
    details.request_info = details.request_info.or(requested.request_info);
    if details
        .media_info
        .as_ref()
        .and_then(|info| info.status)
        .is_none()
    {
        details.media_info = requested.media_info;
    }
    if details.seasons.is_empty() {
        details.seasons = requested.seasons;
    }
    details
}

fn request_payload(
    media_type: &str,
    media_id: i64,
    seasons: Option<SeerrSeasonSelection>,
) -> Result<Value> {
    anyhow::ensure!(
        matches!(media_type, "movie" | "tv"),
        "Seerr returned an unsupported media type"
    );
    let mut payload = json!({
        "mediaType": media_type,
        "mediaId": media_id,
        "is4k": false
    });
    if media_type == "tv" {
        let seasons = seasons.ok_or_else(|| anyhow!("Select at least one season to request"))?;
        let value = match seasons {
            SeerrSeasonSelection::All => json!("all"),
            SeerrSeasonSelection::Selected(mut seasons) => {
                seasons.sort_unstable();
                seasons.dedup();
                anyhow::ensure!(!seasons.is_empty(), "Select at least one season to request");
                json!(seasons)
            }
        };
        payload["seasons"] = value;
    }
    Ok(payload)
}

fn search_url(query: &str) -> Result<reqwest::Url> {
    let mut url = reqwest::Url::parse(&format!("{SEERR_URL}/api/v1/search"))
        .context("Invalid Seerr search URL")?;
    url.query_pairs_mut()
        .append_pair("query", query.trim())
        .append_pair("page", "1");
    let query = url.query().unwrap_or_default().replace('+', "%20");
    url.set_query(Some(&query));
    Ok(url)
}

fn discover_query(
    media_type: &str,
    page: u32,
    filters: &SeerrDiscoverFilters,
    sort_by: &str,
) -> Result<Vec<(String, String)>> {
    let (date_from_key, date_to_key) = match media_type {
        "movie" => ("primaryReleaseDateGte", "primaryReleaseDateLte"),
        "tv" => ("firstAirDateGte", "firstAirDateLte"),
        _ => bail!("Unsupported Seerr category"),
    };
    let mut query = vec![
        ("page".to_string(), page.to_string()),
        ("sortBy".to_string(), sort_by.to_string()),
    ];

    if !filters.genres.is_empty() {
        let mut genres = filters.genres.clone();
        genres.sort_unstable();
        genres.dedup();
        query.push((
            "genre".to_string(),
            genres
                .iter()
                .map(i64::to_string)
                .collect::<Vec<_>>()
                .join(","),
        ));
    }
    if let Some(year) = filters.year_from {
        query.push((date_from_key.to_string(), format!("{year}-01-01")));
    }
    if let Some(year) = filters.year_to {
        query.push((date_to_key.to_string(), format!("{year}-12-31")));
    }
    if !filters.keywords.is_empty() {
        let mut keywords = filters.keywords.clone();
        keywords.sort_unstable();
        keywords.dedup();
        query.push((
            "keywords".to_string(),
            keywords
                .iter()
                .map(i64::to_string)
                .collect::<Vec<_>>()
                .join(","),
        ));
    }
    if let Some(certification) = filters.certification.as_deref() {
        query.push(("certification".to_string(), certification.to_string()));
        if let Some(country) = filters.certification_country.as_deref() {
            query.push(("certificationCountry".to_string(), country.to_string()));
        }
    }
    if let Some(language) = filters.original_language.as_deref() {
        query.push(("language".to_string(), language.to_string()));
    }

    Ok(query)
}

fn jellyfin_login_payload(username: &str, password: &str) -> Value {
    json!({
        "username": username,
        "password": password
    })
}

fn parse_results(value: Value, endpoint: &str) -> Result<Vec<SeerrMedia>> {
    let entries = value
        .get("results")
        .or_else(|| value.get("data"))
        .and_then(Value::as_array)
        .or_else(|| value.as_array())
        .ok_or_else(|| anyhow!("Seerr returned an unexpected {endpoint} response"))?;
    entries
        .iter()
        .cloned()
        .map(serde_json::from_value)
        .collect::<std::result::Result<Vec<_>, _>>()
        .with_context(|| format!("Could not read Seerr {endpoint} results"))
}

async fn read_json(response: reqwest::Response) -> Result<Value> {
    let status = response.status();
    let body = response
        .text()
        .await
        .context("Could not read Seerr response")?;
    if !status.is_success() {
        let detail = body.chars().take(280).collect::<String>();
        bail!("Seerr returned HTTP {status}: {detail}");
    }
    serde_json::from_str(&body).context("Seerr returned invalid JSON")
}

fn deserialize_id<'de, D>(deserializer: D) -> std::result::Result<i64, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    value
        .as_i64()
        .or_else(|| value.as_str().and_then(|s| s.parse().ok()))
        .ok_or_else(|| serde::de::Error::custom("expected numeric Seerr media ID"))
}

fn deserialize_string_or_default<'de, D>(deserializer: D) -> std::result::Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Option::<String>::deserialize(deserializer)?.unwrap_or_default())
}

fn deserialize_vec_or_default<'de, D, T>(deserializer: D) -> std::result::Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Ok(Option::<Vec<T>>::deserialize(deserializer)?.unwrap_or_default())
}

fn deserialize_optional_status<'de, D>(deserializer: D) -> std::result::Result<Option<u8>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<Value>::deserialize(deserializer)?;
    let status = match value {
        None => None,
        Some(Value::Number(number)) => number.as_u64().and_then(|status| u8::try_from(status).ok()),
        Some(Value::String(status)) => {
            status
                .parse()
                .ok()
                .or_else(|| match status.to_ascii_uppercase().as_str() {
                    "UNKNOWN" => Some(1),
                    "PENDING" => Some(2),
                    "PROCESSING" => Some(3),
                    "PARTIALLY_AVAILABLE" => Some(4),
                    "AVAILABLE" => Some(5),
                    "DELETED" => Some(6),
                    _ => None,
                })
        }
        Some(_) => None,
    };
    Ok(status)
}

fn parse_movie_media(value: Value) -> Result<SeerrMedia> {
    let object = value
        .as_object()
        .ok_or_else(|| anyhow!("movie details response was not an object"))?;
    let id = object
        .get("id")
        .or_else(|| object.get("tmdbId"))
        .or_else(|| object.get("mediaInfo").and_then(|info| info.get("tmdbId")))
        .and_then(value_as_i64)
        .ok_or_else(|| anyhow!("movie details are missing id/tmdbId"))?;
    let keywords = parse_movie_field::<SeerrKeywords>(object, "keywords").or_else(|| {
        parse_movie_field::<Vec<SeerrNamedValue>>(object, "keywords")
            .map(|keywords| SeerrKeywords { keywords })
    });

    Ok(SeerrMedia {
        id,
        media_type: parse_movie_field(object, "mediaType"),
        title: parse_movie_field(object, "title"),
        name: parse_movie_field(object, "name"),
        overview: parse_movie_field(object, "overview"),
        poster_path: parse_movie_field(object, "posterPath"),
        release_date: parse_movie_field(object, "releaseDate"),
        first_air_date: parse_movie_field(object, "firstAirDate"),
        vote_average: parse_movie_field(object, "voteAverage"),
        vote_count: parse_movie_field(object, "voteCount"),
        runtime: parse_movie_field(object, "runtime"),
        tagline: parse_movie_field(object, "tagline"),
        budget: parse_movie_field(object, "budget"),
        revenue: parse_movie_field(object, "revenue"),
        genres: parse_movie_field(object, "genres").unwrap_or_default(),
        production_companies: parse_movie_field(object, "productionCompanies").unwrap_or_default(),
        credits: parse_movie_field(object, "credits"),
        related_videos: parse_movie_field(object, "relatedVideos").unwrap_or_default(),
        keywords,
        homepage: parse_movie_field(object, "homepage"),
        ratings: None,
        media_info: parse_movie_field(object, "mediaInfo"),
        seasons: parse_movie_field(object, "seasons").unwrap_or_default(),
        request_info: None,
    })
}

fn parse_tv_media(value: Value, id: i64) -> Result<SeerrMedia> {
    let mut value = value;
    if let Some(object) = value.as_object_mut()
        && !object.contains_key("id")
    {
        object.insert("id".into(), json!(id));
    }
    parse_movie_media(value).context("Could not read Seerr TV details")
}

fn parse_movie_field<T: DeserializeOwned>(
    object: &serde_json::Map<String, Value>,
    key: &str,
) -> Option<T> {
    object
        .get(key)
        .cloned()
        .and_then(|value| serde_json::from_value(value).ok())
}

fn value_as_i64(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_str().and_then(|value| value.parse().ok()))
}

fn parse_requests(value: Value) -> Result<Vec<SeerrMedia>> {
    let entries = value
        .get("results")
        .or_else(|| value.get("data"))
        .and_then(Value::as_array)
        .or_else(|| value.as_array())
        .ok_or_else(|| anyhow!("Seerr returned an unexpected request response"))?;
    entries
        .iter()
        .map(|entry| {
            let media = entry
                .get("media")
                .ok_or_else(|| anyhow!("Seerr request is missing its media"))?;
            let id = media
                .get("tmdbId")
                .filter(|id| !id.is_null())
                .or_else(|| media.get("id"))
                .cloned()
                .ok_or_else(|| anyhow!("Seerr request is missing its media ID"))?;
            let mut normalized = media.clone();
            let media_status = media
                .get("status")
                .and_then(Value::as_u64)
                .and_then(|status| u8::try_from(status).ok());
            if let Some(object) = normalized.as_object_mut() {
                object.insert("id".into(), id);
            }
            let mut media: SeerrMedia =
                serde_json::from_value(normalized).context("Could not read Seerr request media")?;
            media.request_info = Some(SeerrRequestInfo {
                id: entry
                    .get("id")
                    .and_then(value_as_i64)
                    .ok_or_else(|| anyhow!("Seerr request is missing its request ID"))?,
                status: entry
                    .get("status")
                    .and_then(Value::as_u64)
                    .and_then(|status| u8::try_from(status).ok()),
                requested_by: entry
                    .pointer("/requestedBy/displayName")
                    .or_else(|| entry.pointer("/requestedBy/username"))
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            });
            if media.media_info.is_none() {
                media.media_info = Some(SeerrMediaInfo {
                    status: media_status.or(Some(2)),
                });
            }
            Ok(media)
        })
        .collect()
}

impl SeerrMedia {
    pub fn display_title(&self) -> &str {
        self.title
            .as_deref()
            .filter(|title| !title.trim().is_empty())
            .or_else(|| self.name.as_deref().filter(|name| !name.trim().is_empty()))
            .unwrap_or("Untitled")
    }

    pub fn year(&self) -> Option<&str> {
        self.release_date
            .as_deref()
            .or(self.first_air_date.as_deref())
            .and_then(|date| date.get(..4))
    }

    pub fn request_status(&self) -> Option<&'static str> {
        match self.media_info.as_ref().and_then(|info| info.status) {
            Some(2) => Some("Requested"),
            Some(3) => Some("Downloading"),
            Some(4) => Some("Partially available"),
            Some(5..) => Some("In library"),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::{
        SeerrDiscoverFilters, SeerrMedia, SeerrQuickConnect, SeerrRecommendationSeed,
        SeerrSeasonSelection, SeerrService, append_unique_requests, discover_query,
        jellyfin_login_payload, merge_request_details, parse_movie_media, parse_request_details,
        parse_requests, parse_tv_media, request_payload, search_url,
    };

    #[test]
    fn jellyfin_login_uses_the_configured_server() {
        assert_eq!(
            jellyfin_login_payload("viewer", "secret"),
            serde_json::json!({
                "username": "viewer",
                "password": "secret"
            })
        );
    }

    #[test]
    fn restores_a_remembered_seerr_session() {
        let cookie = "connect.sid=session-value; Path=/; HttpOnly";
        let service = SeerrService::new(Some(cookie), Some("viewer"))
            .expect("Seerr client should restore saved session data");

        assert_eq!(service.signed_in_as().as_deref(), Some("viewer"));
        assert_eq!(service.session_cookie().as_deref(), Some(cookie));
    }

    #[test]
    fn reads_seerr_quick_connect_responses() {
        let quick_connect: SeerrQuickConnect = serde_json::from_value(serde_json::json!({
            "code": "123456",
            "secret": "0123456789abcdef"
        }))
        .expect("Seerr Quick Connect response should deserialize");
        assert_eq!(quick_connect.code, "123456");
        assert_eq!(quick_connect.secret, "0123456789abcdef");
    }

    #[test]
    fn recommendations_use_seerr_media_routes() {
        assert_eq!(
            SeerrRecommendationSeed::Movie(12).endpoint(),
            "movie/12/recommendations"
        );
        assert_eq!(
            SeerrRecommendationSeed::Tv(34).endpoint(),
            "tv/34/recommendations"
        );
        assert_eq!(
            SeerrRecommendationSeed::Tv(34).similar_endpoint(),
            "tv/34/similar"
        );
    }

    #[test]
    fn reads_search_media_ids_and_dates() {
        let media: SeerrMedia = serde_json::from_value(serde_json::json!({
            "id": "123",
            "mediaType": "tv",
            "name": "Example Series",
            "firstAirDate": "2025-09-01"
        }))
        .expect("Seerr media response should deserialize");

        assert_eq!(media.id, 123);
        assert_eq!(media.display_title(), "Example Series");
        assert_eq!(media.year(), Some("2025"));
        assert_eq!(media.media_type.as_deref(), Some("tv"));
    }

    #[test]
    fn reads_tv_seasons_from_details() {
        let media = parse_tv_media(
            serde_json::json!({
                "id": 123,
                "name": "Example Series",
                "keywords": [{ "id": 9, "name": "space opera" }],
                "seasons": [
                    { "seasonNumber": 1, "name": "Season 1", "episodeCount": 10 },
                    { "seasonNumber": 2, "name": "Season 2", "episodeCount": 8 }
                ]
            }),
            123,
        )
        .expect("Seerr TV details should deserialize");

        assert_eq!(media.seasons.len(), 2);
        assert_eq!(media.seasons[0].season_number, 1);
        assert_eq!(media.seasons[1].episode_count, Some(8));
        assert_eq!(media.keywords.unwrap().keywords[0].name, "space opera");
    }

    #[test]
    fn search_url_encodes_spaces_and_special_characters_as_one_query() {
        let url = search_url("  The Matrix: Resurrections & Dune #2/édition  ")
            .expect("Seerr search URL should be valid");
        let query = url
            .query_pairs()
            .find(|(key, _)| key == "query")
            .expect("search query should be present");

        assert_eq!(query.1, "The Matrix: Resurrections & Dune #2/édition");
        assert!(url.query().unwrap().contains("%20"));
        assert!(url.query().unwrap().contains("%26"));
        assert!(url.query().unwrap().contains("%23"));
    }

    #[test]
    fn discover_query_maps_filters_for_movies_and_series() {
        let filters = SeerrDiscoverFilters {
            genres: vec![18, 28, 18],
            year_from: Some(2010),
            year_to: Some(2020),
            keywords: vec![9, 5, 9],
            certification: Some("PG-13".into()),
            certification_country: Some("US".into()),
            original_language: Some("en".into()),
        };
        let movie_query = discover_query("movie", 2, &filters, "popularity.desc")
            .expect("movie discover query should be built");
        let series_query = discover_query("tv", 3, &filters, "first_air_date.desc")
            .expect("series discover query should be built");

        assert!(movie_query.contains(&("genre".into(), "18,28".into())));
        assert!(movie_query.contains(&("keywords".into(), "5,9".into())));
        assert!(movie_query.contains(&("primaryReleaseDateGte".into(), "2010-01-01".into())));
        assert!(movie_query.contains(&("primaryReleaseDateLte".into(), "2020-12-31".into())));
        assert!(movie_query.contains(&("certification".into(), "PG-13".into())));
        assert!(movie_query.contains(&("certificationCountry".into(), "US".into())));
        assert!(movie_query.contains(&("language".into(), "en".into())));
        assert!(series_query.contains(&("firstAirDateGte".into(), "2010-01-01".into())));
        assert!(series_query.contains(&("firstAirDateLte".into(), "2020-12-31".into())));
    }

    #[test]
    fn tv_request_payload_supports_all_or_selected_seasons() {
        assert_eq!(
            request_payload("tv", 123, Some(SeerrSeasonSelection::All))
                .expect("all-season request should build"),
            serde_json::json!({
                "mediaType": "tv",
                "mediaId": 123,
                "is4k": false,
                "seasons": "all"
            })
        );
        assert_eq!(
            request_payload(
                "tv",
                123,
                Some(SeerrSeasonSelection::Selected(vec![3, 1, 3]))
            )
            .expect("selected-season request should build"),
            serde_json::json!({
                "mediaType": "tv",
                "mediaId": 123,
                "is4k": false,
                "seasons": [1, 3]
            })
        );
    }

    #[test]
    fn reads_movie_detail_metadata_from_seerr_shape() {
        let media: SeerrMedia = serde_json::from_value(serde_json::json!({
            "id": 123,
            "title": "Example Movie",
            "releaseDate": "2025-09-01",
            "credits": {
                "cast": [{ "name": "Actor", "character": "Hero" }],
                "crew": [{ "name": "Director", "job": "Director" }]
            },
            "relatedVideos": [{
                "url": "https://www.youtube.com/watch?v=abc",
                "key": "abc",
                "name": "Official Trailer",
                "type": "Trailer"
            }],
            "productionCompanies": [{ "name": "Example Studios" }]
        }))
        .expect("Seerr movie details should deserialize");

        assert_eq!(media.display_title(), "Example Movie");
        assert_eq!(media.related_videos.len(), 1);
        assert_eq!(media.related_videos[0].r#type.as_deref(), Some("Trailer"));
        assert_eq!(
            media.credits.as_ref().unwrap().cast[0].character.as_deref(),
            Some("Hero")
        );
        assert_eq!(media.production_companies[0].name, "Example Studios");
    }

    #[test]
    fn reads_wrapped_movie_details_using_tmdb_id() {
        let media = parse_movie_media(serde_json::json!({
            "tmdbId": 123,
            "title": "Wrapped Movie",
            "budget": 1000
        }))
        .expect("wrapped movie details should deserialize");

        assert_eq!(media.id, 123);
        assert_eq!(media.display_title(), "Wrapped Movie");
        assert_eq!(media.budget, Some(1000));
    }

    #[test]
    fn keeps_movie_details_when_optional_blocks_are_variant_shaped() {
        let media = parse_movie_media(serde_json::json!({
            "id": 123,
            "title": "Variant Movie",
            "credits": { "cast": null, "crew": [{ "name": "Director", "job": "Director" }] },
            "keywords": [{ "name": "adventure" }],
            "mediaInfo": { "status": "AVAILABLE" }
        }))
        .expect("variant movie details should deserialize");

        assert_eq!(media.display_title(), "Variant Movie");
        assert_eq!(media.credits.unwrap().crew.len(), 1);
        assert_eq!(media.keywords.unwrap().keywords.len(), 1);
        assert_eq!(media.media_info.unwrap().status, Some(5));
    }

    #[test]
    fn reads_genre_slider_items() {
        let genres: Vec<super::SeerrGenre> = serde_json::from_value(serde_json::json!([
            { "id": 28, "name": "Action", "backdrops": ["/backdrop.jpg"] }
        ]))
        .expect("Seerr genre slider response should deserialize");

        assert_eq!(genres.len(), 1);
        assert_eq!(genres[0].id, 28);
        assert_eq!(genres[0].name, "Action");
    }

    #[test]
    fn reads_discover_page_metadata_and_results() {
        let page: super::SeerrDiscoverPage = serde_json::from_value(serde_json::json!({
            "page": 2,
            "totalPages": 8,
            "results": [{ "id": 42, "title": "More Films" }]
        }))
        .expect("Seerr discover response should deserialize");

        assert_eq!(page.page, 2);
        assert_eq!(page.total_pages, 8);
        assert_eq!(page.results[0].id, 42);
    }

    #[test]
    fn distinguishes_pending_requests_from_available_media() {
        let mut media: SeerrMedia = serde_json::from_value(serde_json::json!({
            "id": 4,
            "mediaType": "movie",
            "mediaInfo": { "status": 2 }
        }))
        .expect("Seerr media response should deserialize");

        assert_eq!(media.request_status(), Some("Requested"));
        media.media_info.as_mut().unwrap().status = Some(3);
        assert_eq!(media.request_status(), Some("Downloading"));
        media.media_info.as_mut().unwrap().status = Some(4);
        assert_eq!(media.request_status(), Some("Partially available"));
        media.media_info.as_mut().unwrap().status = Some(5);
        assert_eq!(media.request_status(), Some("In library"));
        media.media_info.as_mut().unwrap().status = Some(1);
        assert_eq!(media.request_status(), None);
    }

    #[test]
    fn reads_requested_media_and_download_status_from_request_records() {
        let media = parse_requests(serde_json::json!({
            "results": [{
                "id": 910,
                "status": 1,
                "requestedBy": { "username": "viewer" },
                "media": {
                    "tmdbId": 81,
                    "mediaType": "tv",
                    "name": "In progress",
                    "status": 3,
                    "posterPath": "/poster.jpg"
                }
            }]
        }))
        .expect("Seerr request response should deserialize");

        assert_eq!(media.len(), 1);
        assert_eq!(media[0].id, 81);
        assert_eq!(media[0].request_status(), Some("Downloading"));
        let request = media[0]
            .request_info
            .as_ref()
            .expect("request metadata should be retained");
        assert_eq!(request.id, 910);
        assert_eq!(request.status_label(), Some("Pending approval"));
        assert_eq!(request.requested_by.as_deref(), Some("viewer"));
    }

    #[test]
    fn request_history_deduplicates_by_request_id_not_media_id() {
        let mut requests = parse_requests(serde_json::json!({
            "results": [{
                "id": 910,
                "status": 1,
                "media": { "tmdbId": 81, "mediaType": "movie", "title": "Same movie" }
            }]
        }))
        .expect("first request page should parse");
        let mut seen_request_ids = requests
            .iter()
            .filter_map(|request| request.request_info.as_ref().map(|info| info.id))
            .collect::<HashSet<_>>();
        let next_page = parse_requests(serde_json::json!({
            "results": [
                {
                    "id": 911,
                    "status": 2,
                    "media": { "tmdbId": 81, "mediaType": "movie", "title": "Same movie" }
                },
                {
                    "id": 910,
                    "status": 1,
                    "media": { "tmdbId": 81, "mediaType": "movie", "title": "Same movie" }
                }
            ]
        }))
        .expect("next request page should parse");

        let added = append_unique_requests(&mut requests, next_page, &mut seen_request_ids);

        assert_eq!(added, 1);
        assert_eq!(requests.len(), 2);
        assert_eq!(
            requests
                .iter()
                .filter_map(|request| request.request_info.as_ref().map(|info| info.id))
                .collect::<Vec<_>>(),
            vec![910, 911]
        );
    }

    #[test]
    fn request_details_keep_request_status_and_fill_missing_metadata() {
        let requested: SeerrMedia = serde_json::from_value(serde_json::json!({
            "id": 81,
            "mediaType": "tv",
            "mediaInfo": { "status": 3 }
        }))
        .expect("request should deserialize");
        let details: SeerrMedia = serde_json::from_value(serde_json::json!({
            "id": 81,
            "name": "In progress",
            "overview": "A full synopsis.",
            "posterPath": "/poster.jpg",
            "voteAverage": 8.3
        }))
        .expect("details should deserialize");

        let media = merge_request_details(requested, details);
        assert_eq!(media.display_title(), "In progress");
        assert_eq!(media.request_status(), Some("Downloading"));
        assert_eq!(media.vote_average, Some(8.3));
    }

    #[test]
    fn parses_request_details_with_array_shaped_keywords() {
        let media = parse_request_details(
            serde_json::json!({
                "id": 81,
                "mediaType": "movie",
                "title": "The Example",
                "keywords": [{ "id": 12, "name": "space opera" }]
            }),
            81,
        )
        .expect("Seerr request details should support array-shaped keywords");

        assert_eq!(media.display_title(), "The Example");
        assert_eq!(media.keywords.unwrap().keywords[0].name, "space opera");
    }
}
