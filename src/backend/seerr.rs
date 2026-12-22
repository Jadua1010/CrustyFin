use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, anyhow, bail};
use futures::future::try_join_all;
use reqwest::{cookie::Jar, header::SET_COOKIE};
use serde::Deserialize;
use serde_json::{Value, json};

use super::SEERR_URL;

#[derive(Clone)]
pub struct SeerrService {
    client: reqwest::Client,
    account: Arc<Mutex<Option<String>>>,
    session_cookie: Arc<Mutex<Option<String>>>,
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
    pub media_info: Option<SeerrMediaInfo>,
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
pub struct SeerrMediaInfo {
    #[serde(default)]
    pub status: Option<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SeerrRecommendationSeed {
    Movie(i64),
    Tv(i64),
}

impl SeerrRecommendationSeed {
    fn endpoint(self) -> String {
        match self {
            Self::Movie(id) => format!("movie/{id}/recommendations"),
            Self::Tv(id) => format!("tv/{id}/recommendations"),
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
        genre: Option<i64>,
        sort_by: &str,
    ) -> Result<SeerrDiscoverPage> {
        let endpoint = match media_type {
            "movie" => "discover/movies",
            "tv" => "discover/tv",
            _ => bail!("Unsupported Seerr category"),
        };
        let page = page.to_string();
        let genre_id = genre.map(|id| id.to_string());
        let mut query = vec![("page", page.as_str()), ("sortBy", sort_by)];
        if let Some(genre_id) = genre_id.as_deref() {
            query.push(("genre", genre_id));
        }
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

    pub async fn search(&self, query: &str) -> Result<Vec<SeerrMedia>> {
        self.get_results("search", &[("query", query), ("page", "1")])
            .await
    }

    pub async fn requests(&self) -> Result<Vec<SeerrMedia>> {
        let value = self
            .get_value(
                "request",
                &[
                    ("take", "50"),
                    ("skip", "0"),
                    ("filter", "all"),
                    ("sort", "added"),
                ],
            )
            .await?;
        let requests = parse_requests(value)?;
        try_join_all(requests.into_iter().map(|requested| async move {
            let media_type = requested.media_type.as_deref().unwrap_or("movie");
            anyhow::ensure!(
                matches!(media_type, "movie" | "tv"),
                "Seerr returned an unsupported request media type"
            );
            let value = self
                .get_value(&format!("{media_type}/{}", requested.id), &[])
                .await?;
            let value = value.get("media").cloned().unwrap_or(value);
            let details: SeerrMedia = serde_json::from_value(value)
                .context("Could not read Seerr request media details")?;
            let details = merge_request_details(requested, details);
            anyhow::ensure!(
                details.display_title() != "Untitled",
                "Seerr returned no title for a requested item"
            );
            Ok(details)
        }))
        .await
    }

    pub async fn request_media(&self, media: &SeerrMedia) -> Result<()> {
        let media_type = media.media_type.as_deref().unwrap_or("movie");
        anyhow::ensure!(
            matches!(media_type, "movie" | "tv"),
            "Seerr returned an unsupported media type"
        );
        let response = self
            .client
            .post(format!("{SEERR_URL}/api/v1/request"))
            .json(&json!({
                "mediaType": media_type,
                "mediaId": media.id,
                "is4k": false
            }))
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

fn merge_request_details(requested: SeerrMedia, mut details: SeerrMedia) -> SeerrMedia {
    details.media_type = details.media_type.or(requested.media_type);
    details.title = details.title.or(requested.title);
    details.name = details.name.or(requested.name);
    details.overview = details.overview.or(requested.overview);
    details.poster_path = details.poster_path.or(requested.poster_path);
    details.release_date = details.release_date.or(requested.release_date);
    details.first_air_date = details.first_air_date.or(requested.first_air_date);
    details.vote_average = details.vote_average.or(requested.vote_average);
    if details
        .media_info
        .as_ref()
        .and_then(|info| info.status)
        .is_none()
    {
        details.media_info = requested.media_info;
    }
    details
}

fn jellyfin_login_payload(username: &str, password: &str) -> Value {
    json!({
        "username": username,
        "password": password
    })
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
    use super::{
        SeerrMedia, SeerrQuickConnect, SeerrRecommendationSeed, SeerrService,
        jellyfin_login_payload, merge_request_details, parse_requests,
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
                "status": 1,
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
}
