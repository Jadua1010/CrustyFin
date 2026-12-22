use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, anyhow, bail};
use reqwest::cookie::Jar;
use serde::Deserialize;
use serde_json::{Value, json};

use super::SEERR_URL;

#[derive(Clone)]
pub struct SeerrService {
    client: reqwest::Client,
    account: Arc<Mutex<Option<String>>>,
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
pub struct SeerrMediaInfo {
    #[serde(default)]
    pub status: Option<u8>,
}

#[derive(Debug, Clone)]
pub struct SeerrAccount {
    pub name: String,
}

impl SeerrService {
    pub fn new() -> Result<Self> {
        let jar = Arc::new(Jar::default());
        let client = reqwest::Client::builder()
            .cookie_provider(jar)
            .build()
            .context("Could not create the Seerr connection")?;
        Ok(Self {
            client,
            account: Arc::new(Mutex::new(None)),
        })
    }

    pub async fn login(&self, username: &str, password: &str) -> Result<SeerrAccount> {
        let response = self
            .client
            .post(format!("{SEERR_URL}/api/v1/auth/jellyfin"))
            .json(&json!({
                "username": username,
                "password": password,
                "hostname": "play.jaduastudios.com",
                "port": 8096,
                "useSsl": false,
                "urlBase": ""
            }))
            .send()
            .await
            .context("Could not reach Jadua Media requests")?;
        let value = read_json(response).await?;
        let name = value
            .pointer("/user/displayName")
            .or_else(|| value.pointer("/user/username"))
            .or_else(|| value.pointer("/displayName"))
            .or_else(|| value.pointer("/username"))
            .and_then(Value::as_str)
            .unwrap_or(username)
            .to_string();
        let account = SeerrAccount { name };
        if let Ok(mut signed_in_as) = self.account.lock() {
            *signed_in_as = Some(account.name.clone());
        }
        Ok(account)
    }

    pub fn signed_in_as(&self) -> Option<String> {
        self.account.lock().ok().and_then(|name| name.clone())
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
        Ok(())
    }

    pub async fn discover(&self, media_type: &str) -> Result<Vec<SeerrMedia>> {
        let endpoint = match media_type {
            "movie" => "discover/movies",
            "tv" => "discover/tv",
            _ => bail!("Unsupported Seerr category"),
        };
        let mut results = self.get_results(endpoint, &[]).await?;
        for media in &mut results {
            media
                .media_type
                .get_or_insert_with(|| media_type.to_string());
        }
        Ok(results)
    }

    pub async fn recommendations(&self) -> Result<Vec<SeerrMedia>> {
        let (movies, shows) = tokio::try_join!(
            self.get_results("recommendations/movies", &[("filter", "all")]),
            self.get_results("recommendations/tv", &[("filter", "all")])
        )?;
        let mut results = movies
            .into_iter()
            .map(|mut media| {
                media.media_type.get_or_insert_with(|| "movie".into());
                media
            })
            .collect::<Vec<_>>();
        results.extend(shows.into_iter().map(|mut media| {
            media.media_type.get_or_insert_with(|| "tv".into());
            media
        }));
        Ok(results)
    }

    pub async fn search(&self, query: &str) -> Result<Vec<SeerrMedia>> {
        self.get_results("search", &[("query", query), ("page", "1")])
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
        let response = self
            .client
            .get(format!("{SEERR_URL}/api/v1/{endpoint}"))
            .query(query)
            .send()
            .await
            .with_context(|| format!("Could not load Seerr {endpoint}"))?;
        let value = read_json(response).await?;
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

impl SeerrMedia {
    pub fn display_title(&self) -> &str {
        self.title
            .as_deref()
            .or(self.name.as_deref())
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
            Some(2..=4) => Some("Already requested"),
            Some(5..) => Some("In library"),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::SeerrMedia;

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
    fn distinguishes_pending_requests_from_available_media() {
        let mut media: SeerrMedia = serde_json::from_value(serde_json::json!({
            "id": 4,
            "mediaType": "movie",
            "mediaInfo": { "status": 2 }
        }))
        .expect("Seerr media response should deserialize");

        assert_eq!(media.request_status(), Some("Already requested"));
        media.media_info.as_mut().unwrap().status = Some(5);
        assert_eq!(media.request_status(), Some("In library"));
        media.media_info.as_mut().unwrap().status = Some(1);
        assert_eq!(media.request_status(), None);
    }
}
