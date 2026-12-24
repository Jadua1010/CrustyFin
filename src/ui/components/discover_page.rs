//! Seerr-backed page for browsing titles and managing requests.

use std::collections::HashSet;

use gpui::{
    AppContext, Context, CursorStyle, Entity, Focusable, Hsla, IntoElement, ObjectFit,
    SharedString, SharedUri, Subscription, Window, div, img, prelude::*, px,
};

use crate::backend::seerr::{
    SeerrDiscoverFilters, SeerrGenre, SeerrKeyword, SeerrMedia, SeerrRecommendationSeed,
    SeerrSeasonSelection, SeerrService, SeerrVideo,
};
use crate::ui::app_state::CrustyFinState;
use crate::ui::icons::{IconName, icon, spinner};
use crate::ui::theme::{DisplayMetrics, colors, hover_glow, lerp_hsla, radii};
use crate::ui::transitions;
use crate::ui::widgets::text_input::{TextInput, TextInputEvent};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SeerrTab {
    Movies,
    Series,
    Recommendations,
    Requests,
    Search,
}

impl SeerrTab {
    fn label(self) -> &'static str {
        match self {
            Self::Movies => "Movies",
            Self::Series => "Series",
            Self::Recommendations => "For you",
            Self::Requests => "Requests",
            Self::Search => "Search",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SeerrSort {
    Popularity,
    Rating,
    Year,
}

impl SeerrSort {
    fn label(self) -> &'static str {
        match self {
            Self::Popularity => "Popularity",
            Self::Rating => "Rating",
            Self::Year => "Year",
        }
    }

    fn sort_by(self, tab: SeerrTab) -> &'static str {
        match (self, tab) {
            (Self::Popularity, _) => "popularity.desc",
            (Self::Rating, _) => "vote_average.desc",
            (Self::Year, SeerrTab::Series) => "first_air_date.desc",
            (Self::Year, _) => "primary_release_date.desc",
        }
    }
}

pub struct SeerrPage {
    app_state: Entity<CrustyFinState>,
    service: Option<SeerrService>,
    username_input: Entity<TextInput>,
    password_input: Entity<TextInput>,
    search_input: Entity<TextInput>,
    year_from_input: Entity<TextInput>,
    year_to_input: Entity<TextInput>,
    keyword_input: Entity<TextInput>,
    original_language_input: Entity<TextInput>,
    certification_country_input: Entity<TextInput>,
    tab: SeerrTab,
    results: Vec<SeerrMedia>,
    loaded_page: u32,
    total_pages: u32,
    loading_more: bool,
    genres: Vec<SeerrGenre>,
    genres_for: Option<SeerrTab>,
    selected_genres: HashSet<i64>,
    applied_filters: SeerrDiscoverFilters,
    filter_panel_open: bool,
    selected_keywords: Vec<SeerrKeyword>,
    keyword_results: Vec<SeerrKeyword>,
    keyword_error: Option<String>,
    keyword_search_epoch: u64,
    selected_certification: Option<String>,
    keyword_loading: bool,
    selected_sort: SeerrSort,
    signed_in_as: Option<String>,
    quick_connect_status: Option<String>,
    loading: bool,
    error: Option<String>,
    requesting_id: Option<i64>,
    reviewing_request_id: Option<i64>,
    requested_ids: HashSet<i64>,
    selected_media: Option<SeerrMedia>,
    selected_media_error: Option<String>,
    selected_media_loading: bool,
    season_request_open: bool,
    season_request_all: bool,
    selected_seasons: Vec<i64>,
    recommendation_seed: Option<SeerrRecommendationSeed>,
    pending_recommendation_seed: Option<SeerrRecommendationSeed>,
    movie_recommendations: Vec<SeerrMedia>,
    movie_similar: Vec<SeerrMedia>,
    movie_recommendations_loading: bool,
    remember_session: bool,
    show_password_login: bool,
    request_epoch: u64,
    auth_attempted_session: Option<String>,
    _subs: Vec<Subscription>,
}

#[derive(Debug, Clone, Default)]
pub struct SeerrMovieRecommendations {
    pub recommendations: Vec<SeerrMedia>,
    pub similar: Vec<SeerrMedia>,
    pub requested_ids: HashSet<i64>,
    pub loading: bool,
}

impl SeerrPage {
    pub fn new(app_state: Entity<CrustyFinState>, cx: &mut Context<Self>) -> Self {
        let username = app_state
            .read(cx)
            .active_session
            .as_ref()
            .map(|session| session.username.clone())
            .unwrap_or_default();
        let username_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_initial_value(username)
                .with_placeholder("Jellyfin username")
        });
        let password_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder("Jellyfin password")
                .password(true)
        });
        let search_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder("Search films and series, including titles not in your library")
        });
        let year_from_input = cx.new(|cx| TextInput::new(cx).with_placeholder("Start year"));
        let year_to_input = cx.new(|cx| TextInput::new(cx).with_placeholder("End year"));
        let keyword_input = cx.new(|cx| TextInput::new(cx).with_placeholder("Search keywords"));
        let original_language_input = cx.new(|cx| TextInput::new(cx).with_placeholder("e.g. en"));
        let certification_country_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_initial_value("US")
                .with_placeholder("e.g. US")
        });

        let sub_login = cx.subscribe(&password_input, |this, _, event: &TextInputEvent, cx| {
            if matches!(event, TextInputEvent::Submit(_)) {
                this.login(cx);
            }
        });
        let sub_search = cx.subscribe(&search_input, |this, _, event: &TextInputEvent, cx| {
            if matches!(event, TextInputEvent::Submit(_)) {
                this.search(cx);
            }
        });
        let sub_keyword = cx.subscribe(&keyword_input, |this, _, event: &TextInputEvent, cx| {
            if matches!(event, TextInputEvent::Submit(_)) {
                this.search_keywords(cx);
            }
        });

        let (service, error, signed_in_as, remember_session) = {
            let state = app_state.read(cx);
            let service = state.seerr.clone();
            let error = state.seerr_init_error.clone();
            let signed_in_as = service.as_ref().and_then(SeerrService::signed_in_as);
            let remember_session = service
                .as_ref()
                .and_then(SeerrService::session_cookie)
                .is_some();
            (service, error, signed_in_as, remember_session)
        };
        let mut page = Self {
            app_state,
            service,
            username_input,
            password_input,
            search_input,
            year_from_input,
            year_to_input,
            keyword_input,
            original_language_input,
            certification_country_input,
            tab: SeerrTab::Movies,
            results: Vec::new(),
            loaded_page: 0,
            total_pages: 0,
            loading_more: false,
            genres: Vec::new(),
            genres_for: None,
            selected_genres: HashSet::new(),
            applied_filters: SeerrDiscoverFilters::default(),
            filter_panel_open: false,
            selected_keywords: Vec::new(),
            keyword_results: Vec::new(),
            keyword_error: None,
            keyword_search_epoch: 0,
            selected_certification: None,
            keyword_loading: false,
            selected_sort: SeerrSort::Popularity,
            signed_in_as,
            quick_connect_status: None,
            loading: false,
            error,
            requesting_id: None,
            reviewing_request_id: None,
            requested_ids: HashSet::new(),
            selected_media: None,
            selected_media_error: None,
            selected_media_loading: false,
            season_request_open: false,
            season_request_all: true,
            selected_seasons: Vec::new(),
            recommendation_seed: None,
            pending_recommendation_seed: None,
            movie_recommendations: Vec::new(),
            movie_similar: Vec::new(),
            movie_recommendations_loading: false,
            remember_session,
            show_password_login: false,
            request_epoch: 0,
            auth_attempted_session: None,
            _subs: vec![sub_login, sub_search, sub_keyword],
        };
        if page.signed_in_as.is_some() {
            page.load_tab(SeerrTab::Movies, cx);
        } else {
            page.start_quick_connect(cx);
        }
        page
    }

    fn login(&mut self, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        self.show_password_login = true;
        self.quick_connect_status = None;
        let username = self.username_input.read(cx).text().trim().to_string();
        let password = self.password_input.read(cx).text().to_string();
        self.password_input.update(cx, |input, cx| input.clear(cx));
        if username.is_empty() || password.is_empty() {
            self.error = Some("Enter your Jellyfin username and password.".into());
            cx.notify();
            return;
        }
        let Some(service) = self.service.clone() else {
            self.error = Some("The Seerr connection could not be initialized.".into());
            cx.notify();
            return;
        };
        let cache = self.app_state.read(cx).cache.clone();
        let remember_session = self.remember_session;
        self.loading = true;
        self.error = None;
        let epoch = self.begin_request();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = crate::tokio_rt::run_tokio(async move {
                let account = service.login(&username, &password).await?;
                if remember_session {
                    let cookie = service.session_cookie().ok_or_else(|| {
                        anyhow::anyhow!("Seerr did not provide a session cookie to remember")
                    })?;
                    cache.set_setting("seerr_session_cookie", &cookie)?;
                    cache.set_setting("seerr_username", &account.name)?;
                } else {
                    cache.delete_setting("seerr_session_cookie")?;
                    cache.delete_setting("seerr_username")?;
                }
                anyhow::Ok(account)
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                if this.request_epoch != epoch {
                    return;
                }
                this.loading = false;
                match result {
                    Ok(account) => {
                        this.signed_in_as = Some(account.name);
                        this.tab = SeerrTab::Movies;
                        this.error = None;
                        this.load_tab(SeerrTab::Movies, cx);
                        this.retry_pending_recommendations(cx);
                    }
                    Err(error) => this.error = Some(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn show_alternate_login(&mut self, cx: &mut Context<Self>) {
        self.show_password_login = true;
        self.error = None;
        self.quick_connect_status = None;
        cx.notify();
    }

    fn use_current_jellyfin_session(&mut self, cx: &mut Context<Self>) {
        self.show_password_login = false;
        self.password_input.update(cx, |input, cx| input.clear(cx));
        self.start_quick_connect(cx);
    }

    fn start_quick_connect(&mut self, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        let (service, jellyfin, session, cache) = {
            let state = self.app_state.read(cx);
            (
                state.seerr.clone(),
                state.jellyfin.clone(),
                state.active_session.clone(),
                state.cache.clone(),
            )
        };
        let Some(service) = service else {
            self.error = Some("The Seerr connection could not be initialized.".into());
            cx.notify();
            return;
        };
        let Some(session) = session else {
            self.error = Some("Sign in to Jellyfin first to use your current session.".into());
            cx.notify();
            return;
        };
        self.auth_attempted_session = Some(format!("{}:{}", session.server_url, session.user_id));
        self.password_input.update(cx, |input, cx| input.clear(cx));
        let remember_session = self.remember_session;
        self.loading = true;
        self.quick_connect_status =
            Some("Approving with your signed-in Jellyfin session...".into());
        self.error = None;
        let epoch = self.begin_request();
        cx.notify();

        cx.spawn(async move |this, cx| {
            let initiated = crate::tokio_rt::run_tokio(async move {
                let quick_connect = service.quick_connect_initiate().await?;
                jellyfin
                    .quick_connect_authorize(
                        &session.server_url,
                        &session.token,
                        &quick_connect.code,
                    )
                    .await?;
                let account = service
                    .quick_connect_authenticate(&quick_connect.secret)
                    .await?;
                if remember_session {
                    let cookie = service.session_cookie().ok_or_else(|| {
                        anyhow::anyhow!("Seerr did not provide a session cookie to remember")
                    })?;
                    cache.set_setting("seerr_session_cookie", &cookie)?;
                    cache.set_setting("seerr_username", &account.name)?;
                } else {
                    cache.delete_setting("seerr_session_cookie")?;
                    cache.delete_setting("seerr_username")?;
                }
                anyhow::Ok(account)
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                if this.request_epoch != epoch {
                    return;
                }
                this.loading = false;
                this.quick_connect_status = None;
                match initiated {
                    Ok(account) => {
                        this.signed_in_as = Some(account.name);
                        this.tab = SeerrTab::Movies;
                        this.error = None;
                        this.load_tab(SeerrTab::Movies, cx);
                        this.retry_pending_recommendations(cx);
                    }
                    Err(error) => this.error = Some(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn select_tab(&mut self, tab: SeerrTab, cx: &mut Context<Self>) {
        self.tab = tab;
        self.error = None;
        self.results.clear();
        if tab == SeerrTab::Search {
            self.begin_request();
            self.loading = false;
            self.loaded_page = 0;
            self.total_pages = 0;
            self.loading_more = false;
            cx.notify();
            return;
        }
        self.load_tab(tab, cx);
    }

    fn load_tab(&mut self, tab: SeerrTab, cx: &mut Context<Self>) {
        let Some(service) = self.service.clone() else {
            return;
        };
        let media_type = match tab {
            SeerrTab::Movies => Some("movie"),
            SeerrTab::Series => Some("tv"),
            _ => None,
        };
        let load_genres = media_type.is_some() && self.genres_for != Some(tab);
        if load_genres {
            self.genres.clear();
            self.selected_genres.clear();
            self.applied_filters.genres.clear();
            self.genres_for = None;
        }
        let filters = self.applied_filters.clone();
        let sort_by = self.selected_sort.sort_by(tab);
        let recommendation_seeds = if tab == SeerrTab::Recommendations {
            self.recommendation_seeds(cx)
        } else {
            Vec::new()
        };
        self.loaded_page = 0;
        self.total_pages = 0;
        self.loading_more = false;
        self.loading = true;
        self.error = None;
        let epoch = self.begin_request();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = crate::tokio_rt::run_tokio(async move {
                let genres = async {
                    match (media_type, load_genres) {
                        (Some(media_type), true) => Some(service.discover_genres(media_type).await),
                        _ => None,
                    }
                };
                let results = async {
                    match tab {
                        SeerrTab::Movies => service
                            .discover("movie", 1, &filters, sort_by)
                            .await
                            .map(|page| (page.results, Some((page.page, page.total_pages)))),
                        SeerrTab::Series => service
                            .discover("tv", 1, &filters, sort_by)
                            .await
                            .map(|page| (page.results, Some((page.page, page.total_pages)))),
                        SeerrTab::Recommendations => service
                            .recommendations(&recommendation_seeds)
                            .await
                            .map(|results| (results, None)),
                        SeerrTab::Requests => {
                            service.requests().await.map(|results| (results, None))
                        }
                        SeerrTab::Search => Ok((Vec::new(), None)),
                    }
                };
                let (genres, results) = futures::join!(genres, results);
                anyhow::Ok((results, genres))
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                if this.request_epoch != epoch {
                    return;
                }
                this.loading = false;
                match result {
                    Ok((Ok((results, pagination)), genres)) => {
                        this.results = results;
                        if let Some((page, total_pages)) = pagination {
                            this.loaded_page = page;
                            this.total_pages = total_pages;
                        }
                        if let Some(genres) = genres {
                            match genres {
                                Ok(genres) => {
                                    this.genres = genres;
                                    this.genres_for = Some(tab);
                                }
                                Err(error) => this.error = Some(error.to_string()),
                            }
                        }
                    }
                    Ok((Err(error), _)) | Err(error) => this.error = Some(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle_genre(&mut self, genre: i64, cx: &mut Context<Self>) {
        if !self.selected_genres.insert(genre) {
            self.selected_genres.remove(&genre);
        }
        cx.notify();
    }

    fn toggle_filter_panel(&mut self, cx: &mut Context<Self>) {
        self.filter_panel_open = !self.filter_panel_open;
        cx.notify();
    }

    fn toggle_keyword(&mut self, keyword: SeerrKeyword, cx: &mut Context<Self>) {
        if let Some(index) = self
            .selected_keywords
            .iter()
            .position(|selected| selected.id == keyword.id)
        {
            self.selected_keywords.remove(index);
        } else {
            self.selected_keywords.push(keyword);
        }
        cx.notify();
    }

    fn toggle_certification(&mut self, certification: &str, cx: &mut Context<Self>) {
        if self.selected_certification.as_deref() == Some(certification) {
            self.selected_certification = None;
        } else {
            self.selected_certification = Some(certification.to_string());
        }
        cx.notify();
    }

    fn set_original_language(&mut self, language: &str, cx: &mut Context<Self>) {
        self.original_language_input
            .update(cx, |input, cx| input.set_text(language, cx));
        cx.notify();
    }

    fn search_keywords(&mut self, cx: &mut Context<Self>) {
        self.keyword_search_epoch = self.keyword_search_epoch.wrapping_add(1);
        let epoch = self.keyword_search_epoch;
        self.keyword_loading = false;
        let query = self.keyword_input.read(cx).text().trim().to_string();
        if query.is_empty() {
            self.keyword_error = Some("Enter a keyword to search.".into());
            self.keyword_results.clear();
            cx.notify();
            return;
        }
        let Some(service) = self.service.clone() else {
            self.keyword_error = Some("The Seerr connection could not be initialized.".into());
            cx.notify();
            return;
        };
        self.keyword_loading = true;
        self.keyword_error = None;
        self.keyword_results.clear();
        cx.notify();

        cx.spawn(async move |this, cx| {
            let result =
                crate::tokio_rt::run_tokio(async move { service.search_keywords(&query).await })
                    .await;
            let _ = this.update(cx, |this, cx| {
                if this.keyword_search_epoch != epoch {
                    return;
                }
                this.keyword_loading = false;
                match result {
                    Ok(results) => this.keyword_results = results,
                    Err(error) => this.keyword_error = Some(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn apply_discover_filters(&mut self, cx: &mut Context<Self>) {
        let year_from = match parse_discover_year(self.year_from_input.read(cx).text()) {
            Ok(year) => year,
            Err(error) => {
                self.error = Some(error.to_string());
                cx.notify();
                return;
            }
        };
        let year_to = match parse_discover_year(self.year_to_input.read(cx).text()) {
            Ok(year) => year,
            Err(error) => {
                self.error = Some(error.to_string());
                cx.notify();
                return;
            }
        };
        if matches!((year_from, year_to), (Some(from), Some(to)) if from > to) {
            self.error = Some("The start year must not be later than the end year.".into());
            cx.notify();
            return;
        }

        let certification = self.selected_certification.clone();
        let certification_country = self
            .certification_country_input
            .read(cx)
            .text()
            .trim()
            .to_ascii_uppercase();
        if certification.is_some()
            && (certification_country.len() != 2
                || !certification_country
                    .bytes()
                    .all(|byte| byte.is_ascii_uppercase()))
        {
            self.error = Some("Enter a two-letter rating country code, such as US.".into());
            cx.notify();
            return;
        }

        let original_language = self
            .original_language_input
            .read(cx)
            .text()
            .trim()
            .to_ascii_lowercase();
        if !original_language.is_empty()
            && (original_language.len() != 2
                || !original_language
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase()))
        {
            self.error = Some("Enter a two-letter original-language code, such as en.".into());
            cx.notify();
            return;
        }

        let mut genres = self.selected_genres.iter().copied().collect::<Vec<_>>();
        genres.sort_unstable();
        self.applied_filters = SeerrDiscoverFilters {
            genres,
            year_from,
            year_to,
            keywords: self
                .selected_keywords
                .iter()
                .map(|keyword| keyword.id)
                .collect(),
            certification,
            certification_country: self
                .selected_certification
                .as_ref()
                .map(|_| certification_country),
            original_language: (!original_language.is_empty()).then_some(original_language),
        };
        self.filter_panel_open = false;
        self.results.clear();
        self.load_tab(self.tab, cx);
    }

    fn clear_discover_filters(&mut self, cx: &mut Context<Self>) {
        self.keyword_search_epoch = self.keyword_search_epoch.wrapping_add(1);
        self.keyword_loading = false;
        self.selected_genres.clear();
        self.selected_keywords.clear();
        self.keyword_results.clear();
        self.keyword_error = None;
        self.selected_certification = None;
        self.applied_filters = SeerrDiscoverFilters::default();
        self.year_from_input.update(cx, |input, cx| input.clear(cx));
        self.year_to_input.update(cx, |input, cx| input.clear(cx));
        self.keyword_input.update(cx, |input, cx| input.clear(cx));
        self.original_language_input
            .update(cx, |input, cx| input.clear(cx));
        self.certification_country_input
            .update(cx, |input, cx| input.set_text("US", cx));
        self.error = None;
        self.results.clear();
        self.load_tab(self.tab, cx);
    }

    fn select_sort(&mut self, sort: SeerrSort, cx: &mut Context<Self>) {
        self.selected_sort = sort;
        self.results.clear();
        self.load_tab(self.tab, cx);
    }

    pub fn load_more(&mut self, cx: &mut Context<Self>) {
        let media_type = match self.tab {
            SeerrTab::Movies => "movie",
            SeerrTab::Series => "tv",
            _ => return,
        };
        if self.loading || self.loading_more || self.loaded_page >= self.total_pages {
            return;
        }
        let Some(service) = self.service.clone() else {
            self.error = Some("The Seerr connection could not be initialized.".into());
            cx.notify();
            return;
        };

        let page = self.loaded_page + 1;
        let filters = self.applied_filters.clone();
        let sort_by = self.selected_sort.sort_by(self.tab);
        let epoch = self.request_epoch;
        self.loading_more = true;
        self.error = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let result = crate::tokio_rt::run_tokio(async move {
                let results = service
                    .discover(media_type, page, &filters, sort_by)
                    .await?;
                anyhow::ensure!(
                    results.page == page,
                    "Seerr returned page {} when page {page} was requested",
                    results.page
                );
                anyhow::Ok(results)
            })
            .await;

            let _ = this.update(cx, |this, cx| {
                if this.request_epoch != epoch {
                    return;
                }
                this.loading_more = false;
                match result {
                    Ok(page) => {
                        let mut known_ids = this
                            .results
                            .iter()
                            .map(|media| media.id)
                            .collect::<HashSet<_>>();
                        this.results.extend(
                            page.results
                                .into_iter()
                                .filter(|media| known_ids.insert(media.id)),
                        );
                        this.loaded_page = page.page;
                        this.total_pages = page.total_pages;
                    }
                    Err(error) => this.error = Some(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn recommendation_seeds(&self, cx: &gpui::App) -> Vec<SeerrRecommendationSeed> {
        let state = self.app_state.read(cx);
        let mut seen = HashSet::new();
        state
            .continue_watching
            .iter()
            .chain(state.next_up_shows.iter())
            .chain(
                state
                    .movies_catalog
                    .iter()
                    .filter(|media| media.is_favorite.unwrap_or(false)),
            )
            .chain(
                state
                    .shows_catalog
                    .iter()
                    .filter(|media| media.is_favorite.unwrap_or(false)),
            )
            .filter_map(|media| {
                let id = media.provider_id("Tmdb")?.parse::<i64>().ok()?;
                let seed = match media.media_type.as_deref() {
                    Some(kind) if kind.eq_ignore_ascii_case("movie") => {
                        SeerrRecommendationSeed::Movie(id)
                    }
                    Some(kind)
                        if kind.eq_ignore_ascii_case("series")
                            || kind.eq_ignore_ascii_case("tv") =>
                    {
                        SeerrRecommendationSeed::Tv(id)
                    }
                    _ => return None,
                };
                seen.insert(seed).then_some(seed)
            })
            .take(8)
            .collect()
    }

    fn search(&mut self, cx: &mut Context<Self>) {
        let query = self.search_input.read(cx).text().trim().to_string();
        self.tab = SeerrTab::Search;
        self.error = None;
        if query.is_empty() {
            self.results.clear();
            cx.notify();
            return;
        }
        let Some(service) = self.service.clone() else {
            self.error = Some("The Seerr connection could not be initialized.".into());
            cx.notify();
            return;
        };
        self.loading = true;
        let epoch = self.begin_request();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result =
                crate::tokio_rt::run_tokio(async move { service.search(&query).await }).await;
            let _ = this.update(cx, |this, cx| {
                if this.request_epoch != epoch {
                    return;
                }
                this.loading = false;
                match result {
                    Ok(results) => this.results = results,
                    Err(error) => this.error = Some(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn request_media(&mut self, media: SeerrMedia, cx: &mut Context<Self>) {
        if self.requesting_id.is_some() || self.requested_ids.contains(&media.id) {
            return;
        }
        if media.media_type.as_deref() == Some("tv") {
            self.open_season_request(media, cx);
            return;
        }
        self.submit_request(media, None, cx);
    }

    fn open_season_request(&mut self, media: SeerrMedia, cx: &mut Context<Self>) {
        if self.requesting_id.is_some() || self.requested_ids.contains(&media.id) {
            return;
        }
        if self.selected_media.as_ref().map(|selected| selected.id) != Some(media.id) {
            self.open_details(media, cx);
        }
        self.season_request_open = true;
        self.season_request_all = true;
        self.selected_seasons.clear();
        cx.notify();
    }

    fn set_request_all_seasons(&mut self, all: bool, cx: &mut Context<Self>) {
        self.season_request_all = all;
        if all {
            self.selected_seasons.clear();
        }
        cx.notify();
    }

    fn toggle_requested_season(&mut self, season_number: i64, cx: &mut Context<Self>) {
        self.season_request_all = false;
        if let Some(index) = self
            .selected_seasons
            .iter()
            .position(|selected| *selected == season_number)
        {
            self.selected_seasons.remove(index);
        } else {
            self.selected_seasons.push(season_number);
            self.selected_seasons.sort_unstable();
        }
        cx.notify();
    }

    fn close_season_request(&mut self, cx: &mut Context<Self>) {
        self.season_request_open = false;
        self.season_request_all = true;
        self.selected_seasons.clear();
        cx.notify();
    }

    fn confirm_season_request(&mut self, cx: &mut Context<Self>) {
        let Some(media) = self.selected_media.clone() else {
            return;
        };
        let seasons = if self.season_request_all {
            Some(SeerrSeasonSelection::All)
        } else if self.selected_seasons.is_empty() {
            self.error = Some("Select at least one season to request.".into());
            cx.notify();
            return;
        } else {
            Some(SeerrSeasonSelection::Selected(
                self.selected_seasons.clone(),
            ))
        };
        self.submit_request(media, seasons, cx);
    }

    fn submit_request(
        &mut self,
        media: SeerrMedia,
        seasons: Option<SeerrSeasonSelection>,
        cx: &mut Context<Self>,
    ) {
        let Some(service) = self.service.clone() else {
            self.error = Some("The Seerr connection could not be initialized.".into());
            cx.notify();
            return;
        };
        self.requesting_id = Some(media.id);
        self.error = None;
        let epoch = self.request_epoch;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = crate::tokio_rt::run_tokio(async move {
                service.request_media(&media, seasons).await?;
                anyhow::Ok(media.id)
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                if this.request_epoch != epoch {
                    return;
                }
                this.requesting_id = None;
                match result {
                    Ok(id) => {
                        this.season_request_open = false;
                        this.season_request_all = true;
                        this.selected_seasons.clear();
                        this.requested_ids.insert(id);
                        if let Some(media) = this.results.iter_mut().find(|item| item.id == id) {
                            media.media_info =
                                Some(crate::backend::seerr::SeerrMediaInfo { status: Some(2) });
                        }
                        if let Some(media) =
                            this.selected_media.as_mut().filter(|media| media.id == id)
                        {
                            media.media_info =
                                Some(crate::backend::seerr::SeerrMediaInfo { status: Some(2) });
                        }
                    }
                    Err(error) => this.error = Some(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn review_request(&mut self, request_id: i64, approve: bool, cx: &mut Context<Self>) {
        if self.reviewing_request_id.is_some() {
            return;
        }
        let Some(service) = self.service.clone() else {
            self.error = Some("The Seerr connection could not be initialized.".into());
            cx.notify();
            return;
        };
        self.reviewing_request_id = Some(request_id);
        self.error = None;
        let epoch = self.request_epoch;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = crate::tokio_rt::run_tokio(async move {
                service.update_request_status(request_id, approve).await
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                this.reviewing_request_id = None;
                match result {
                    Ok(()) => {
                        if let Some(media) = this.results.iter_mut().find(|media| {
                            media
                                .request_info
                                .as_ref()
                                .is_some_and(|request| request.id == request_id)
                        }) && let Some(request) = media.request_info.as_mut()
                        {
                            request.status = Some(if approve { 2 } else { 3 });
                        }
                    }
                    Err(error) if this.request_epoch == epoch => {
                        this.error = Some(error.to_string())
                    }
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn begin_request(&mut self) -> u64 {
        self.request_epoch = self.request_epoch.wrapping_add(1);
        self.request_epoch
    }

    fn open_details(&mut self, media: SeerrMedia, cx: &mut Context<Self>) {
        self.season_request_open = false;
        self.season_request_all = true;
        self.selected_seasons.clear();
        self.selected_media = Some(media);
        self.selected_media_error = None;
        self.selected_media_loading = true;
        self.load_selected_media_details(cx);
        cx.notify();
    }

    fn load_selected_media_details(&mut self, cx: &mut Context<Self>) {
        let Some(media) = self.selected_media.clone() else {
            return;
        };
        let Some(service) = self.service.clone() else {
            self.selected_media_error =
                Some("The Seerr connection could not be initialized.".into());
            self.selected_media_loading = false;
            return;
        };
        let media_type = media.media_type.as_deref().unwrap_or("movie");
        if !matches!(media_type, "movie" | "tv") {
            self.selected_media_loading = false;
            return;
        }
        let id = media.id;
        let media_type = media_type.to_string();
        let epoch = self.request_epoch;
        cx.spawn(async move |this, cx| {
            let result = crate::tokio_rt::run_tokio(async move {
                if media_type == "tv" {
                    service.tv_details(id).await
                } else {
                    service.movie_details(id).await
                }
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                if this.request_epoch != epoch
                    || this.selected_media.as_ref().map(|m| m.id) != Some(id)
                {
                    return;
                }
                this.selected_media_loading = false;
                match result {
                    Ok(details) => {
                        this.selected_media_error = None;
                        if let Some(media) = this.selected_media.take() {
                            this.selected_media =
                                Some(crate::backend::seerr::merge_request_details(media, details));
                        } else {
                            this.selected_media = Some(details);
                        }
                    }
                    Err(error) => this.selected_media_error = Some(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn ensure_recommendations(
        &mut self,
        seed: SeerrRecommendationSeed,
        cx: &mut Context<Self>,
    ) {
        if self.recommendation_seed == Some(seed) {
            return;
        }
        if self.signed_in_as.is_none() {
            self.pending_recommendation_seed = Some(seed);
            self.movie_recommendations_loading = false;
            return;
        }
        let Some(service) = self.service.clone() else {
            return;
        };
        self.pending_recommendation_seed = None;
        self.selected_media = None;
        self.recommendation_seed = Some(seed);
        self.movie_recommendations.clear();
        self.movie_similar.clear();
        self.movie_recommendations_loading = true;
        let epoch = self.begin_request();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result =
                crate::tokio_rt::run_tokio(async move { service.recommendation_lists(seed).await })
                    .await;
            let _ = this.update(cx, |this, cx| {
                if this.request_epoch != epoch || this.recommendation_seed != Some(seed) {
                    return;
                }
                this.movie_recommendations_loading = false;
                if let Ok((recommendations, similar)) = result {
                    this.movie_recommendations = recommendations;
                    this.movie_similar = similar;
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn retry_pending_recommendations(&mut self, cx: &mut Context<Self>) {
        if let Some(seed) = self.pending_recommendation_seed.take() {
            self.recommendation_seed = None;
            self.ensure_recommendations(seed, cx);
        }
        if self.selected_media.is_some() {
            self.selected_media_loading = true;
            self.load_selected_media_details(cx);
        }
    }

    pub fn ensure_authenticated(&mut self, cx: &mut Context<Self>) {
        let session_key = self
            .app_state
            .read(cx)
            .active_session
            .as_ref()
            .map(|session| format!("{}:{}", session.server_url, session.user_id));
        if self.signed_in_as.is_none()
            && !self.loading
            && session_key.is_some()
            && self.auth_attempted_session != session_key
        {
            self.start_quick_connect(cx);
        }
    }

    pub fn movie_recommendations_snapshot(&self) -> SeerrMovieRecommendations {
        SeerrMovieRecommendations {
            recommendations: self.movie_recommendations.clone(),
            similar: self.movie_similar.clone(),
            requested_ids: self.requested_ids.clone(),
            loading: self.movie_recommendations_loading,
        }
    }

    pub fn open_media(&mut self, media: SeerrMedia, cx: &mut Context<Self>) {
        self.open_details(media, cx);
    }

    pub fn close_details(&mut self, cx: &mut Context<Self>) {
        self.selected_media = None;
        self.selected_media_error = None;
        self.selected_media_loading = false;
        self.season_request_open = false;
        self.season_request_all = true;
        self.selected_seasons.clear();
        cx.notify();
    }

    pub fn selected_media(&self) -> Option<SeerrMedia> {
        self.selected_media.clone()
    }

    pub fn is_text_input_focused(&self, window: &Window, cx: &gpui::App) -> bool {
        self.username_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
            || self
                .password_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            || self
                .search_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
    }

    fn logout(&mut self, cx: &mut Context<Self>) {
        let Some(service) = self.service.clone() else {
            self.error = Some("The Seerr connection could not be initialized.".into());
            cx.notify();
            return;
        };
        let cache = self.app_state.read(cx).cache.clone();
        self.loading = true;
        self.error = None;
        let epoch = self.begin_request();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = crate::tokio_rt::run_tokio(async move {
                service.logout().await?;
                cache.delete_setting("seerr_session_cookie")?;
                cache.delete_setting("seerr_username")?;
                anyhow::Ok(())
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                if this.request_epoch != epoch {
                    return;
                }
                this.loading = false;
                match result {
                    Ok(()) => {
                        this.signed_in_as = None;
                        this.results.clear();
                        this.loaded_page = 0;
                        this.total_pages = 0;
                        this.loading_more = false;
                        this.requested_ids.clear();
                        this.auth_attempted_session = None;
                    }
                    Err(error) => this.error = Some(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for SeerrPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_signed_in = self.signed_in_as.is_some();
        let state = self.app_state.read(cx);
        let viewport = window.viewport_size();
        let metrics = DisplayMetrics::compute_for(
            viewport.width.into(),
            viewport.height.into(),
            &state.home_prefs,
        );
        div()
            .id("discover-page")
            .w_full()
            .flex()
            .flex_col()
            .gap(px(metrics.s(24.)))
            .px(px(metrics.page_pad_x))
            .pt(px(metrics.nav_height + metrics.s(16.)))
            .pb(px(metrics.s(64.)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(18.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(14.))
                            .child(
                                div()
                                    .size(px(48.))
                                    .rounded(px(15.))
                                    .bg(colors::accent())
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icon(IconName::Sparkles, 22., colors::on_accent())),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .text_size(px(28.))
                                            .font_weight(gpui::FontWeight::BLACK)
                                            .text_color(colors::text_primary())
                                            .child("Discover"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .text_color(colors::text_muted())
                                            .child("Find something new to watch, then request it in one click."),
                                    ),
                            ),
                    )
                    .when(is_signed_in, |header| {
                        header
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(colors::text_secondary())
                                    .child(format!(
                                        "Signed in as {}",
                                        self.signed_in_as.as_deref().unwrap_or_default()
                                    )),
                            )
                            .child(quiet_button(
                                "seerr-logout",
                                "Sign out",
                                cx.listener(|this, _, _, cx| this.logout(cx)),
                            ))
                    }),
            )
            .when(!is_signed_in, |page| page.child(self.render_login(cx)))
            .when(is_signed_in, |page| {
                page.child(self.render_toolbar(cx))
                    .when(
                        matches!(self.tab, SeerrTab::Movies | SeerrTab::Series),
                        |page| page.child(self.render_discover_filters(cx)),
                    )
                    .child(self.render_catalog(cx, &metrics))
            })
    }
}

impl SeerrPage {
    fn render_login(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .w_full()
            .min_h(px(420.))
            .flex()
            .items_center()
            .justify_center()
            .p(px(32.))
            .child(
                div()
                    .w(px(460.))
                    .max_w_full()
                    .p(px(24.))
                    .rounded(radii::wizard())
                    .bg(colors::surface())
                    .border_1()
                    .border_color(colors::border_subtle())
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(7.))
                            .child(
                                div()
                                    .text_size(px(27.))
                                    .font_weight(gpui::FontWeight::BLACK)
                                    .text_color(colors::text_primary())
                                    .child("Find your next favorite"),
                            )
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .line_height(px(19.))
                                    .text_color(colors::text_muted())
                                    .child("Jadua Media Client will use your current Jellyfin session automatically. You can choose another account if needed."),
                            ),
                    )
                    .when_some(self.error.as_ref(), |body, error| {
                        body.child(error_banner(error))
                    })
                    .when(!self.show_password_login, |body| {
                        body.child(primary_button(
                            "seerr-quick-connect",
                            if self.loading {
                                "Connecting with Jellyfin..."
                            } else {
                                "Try current Jellyfin account again"
                            },
                            self.loading,
                            cx.listener(|this, _, _, cx| this.start_quick_connect(cx)),
                        ))
                        .when_some(self.quick_connect_status.as_ref(), |body, status| {
                            body.child(
                                div()
                                    .w_full()
                                    .text_size(px(11.))
                                    .text_color(colors::text_muted())
                                    .child(status.clone()),
                            )
                        })
                        .when(!self.loading, |body| {
                            body.child(quiet_button(
                                "seerr-other-account",
                                "Sign in with another account",
                                cx.listener(|this, _, _, cx| {
                                    this.show_alternate_login(cx)
                                }),
                            ))
                        })
                    })
                    .when(self.show_password_login, |body| {
                        body.child(input_field("Username", self.username_input.clone()))
                            .child(input_field("Password", self.password_input.clone()))
                            .child(
                                div()
                                    .id("seerr-remember-session")
                                    .cursor(CursorStyle::PointingHand)
                                    .flex()
                                    .items_center()
                                    .gap(px(10.))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.remember_session = !this.remember_session;
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .size(px(18.))
                                            .rounded(px(5.))
                                            .border_1()
                                            .border_color(if self.remember_session {
                                                colors::accent()
                                            } else {
                                                colors::border_medium()
                                            })
                                            .bg(if self.remember_session {
                                                colors::accent()
                                            } else {
                                                colors::surface()
                                            })
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .when(self.remember_session, |checkbox| {
                                                checkbox.child(icon(
                                                    IconName::Check,
                                                    12.,
                                                    colors::on_accent(),
                                                ))
                                            }),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.))
                                            .child(
                                                div()
                                                    .text_size(px(12.))
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(colors::text_primary())
                                                    .child("Remember me on this device"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(10.))
                                                    .text_color(colors::text_subtle())
                                                    .child(
                                                        "Saves your Seerr session, never your password.",
                                                    ),
                                            ),
                                    ),
                            )
                            .child(primary_button(
                                "seerr-login",
                                if self.loading {
                                    "Connecting..."
                                } else {
                                    "Sign in to Seerr"
                                },
                                self.loading,
                                cx.listener(|this, _, _, cx| this.login(cx)),
                            ))
                            .when(!self.loading, |body| {
                                body.child(quiet_button(
                                    "seerr-current-account",
                                    "Use current Jellyfin account",
                                    cx.listener(|this, _, _, cx| {
                                        this.use_current_jellyfin_session(cx)
                                    }),
                                ))
                            })
                    })
                    .child(
                        div()
                            .text_size(px(11.))
                            .line_height(px(16.))
                            .text_color(colors::text_subtle())
                            .child("Quick Connect avoids entering your password here. The service still uses HTTP, so authentication tokens are not encrypted in transit."),
                    ),
            )
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tabs = [
            SeerrTab::Recommendations,
            SeerrTab::Movies,
            SeerrTab::Series,
            SeerrTab::Requests,
            SeerrTab::Search,
        ];
        div()
            .w_full()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(8.))
            .children(tabs.into_iter().map(|tab| {
                let active = self.tab == tab;
                let label = tab.label();
                let id = format!("seerr-tab-{}", label.to_lowercase().replace(' ', "-"));
                div()
                    .id(SharedString::from(id))
                    .cursor(CursorStyle::PointingHand)
                    .px(px(14.))
                    .py(px(9.))
                    .rounded(radii::pill())
                    .bg(if active {
                        colors::accent()
                    } else {
                        colors::nav_pill_bg()
                    })
                    .text_size(px(12.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(if active {
                        colors::on_accent()
                    } else {
                        colors::text_secondary()
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.select_tab(tab, cx)))
                    .child(label)
            }))
            .child(
                div()
                    .flex_1()
                    .min_w(px(260.))
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        div()
                            .w(px(280.))
                            .max_w_full()
                            .h(px(42.))
                            .px(px(12.))
                            .rounded(radii::control())
                            .bg(colors::card_placeholder())
                            .border_1()
                            .border_color(colors::border_subtle())
                            .flex()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .h_full()
                                    .flex()
                                    .items_center()
                                    .child(self.search_input.clone()),
                            ),
                    )
                    .child(primary_button(
                        "seerr-search-button",
                        "Search",
                        self.loading,
                        cx.listener(|this, _, _, cx| this.search(cx)),
                    )),
            )
    }

    fn render_discover_filters(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let sorts = [SeerrSort::Popularity, SeerrSort::Rating, SeerrSort::Year];
        let certifications: &[&str] = if self.tab == SeerrTab::Series {
            &["TV-Y", "TV-Y7", "TV-G", "TV-PG", "TV-14", "TV-MA"]
        } else {
            &["G", "PG", "PG-13", "R", "NC-17"]
        };
        let applied_count = self.applied_filters.genres.len()
            + self.applied_filters.year_from.is_some() as usize
            + self.applied_filters.year_to.is_some() as usize
            + self.applied_filters.keywords.len()
            + self.applied_filters.certification.is_some() as usize
            + self.applied_filters.original_language.is_some() as usize;
        let original_language = self
            .original_language_input
            .read(cx)
            .text()
            .trim()
            .to_ascii_lowercase();
        let languages = [
            ("en", "English"),
            ("es", "Spanish"),
            ("fr", "French"),
            ("de", "German"),
            ("ja", "Japanese"),
            ("ko", "Korean"),
            ("zh", "Chinese"),
        ];
        let sort_controls = sorts.into_iter().map(|sort| {
            filter_pill(
                format!("seerr-sort-{}", sort.label().to_lowercase()),
                sort.label().to_string(),
                self.selected_sort == sort,
                cx.listener(move |this, _, _, cx| this.select_sort(sort, cx)),
            )
        });

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.))
                    .child(filter_pill(
                        "seerr-filter-toggle".to_string(),
                        if applied_count > 0 {
                            format!("Filters ({applied_count})")
                        } else {
                            "Filters".to_string()
                        },
                        self.filter_panel_open || applied_count > 0,
                        cx.listener(|this, _, _, cx| this.toggle_filter_panel(cx)),
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap(px(7.))
                            .child(
                                div()
                                    .mr(px(2.))
                                    .text_size(px(12.))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(colors::text_secondary())
                                    .child("Sort by"),
                            )
                            .children(sort_controls),
                    ),
            )
            .when(self.filter_panel_open, |page| {
                page.child(
                    div()
                        .w_full()
                        .p(px(16.))
                        .rounded(radii::details_card())
                        .bg(colors::details_card_bg())
                        .border_1()
                        .border_color(colors::border_subtle())
                        .flex()
                        .flex_col()
                        .gap(px(18.))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .text_size(px(15.))
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .text_color(colors::text_primary())
                                        .child("Discover filters"),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(colors::text_muted())
                                        .child(
                                            "Choose one or more filters, then apply them together.",
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(8.))
                                .child(filter_section_label("Genres"))
                                .child(div().flex().flex_wrap().gap(px(8.)).children(
                                    self.genres.iter().map(|genre| {
                                        let genre_id = genre.id;
                                        filter_pill(
                                            format!("seerr-genre-{genre_id}"),
                                            genre.name.clone(),
                                            self.selected_genres.contains(&genre_id),
                                            cx.listener(move |this, _, _, cx| {
                                                this.toggle_genre(genre_id, cx)
                                            }),
                                        )
                                    }),
                                ))
                                .when(self.genres.is_empty(), |genres| {
                                    genres.child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(colors::text_muted())
                                            .child(if self.loading {
                                                "Loading genres..."
                                            } else {
                                                "No genres available"
                                            }),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(12.))
                                .child(
                                    div().flex_1().min_w(px(140.)).child(input_field(
                                        "From year",
                                        self.year_from_input.clone(),
                                    )),
                                )
                                .child(div().flex_1().min_w(px(140.)).child(input_field(
                                    "Through year",
                                    self.year_to_input.clone(),
                                ))),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(8.))
                                .child(filter_section_label("Keywords"))
                                .child(
                                    div()
                                        .flex()
                                        .items_end()
                                        .flex_wrap()
                                        .gap(px(8.))
                                        .child(div().flex_1().min_w(px(180.)).child(input_field(
                                            "Search Seerr keywords",
                                            self.keyword_input.clone(),
                                        )))
                                        .child(primary_button(
                                            "seerr-keyword-search",
                                            "Find keywords",
                                            self.keyword_loading,
                                            cx.listener(|this, _, _, cx| this.search_keywords(cx)),
                                        )),
                                )
                                .when_some(self.keyword_error.as_ref(), |body, error| {
                                    body.child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(colors::red_light())
                                            .child(error.clone()),
                                    )
                                })
                                .when(!self.selected_keywords.is_empty(), |body| {
                                    body.child(div().flex().flex_wrap().gap(px(7.)).children(
                                        self.selected_keywords.iter().map(|keyword| {
                                            let keyword = keyword.clone();
                                            filter_pill(
                                                format!("seerr-keyword-selected-{}", keyword.id),
                                                keyword.name.clone(),
                                                true,
                                                cx.listener(move |this, _, _, cx| {
                                                    this.toggle_keyword(keyword.clone(), cx)
                                                }),
                                            )
                                        }),
                                    ))
                                })
                                .when(!self.keyword_results.is_empty(), |body| {
                                    body.child(div().flex().flex_wrap().gap(px(7.)).children(
                                        self.keyword_results.iter().map(|keyword| {
                                            let keyword = keyword.clone();
                                            let selected = self
                                                .selected_keywords
                                                .iter()
                                                .any(|selected| selected.id == keyword.id);
                                            filter_pill(
                                                format!("seerr-keyword-result-{}", keyword.id),
                                                keyword.name.clone(),
                                                selected,
                                                cx.listener(move |this, _, _, cx| {
                                                    this.toggle_keyword(keyword.clone(), cx)
                                                }),
                                            )
                                        }),
                                    ))
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(8.))
                                .child(filter_section_label("Content rating"))
                                .child(div().flex().flex_wrap().gap(px(7.)).children(
                                    certifications.iter().map(|rating| {
                                        let rating = (*rating).to_string();
                                        filter_pill(
                                            format!("seerr-rating-{rating}"),
                                            rating.clone(),
                                            self.selected_certification.as_deref()
                                                == Some(rating.as_str()),
                                            cx.listener(move |this, _, _, cx| {
                                                this.toggle_certification(&rating, cx)
                                            }),
                                        )
                                    }),
                                ))
                                .when(self.selected_certification.is_some(), |body| {
                                    body.child(input_field(
                                        "Rating country",
                                        self.certification_country_input.clone(),
                                    ))
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(8.))
                                .child(filter_section_label("Original language"))
                                .child(input_field(
                                    "ISO 639-1 language code",
                                    self.original_language_input.clone(),
                                ))
                                .child(div().flex().flex_wrap().gap(px(7.)).children(
                                    languages.into_iter().map(|(code, label)| {
                                        filter_pill(
                                            format!("seerr-language-{code}"),
                                            label.to_string(),
                                            original_language == code,
                                            cx.listener(move |this, _, _, cx| {
                                                this.set_original_language(code, cx)
                                            }),
                                        )
                                    }),
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_end()
                                .flex_wrap()
                                .gap(px(8.))
                                .child(quiet_button(
                                    "seerr-filter-clear",
                                    "Clear all",
                                    cx.listener(|this, _, _, cx| this.clear_discover_filters(cx)),
                                ))
                                .child(primary_button(
                                    "seerr-filter-apply",
                                    "Apply filters",
                                    self.loading,
                                    cx.listener(|this, _, _, cx| this.apply_discover_filters(cx)),
                                )),
                        ),
                )
            })
    }

    fn render_catalog(&self, cx: &mut Context<Self>, metrics: &DisplayMetrics) -> impl IntoElement {
        let tab = self.tab;
        let is_discover = matches!(tab, SeerrTab::Movies | SeerrTab::Series);
        let columns = ((metrics.vw - 2. * metrics.page_pad_x + 18.) / 186.)
            .floor()
            .max(1.) as u16;
        let no_recommendation_seeds =
            tab == SeerrTab::Recommendations && self.recommendation_seeds(cx).is_empty();
        let cards = (!is_discover).then(|| {
            self.results
                .iter()
                .map(|media| self.render_media_card(media, cx))
                .collect::<Vec<_>>()
        });
        div()
            .id("seerr-results")
            .w_full()
            .flex()
            .flex_col()
            .gap(px(18.))
            .when_some(self.error.as_ref(), |body, error| {
                body.child(error_banner(error))
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .child(
                        div()
                            .text_size(px(21.))
                            .font_weight(gpui::FontWeight::BLACK)
                            .text_color(colors::text_primary())
                            .child(match tab {
                                SeerrTab::Movies => "Discover movies",
                                SeerrTab::Series => "Discover series",
                                SeerrTab::Recommendations => "Picked for you",
                                SeerrTab::Requests => "Request history",
                                SeerrTab::Search => "Search results",
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(colors::text_muted())
                            .child(match tab {
                                SeerrTab::Movies => "Explore movies you can add to your library.",
                                SeerrTab::Series => "Browse series and request a new favorite.",
                                SeerrTab::Recommendations => "Recommendations based on what you watch and favorite in Jellyfin.",
                                SeerrTab::Requests => "Your request history, including completed items and requests awaiting approval.",
                                SeerrTab::Search => "Search the full Seerr catalog.",
                            }),
                    ),
            )
            .when(self.loading, |body| {
                body.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(10.))
                        .py(px(36.))
                        .text_size(px(13.))
                        .text_color(colors::text_muted())
                        .child(spinner("seerr-loading", 18., colors::accent()))
                        .child("Loading titles..."),
                )
            })
            .when(
                !self.loading && self.results.is_empty() && self.error.is_none(),
                |body| {
                    body.child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(8.))
                            .py(px(52.))
                            .child(icon(IconName::Search, 25., colors::text_subtle()))
                            .child(
                                div()
                                    .text_size(px(14.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(colors::text_secondary())
                                    .child(if tab == SeerrTab::Search {
                                        "Search for a movie or series"
                                    } else if no_recommendation_seeds {
                                        "Watch or favorite a movie or series to get recommendations"
                                    } else if tab == SeerrTab::Requests {
                                        "No requests yet"
                                    } else {
                                        "No titles to show right now"
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(colors::text_muted())
                                    .child(                                    if tab == SeerrTab::Requests {
                                        "Requests you have made or need to review will appear here."
                                    } else {
                                        "Your Seerr requests and recommendations will appear here."
                                    }),
                            ),
                    )
                },
            )
            .when(!self.results.is_empty(), |body| {
                let grid = if is_discover {
                    let id = if tab == SeerrTab::Movies {
                        "seerr-movies-grid"
                    } else {
                        "seerr-series-grid"
                    };
                    crate::ui::widgets::virtual_grid::virtual_grid(
                        id,
                        self.results.len(),
                        columns,
                        18.,
                        |index| self.render_media_card(&self.results[index], cx).into_any_element(),
                    )
                    .into_any_element()
                } else {
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .gap(px(18.))
                        .children(cards.unwrap_or_default())
                        .into_any_element()
                };
                body.child(grid)
            })
            .when(self.loading_more, |body| {
                body.child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(9.))
                        .py(px(18.))
                        .text_size(px(12.))
                        .text_color(colors::text_muted())
                        .child(spinner("seerr-loading-more", 15., colors::accent()))
                        .child("Loading more titles..."),
                )
            })
    }

    fn render_media_card(
        &self,
        media: &SeerrMedia,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let requests_tab = self.tab == SeerrTab::Requests;
        let request_info = media.request_info.clone();
        let request_status = request_info
            .as_ref()
            .and_then(|request| request.status_label())
            .or_else(|| media.request_status())
            .or_else(|| {
                self.requested_ids
                    .contains(&media.id)
                    .then_some("Requested")
            });
        let requested = requests_tab || request_status.is_some();
        let requesting = self.requesting_id == Some(media.id);
        let review_request_id = request_info
            .as_ref()
            .filter(|request| request.status == Some(1))
            .map(|request| request.id);
        let review_busy = self.reviewing_request_id.is_some();
        let card_id = if requests_tab {
            request_info
                .as_ref()
                .map(|request| request.id)
                .unwrap_or(media.id)
        } else {
            media.id
        };
        let media_type = media.media_type.as_deref().unwrap_or("movie");
        let kind = if media_type == "tv" {
            "Series"
        } else {
            "Movie"
        };
        let year = media.year().unwrap_or("Year unknown");
        let title = media.display_title().to_string();
        let details_media = media.clone();
        let hover_key = format!("discover-card-{}", media.id);
        let hover_t = transitions::is_hover_animated(&hover_key);
        let hover_key_handler = hover_key.clone();
        let grow = 3.0 * hover_t;
        let poster = media
            .poster_path
            .as_deref()
            .filter(|path| path.starts_with('/'))
            .map(|path| format!("https://image.tmdb.org/t/p/w342{path}"));
        let has_poster = poster.is_some();

        div()
            .w(px(168.))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .id(SharedString::from(format!("discover-poster-{card_id}")))
                    .relative()
                    .w_full()
                    .h(px(252.))
                    .rounded(px(10.))
                    .cursor(CursorStyle::PointingHand)
                    .on_hover(move |hovered, window, cx| {
                        transitions::set_target(
                            &hover_key_handler,
                            if *hovered { 1.0 } else { 0.0 },
                            175,
                            window,
                            cx,
                        );
                    })
                    .on_click(cx.listener({
                        let media = details_media.clone();
                        move |this, _, _, cx| this.open_details(media.clone(), cx)
                    }))
                    .child(
                        div()
                            .absolute()
                            .top(px(-grow))
                            .bottom(px(-grow))
                            .left(px(-grow))
                            .right(px(-grow))
                            .rounded(px(12.))
                            .shadow(hover_glow(colors::hover_glow(), hover_t, 0.34))
                            .child(
                                div()
                                    .relative()
                                    .size_full()
                                    .rounded(px(10.))
                                    .overflow_hidden()
                                    .bg(colors::card_placeholder())
                                    .border_1()
                                    .border_color(lerp_hsla(
                                        colors::border_faint(),
                                        colors::accent(),
                                        hover_t,
                                    ))
                                    .when_some(poster, |container, uri| {
                                        container.child(
                                            img(SharedUri::from(uri))
                                                .size_full()
                                                .rounded(px(10.))
                                                .object_fit(ObjectFit::Cover),
                                        )
                                    })
                                    .when(!has_poster, |container| {
                                        container
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(icon(IconName::Film, 28., colors::text_subtle()))
                                    })
                                    .when_some(
                                        media.vote_average.filter(|score| *score > 0.0),
                                        |poster, score| {
                                            poster.child(
                                                div()
                                                    .absolute()
                                                    .top(px(8.))
                                                    .left(px(8.))
                                                    .px(px(7.))
                                                    .py(px(4.))
                                                    .rounded(radii::pill())
                                                    .bg(colors::overlay_backdrop())
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(4.))
                                                    .text_size(px(10.))
                                                    .font_weight(gpui::FontWeight::BOLD)
                                                    .text_color(colors::amber_light())
                                                    .child(icon(
                                                        IconName::Star,
                                                        10.,
                                                        colors::amber_light(),
                                                    ))
                                                    .child(format!("{score:.1}")),
                                            )
                                        },
                                    ),
                            ),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(
                        div()
                            .id(SharedString::from(format!("seerr-title-{card_id}")))
                            .cursor(CursorStyle::PointingHand)
                            .text_size(px(13.))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(lerp_hsla(
                                colors::text_secondary(),
                                colors::text_primary(),
                                hover_t,
                            ))
                            .truncate()
                            .on_click(cx.listener({
                                let media = details_media.clone();
                                move |this, _, _, cx| this.open_details(media.clone(), cx)
                            }))
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(colors::text_muted())
                            .child(format!("{kind}  ·  {year}")),
                    ),
            )
            .child(if requests_tab {
                let requester = request_info
                    .as_ref()
                    .and_then(|request| request.requested_by.clone());
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(7.))
                    .child(
                        div()
                            .w_full()
                            .px(px(10.))
                            .py(px(8.))
                            .rounded(radii::pill())
                            .bg(colors::nav_pill_bg())
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(11.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(colors::text_muted())
                            .child(request_status.unwrap_or("Request recorded")),
                    )
                    .when_some(requester, |row, requester| {
                        row.child(
                            div()
                                .text_size(px(10.))
                                .text_color(colors::text_muted())
                                .child(format!("Requested by {requester}")),
                        )
                    })
                    .when_some(review_request_id, |row, request_id| {
                        row.child(
                            div()
                                .w_full()
                                .flex()
                                .gap(px(6.))
                                .child(request_review_button(
                                    format!("seerr-approve-{request_id}"),
                                    "Approve",
                                    true,
                                    review_busy,
                                    cx.listener(move |this, _, _, cx| {
                                        this.review_request(request_id, true, cx)
                                    }),
                                ))
                                .child(request_review_button(
                                    format!("seerr-decline-{request_id}"),
                                    "Deny",
                                    false,
                                    review_busy,
                                    cx.listener(move |this, _, _, cx| {
                                        this.review_request(request_id, false, cx)
                                    }),
                                )),
                        )
                    })
                    .into_any_element()
            } else if requested {
                div()
                    .w_full()
                    .h(px(34.))
                    .rounded(radii::pill())
                    .bg(colors::nav_pill_bg())
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(11.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(colors::text_muted())
                    .child(request_status.unwrap_or("Requested"))
                    .into_any_element()
            } else {
                div()
                    .id(SharedString::from(format!("seerr-request-{}", media.id)))
                    .w_full()
                    .h(px(34.))
                    .cursor(CursorStyle::PointingHand)
                    .rounded(radii::pill())
                    .bg(colors::accent())
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(11.))
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(colors::on_accent())
                    .on_click(cx.listener({
                        let media = media.clone();
                        move |this, _, _, cx| this.request_media(media.clone(), cx)
                    }))
                    .child(if requesting {
                        "Requesting..."
                    } else {
                        "Request"
                    })
                    .into_any_element()
            })
    }
}

fn request_review_button(
    id: String,
    label: &'static str,
    approve: bool,
    disabled: bool,
    click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(SharedString::from(id))
        .flex_1()
        .h(px(30.))
        .cursor(if disabled {
            CursorStyle::Arrow
        } else {
            CursorStyle::PointingHand
        })
        .rounded(radii::pill())
        .bg(if approve {
            colors::emerald_tint()
        } else {
            colors::red_tint()
        })
        .border_1()
        .border_color(if approve {
            colors::emerald_border()
        } else {
            colors::red_border()
        })
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(10.))
        .font_weight(gpui::FontWeight::BOLD)
        .text_color(if approve {
            colors::emerald_light()
        } else {
            colors::red_light()
        })
        .on_click(click)
        .child(if disabled { "Updating..." } else { label })
}

pub fn render_details_dialog(
    page: Entity<SeerrPage>,
    media: SeerrMedia,
    metrics: &DisplayMetrics,
    cx: &gpui::App,
) -> impl IntoElement {
    let media_type = media.media_type.as_deref().unwrap_or("movie");
    let kind = if media_type == "tv" {
        "Series"
    } else {
        "Movie"
    };
    let title = media.display_title().to_string();
    let year = media.year().unwrap_or("Year unknown");
    let overview = media
        .overview
        .as_deref()
        .unwrap_or("No synopsis is available.")
        .to_string();
    let keyword_names = media
        .keywords
        .as_ref()
        .map(|keywords| {
            keywords
                .keywords
                .iter()
                .map(|keyword| keyword.name.clone())
                .filter(|keyword| !keyword.is_empty())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let poster = media
        .poster_path
        .as_deref()
        .filter(|path| path.starts_with('/'))
        .map(|path| format!("https://image.tmdb.org/t/p/w500{path}"));
    let has_poster = poster.is_some();
    let status = media.request_status();
    let page_state = page.read(cx);
    let requesting = page_state.requesting_id == Some(media.id);
    let detail_error = page_state.selected_media_error.clone();
    let detail_loading = page_state.selected_media_loading;
    let season_request_open = page_state.season_request_open;
    let season_request_media = page_state
        .selected_media
        .clone()
        .unwrap_or_else(|| media.clone());
    let compact_dialog = metrics.vw < metrics.s(800.);
    let details_width = metrics
        .s(1040.)
        .min((metrics.vw - metrics.s(48.)).max(metrics.s(420.)));
    let poster_width = if compact_dialog {
        metrics.s(168.)
    } else {
        metrics.s(280.)
    };
    let poster_height = if compact_dialog {
        metrics.s(252.)
    } else {
        metrics.s(420.)
    };
    div()
        .id("discover-details-overlay")
        .occlude()
        .absolute()
        .inset_0()
        .bg(colors::overlay_backdrop())
        .flex()
        .items_center()
        .justify_center()
        .p(px(metrics.s(24.)))
        .on_click({
            let page = page.clone();
            move |_, _, cx| {
                page.update(cx, |this, cx| this.close_details(cx));
            }
        })
        .child(
            div()
                .id("discover-details-panel")
                .relative()
                .w(px(details_width))
                .max_w_full()
                .max_h(px((metrics.vh - metrics.s(48.)).max(metrics.s(420.))))
                .overflow_hidden()
                .p(px(metrics.s(24.)))
                .rounded(radii::wizard())
                .bg(colors::surface())
                .border_1()
                .border_color(colors::border_subtle())
                .shadow_2xl()
                .flex()
                .gap(px(metrics.s(if compact_dialog { 16. } else { 30. })))
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(keyword_cloud(&keyword_names, metrics))
                .child(
                    div()
                        .w(px(poster_width))
                        .flex_shrink_0()
                        .flex()
                        .flex_col()
                        .gap(px(metrics.s(12.)))
                        .child(
                            div()
                                .w_full()
                                .h(px(poster_height))
                                .rounded(radii::control())
                                .overflow_hidden()
                                .bg(colors::card_placeholder())
                                .when_some(poster, |container, uri| {
                                    container.child(
                                        img(SharedUri::from(uri))
                                            .size_full()
                                            .rounded(radii::control())
                                            .object_fit(ObjectFit::Cover),
                                    )
                                })
                                .when(!has_poster, |container| {
                                    container.flex().items_center().justify_center().child(icon(
                                        IconName::Film,
                                        42.,
                                        colors::text_subtle(),
                                    ))
                                }),
                        )
                        .when_some(status, |column, status| {
                            column.child(
                                div()
                                    .w_full()
                                    .px(px(12.))
                                    .py(px(10.))
                                    .rounded(radii::pill())
                                    .bg(colors::emerald_tint())
                                    .border_1()
                                    .border_color(colors::emerald_border())
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(7.))
                                    .text_size(px(11.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(colors::emerald_light())
                                    .child(icon(IconName::Check, 14., colors::emerald_light()))
                                    .child(status),
                            )
                        })
                        .when(status.is_none(), |column| {
                            column.child(div().w_full().child(primary_button(
                                "discover-details-request",
                                if requesting {
                                    "Requesting..."
                                } else {
                                    "Request"
                                },
                                requesting,
                                {
                                    let page = page.clone();
                                    let media = media.clone();
                                    move |_, _, cx| {
                                        page.update(cx, |this, cx| {
                                            this.request_media(media.clone(), cx)
                                        });
                                    }
                                },
                            )))
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .max_h_full()
                        .relative()
                        .id("discover-details-scroll")
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap(px(metrics.s(14.)))
                        .child(
                            div()
                                .flex()
                                .items_start()
                                .justify_between()
                                .gap(px(12.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(metrics.s(8.)))
                                                .child(icon(
                                                    IconName::Film,
                                                    metrics.s(18.),
                                                    colors::accent(),
                                                ))
                                                .text_size(px(metrics.t(25.)))
                                                .font_weight(gpui::FontWeight::BLACK)
                                                .text_color(colors::text_primary())
                                                .child(title),
                                        )
                                        .when_some(media.tagline.clone(), |header, tagline| {
                                            header.child(
                                                div()
                                                    .text_size(px(metrics.t(12.)))
                                                    .text_color(colors::text_muted())
                                                    .child(tagline),
                                            )
                                        })
                                        .child(
                                            div()
                                                .text_size(px(metrics.t(12.)))
                                                .text_color(colors::text_muted())
                                                .child(format!("{kind}  ·  {year}")),
                                        ),
                                )
                                .child(quiet_button("discover-details-close", "Close", {
                                    let page = page.clone();
                                    move |_, _, cx| {
                                        page.update(cx, |this, cx| this.close_details(cx));
                                    }
                                })),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(metrics.s(8.)))
                                .when_some(
                                    media.vote_average.filter(|rating| *rating > 0.0),
                                    |row, rating| {
                                        row.child(detail_stat_chip(
                                            IconName::StarFilled,
                                            format!("{rating:.1} / 10"),
                                            colors::amber_light(),
                                            metrics,
                                        ))
                                    },
                                )
                                .when_some(
                                    media
                                        .release_date
                                        .as_deref()
                                        .or(media.first_air_date.as_deref())
                                        .and_then(|date| date.get(..4))
                                        .map(str::to_owned),
                                    |row, year| {
                                        row.child(detail_stat_chip(
                                            IconName::Calendar,
                                            year,
                                            colors::text_secondary(),
                                            metrics,
                                        ))
                                    },
                                )
                                .when_some(media.runtime, |row, runtime| {
                                    row.child(detail_stat_chip(
                                        IconName::Clock,
                                        format!("{runtime} min"),
                                        colors::text_secondary(),
                                        metrics,
                                    ))
                                })
                                .when_some(
                                    media.vote_count.filter(|count| *count > 0),
                                    |row, count| {
                                        row.child(detail_stat_chip(
                                            IconName::Users,
                                            format!("{count} votes"),
                                            colors::text_secondary(),
                                            metrics,
                                        ))
                                    },
                                ),
                        )
                        .child(detail_section_heading(IconName::Info, "Overview", metrics))
                        .child(
                            div()
                                .text_size(px(metrics.t(13.)))
                                .line_height(px(metrics.lh(20.)))
                                .text_color(colors::text_secondary())
                                .child(overview),
                        )
                        .when_some(media.ratings.as_ref(), |details, ratings| {
                            let ratings = rating_entries(ratings);
                            details.when(!ratings.is_empty(), |d| {
                                d.child(detail_section_heading(
                                    IconName::Star,
                                    "Site ratings",
                                    metrics,
                                ))
                                .child(render_rating_badges(&ratings, metrics))
                            })
                        })
                        .when(!media.related_videos.is_empty(), |details| {
                            let trailers = media
                                .related_videos
                                .iter()
                                .filter(|video| {
                                    video.r#type.as_deref() == Some("Trailer")
                                        && (!video.key.is_empty()
                                            || video.url.as_deref().is_some_and(is_http_url))
                                })
                                .take(4)
                                .cloned()
                                .collect::<Vec<_>>();
                            details.when(!trailers.is_empty(), |d| {
                                d.child(detail_section_heading(
                                    IconName::Youtube,
                                    "Trailers",
                                    metrics,
                                ))
                                .child(render_trailer_strip(&trailers, metrics))
                            })
                        })
                        .when_some(
                            media
                                .release_date
                                .as_deref()
                                .or(media.first_air_date.as_deref())
                                .map(str::to_owned),
                            |details, date| {
                                details.child(detail_metadata_line(
                                    IconName::Calendar,
                                    "Release date",
                                    date,
                                    metrics,
                                ))
                            },
                        )
                        .when_some(detail_error, |details, error: String| {
                            details.child(error_banner(&error))
                        })
                        .when(detail_loading, |details| {
                            details.child(
                                div()
                                    .text_size(px(metrics.t(12.)))
                                    .text_color(colors::text_muted())
                                    .child("Loading additional Seerr details..."),
                            )
                        })
                        .when(!media.genres.is_empty(), |details| {
                            details
                                .child(detail_section_heading(
                                    IconName::Sparkles,
                                    "Genres",
                                    metrics,
                                ))
                                .child(detail_metadata_line(
                                    IconName::Sparkles,
                                    "Genres",
                                    media
                                        .genres
                                        .iter()
                                        .map(|genre| genre.name.as_str())
                                        .collect::<Vec<_>>()
                                        .join(", "),
                                    metrics,
                                ))
                        })
                        .when_some(media.credits.as_ref(), |details, credits| {
                            let directors = credits
                                .crew
                                .iter()
                                .filter(|person| person.job.as_deref() == Some("Director"))
                                .map(|person| person.name.as_str())
                                .collect::<Vec<_>>()
                                .join(", ");
                            let writers = credits
                                .crew
                                .iter()
                                .filter(|person| {
                                    matches!(
                                        person.job.as_deref(),
                                        Some("Writer" | "Screenplay" | "Story")
                                    )
                                })
                                .map(|person| person.name.as_str())
                                .collect::<Vec<_>>()
                                .join(", ");
                            let cast = credits
                                .cast
                                .iter()
                                .take(8)
                                .map(|person| {
                                    person
                                        .character
                                        .as_deref()
                                        .filter(|character| !character.is_empty())
                                        .map(|character| format!("{} as {character}", person.name))
                                        .unwrap_or_else(|| person.name.clone())
                                })
                                .collect::<Vec<_>>()
                                .join(", ");
                            details
                                .when(
                                    !directors.is_empty()
                                        || !writers.is_empty()
                                        || !cast.is_empty(),
                                    |d| {
                                        d.child(detail_section_heading(
                                            IconName::Users,
                                            "Credits",
                                            metrics,
                                        ))
                                    },
                                )
                                .when(!directors.is_empty(), |d| {
                                    d.child(detail_metadata_line(
                                        IconName::User,
                                        "Director",
                                        directors,
                                        metrics,
                                    ))
                                })
                                .when(!writers.is_empty(), |d| {
                                    d.child(detail_metadata_line(
                                        IconName::Edit3,
                                        "Writers",
                                        writers,
                                        metrics,
                                    ))
                                })
                                .when(!cast.is_empty(), |d| {
                                    d.child(detail_metadata_line(
                                        IconName::Users,
                                        "Cast",
                                        cast,
                                        metrics,
                                    ))
                                })
                        })
                        .when(
                            !media.production_companies.is_empty()
                                || media.budget.unwrap_or_default() > 0
                                || media.revenue.unwrap_or_default() > 0,
                            |details| {
                                details.child(detail_section_heading(
                                    IconName::Film,
                                    "Production",
                                    metrics,
                                ))
                            },
                        )
                        .when(!media.production_companies.is_empty(), |details| {
                            details.child(detail_metadata_line(
                                IconName::Film,
                                "Studios",
                                media
                                    .production_companies
                                    .iter()
                                    .map(|studio| studio.name.as_str())
                                    .collect::<Vec<_>>()
                                    .join(", "),
                                metrics,
                            ))
                        })
                        .when(media.budget.unwrap_or_default() > 0, |details| {
                            details.child(detail_metadata_line(
                                IconName::CloudDownload,
                                "Budget",
                                format_currency(media.budget.unwrap_or_default()),
                                metrics,
                            ))
                        })
                        .when(media.revenue.unwrap_or_default() > 0, |details| {
                            details.child(detail_metadata_line(
                                IconName::CloudDownload,
                                "Revenue",
                                format_currency(media.revenue.unwrap_or_default()),
                                metrics,
                            ))
                        })
                        .when_some(
                            media
                                .homepage
                                .clone()
                                .filter(|homepage| !homepage.is_empty()),
                            |details, homepage| {
                                details.child(detail_link_row(
                                    IconName::Globe,
                                    "Movie site",
                                    homepage,
                                    metrics,
                                ))
                            },
                        ),
                ),
        )
        .when(season_request_open, |root| {
            root.child(render_season_request_dialog(
                page.clone(),
                season_request_media.clone(),
                metrics,
                cx,
            ))
        })
}

fn render_season_request_dialog(
    page: Entity<SeerrPage>,
    media: SeerrMedia,
    metrics: &DisplayMetrics,
    cx: &gpui::App,
) -> impl IntoElement {
    let page_state = page.read(cx);
    let requesting = page_state.requesting_id == Some(media.id);
    let loading = page_state.selected_media_loading;
    let detail_error = page_state.selected_media_error.clone();
    let all_selected = page_state.season_request_all;
    let selected_seasons = page_state.selected_seasons.clone();
    let mut seasons = media.seasons.clone();
    seasons.sort_by_key(|season| season.season_number);
    seasons.dedup_by_key(|season| season.season_number);
    let title = media.display_title().to_string();
    let panel_width = metrics
        .s(500.)
        .min((metrics.vw - metrics.s(40.)).max(metrics.s(320.)));
    let panel_height = (metrics.vh - metrics.s(96.)).max(metrics.s(360.));

    div()
        .id("discover-season-request-overlay")
        .absolute()
        .inset_0()
        .bg(colors::overlay_backdrop())
        .flex()
        .items_center()
        .justify_center()
        .p(px(metrics.s(20.)))
        .on_click({
            let page = page.clone();
            move |_, _, cx| {
                page.update(cx, |this, cx| this.close_season_request(cx));
            }
        })
        .child(
            div()
                .id("discover-season-request-panel")
                .w(px(panel_width))
                .max_w_full()
                .max_h(px(panel_height))
                .overflow_y_scroll()
                .p(px(metrics.s(22.)))
                .rounded(radii::wizard())
                .bg(colors::surface())
                .border_1()
                .border_color(colors::border_subtle())
                .shadow_2xl()
                .flex()
                .flex_col()
                .gap(px(metrics.s(16.)))
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_start()
                        .justify_between()
                        .gap(px(12.))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .text_size(px(metrics.t(20.)))
                                        .font_weight(gpui::FontWeight::BLACK)
                                        .text_color(colors::text_primary())
                                        .child("Request series"),
                                )
                                .child(
                                    div()
                                        .text_size(px(metrics.t(12.)))
                                        .text_color(colors::text_muted())
                                        .child(title),
                                ),
                        )
                        .child(quiet_button("discover-season-request-close", "Close", {
                            let page = page.clone();
                            move |_, _, cx| {
                                page.update(cx, |this, cx| this.close_season_request(cx));
                            }
                        })),
                )
                .child(
                    div()
                        .text_size(px(metrics.t(12.)))
                        .line_height(px(metrics.lh(18.)))
                        .text_color(colors::text_secondary())
                        .child("Choose all seasons or select only the seasons you want."),
                )
                .child(
                    season_request_choice(
                        "discover-season-request-all",
                        "All seasons",
                        "Request every available season",
                        all_selected,
                        {
                            let page = page.clone();
                            move |_, _, cx| {
                                page.update(cx, |this, cx| {
                                    this.set_request_all_seasons(true, cx)
                                });
                            }
                        },
                    ),
                )
                .when(loading, |body| {
                    body.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .text_size(px(metrics.t(12.)))
                            .text_color(colors::text_muted())
                            .child(spinner(
                                "discover-season-request-loading",
                                metrics.s(15.),
                                colors::accent(),
                            ))
                            .child("Loading available seasons..."),
                    )
                })
                .when(!loading && seasons.is_empty(), |body| {
                    body.child(
                        div()
                            .text_size(px(metrics.t(12.)))
                            .text_color(colors::text_muted())
                            .child("Season details are unavailable. You can still request all seasons."),
                    )
                })
                .when(!seasons.is_empty(), |body| {
                    body.child(
                        div()
                            .text_size(px(metrics.t(12.)))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(colors::text_secondary())
                            .child("Choose specific seasons"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .children(seasons.into_iter().map(|season| {
                                let season_number = season.season_number;
                                let selected = !all_selected
                                    && selected_seasons.contains(&season_number);
                                let label = season
                                    .name
                                    .filter(|name| !name.trim().is_empty())
                                    .unwrap_or_else(|| {
                                        if season_number == 0 {
                                            "Specials".to_string()
                                        } else {
                                            format!("Season {season_number}")
                                        }
                                    });
                                let detail = season.episode_count.map_or_else(
                                    || "Episode count unavailable".to_string(),
                                    |count| {
                                        format!(
                                            "{} episode{}",
                                            count,
                                            if count == 1 { "" } else { "s" }
                                        )
                                    },
                                );
                                season_request_choice(
                                    format!("discover-season-request-{season_number}"),
                                    label,
                                    detail,
                                    selected,
                                    {
                                        let page = page.clone();
                                        move |_, _, cx| {
                                            page.update(cx, |this, cx| {
                                                this.toggle_requested_season(season_number, cx)
                                            });
                                        }
                                    },
                                )
                            })),
                    )
                })
                .when_some(detail_error, |body, error| {
                    body.child(error_banner(&error))
                })
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.))
                        .child(quiet_button("discover-season-request-cancel", "Cancel", {
                            let page = page.clone();
                            move |_, _, cx| {
                                page.update(cx, |this, cx| this.close_season_request(cx));
                            }
                        }))
                        .child(primary_button(
                            "discover-season-request-submit",
                            "Request",
                            requesting,
                            {
                                let page = page.clone();
                                move |_, _, cx| {
                                    page.update(cx, |this, cx| this.confirm_season_request(cx));
                                }
                            },
                        )),
                ),
        )
}

fn season_request_choice(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    selected: bool,
    click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let label: SharedString = label.into();
    let detail: SharedString = detail.into();
    div()
        .id(id.into())
        .cursor(CursorStyle::PointingHand)
        .w_full()
        .px(px(12.))
        .py(px(10.))
        .rounded(radii::control())
        .bg(if selected {
            colors::accent_tint()
        } else {
            colors::card_placeholder()
        })
        .border_1()
        .border_color(if selected {
            colors::accent()
        } else {
            colors::border_subtle()
        })
        .flex()
        .items_center()
        .gap(px(10.))
        .on_click(click)
        .child(
            div()
                .size(px(18.))
                .rounded(px(5.))
                .border_1()
                .border_color(if selected {
                    colors::accent()
                } else {
                    colors::border_medium()
                })
                .bg(if selected {
                    colors::accent()
                } else {
                    colors::surface()
                })
                .flex()
                .items_center()
                .justify_center()
                .when(selected, |checkbox| {
                    checkbox.child(icon(IconName::Check, 12., colors::on_accent()))
                }),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(12.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(colors::text_primary())
                        .child(label),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(colors::text_muted())
                        .child(detail),
                ),
        )
}

fn input_field(label: &'static str, input: Entity<TextInput>) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .text_size(px(11.))
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(colors::text_muted())
                .child(label),
        )
        .child(
            div()
                .h(px(44.))
                .px(px(12.))
                .rounded(radii::control())
                .bg(colors::modal_wizard())
                .border_1()
                .border_color(colors::border_subtle())
                .flex()
                .items_center()
                .child(div().flex_1().h_full().flex().items_center().child(input)),
        )
}

fn filter_section_label(label: &'static str) -> impl IntoElement {
    div()
        .text_size(px(12.))
        .font_weight(gpui::FontWeight::BOLD)
        .text_color(colors::text_primary())
        .child(label)
}

fn parse_discover_year(value: &str) -> Result<Option<i32>, &'static str> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    let year = value
        .parse::<i32>()
        .ok()
        .filter(|year| (1870..=2100).contains(year))
        .ok_or("Enter a valid year between 1870 and 2100.")?;
    Ok(Some(year))
}

fn detail_section_heading(
    icon_name: IconName,
    label: &'static str,
    metrics: &DisplayMetrics,
) -> impl IntoElement {
    div()
        .mt(px(metrics.s(5.)))
        .pt(px(metrics.s(10.)))
        .border_t_1()
        .border_color(colors::border_faint())
        .flex()
        .items_center()
        .gap(px(metrics.s(7.)))
        .text_size(px(metrics.t(11.)))
        .font_weight(gpui::FontWeight::BOLD)
        .text_color(colors::text_primary())
        .child(icon(icon_name, metrics.s(14.), colors::accent()))
        .child(label)
}

fn detail_stat_chip(
    icon_name: IconName,
    label: impl Into<String>,
    icon_color: Hsla,
    metrics: &DisplayMetrics,
) -> impl IntoElement {
    div()
        .px(px(metrics.s(9.)))
        .py(px(metrics.s(6.)))
        .rounded(radii::pill())
        .bg(colors::nav_pill_bg())
        .border_1()
        .border_color(colors::border_faint())
        .flex()
        .items_center()
        .gap(px(metrics.s(5.)))
        .text_size(px(metrics.t(11.)))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(colors::text_secondary())
        .child(icon(icon_name, metrics.s(13.), icon_color))
        .child(label.into())
}

fn detail_metadata_line(
    icon_name: IconName,
    label: &'static str,
    value: impl Into<String>,
    metrics: &DisplayMetrics,
) -> impl IntoElement {
    div()
        .items_start()
        .flex()
        .gap(px(metrics.s(8.)))
        .text_size(px(metrics.t(12.)))
        .line_height(px(metrics.lh(18.)))
        .child(icon(icon_name, metrics.s(14.), colors::text_subtle()))
        .child(
            div()
                .w(px(metrics.s(88.)))
                .flex_shrink_0()
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(colors::text_muted())
                .child(format!("{label}:")),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(colors::text_secondary())
                .child(value.into()),
        )
}

fn keyword_cloud(keywords: &[String], metrics: &DisplayMetrics) -> impl IntoElement {
    let repetitions = if keywords.is_empty() {
        0
    } else {
        (keywords.len() * 5).clamp(40, 120)
    };
    let logical_height = (metrics.vh / metrics.scale - 96.).max(640.);
    let logical_width = ((metrics.vw / metrics.scale) - 96.).clamp(900., 1120.);
    div()
        .absolute()
        .inset_0()
        .overflow_hidden()
        .children((0..repetitions).map(|index| {
            let keyword = keywords[index % keywords.len()].clone();
            let seed = keyword
                .bytes()
                .enumerate()
                .fold(17_u32, |hash, (index, byte)| {
                    hash.wrapping_mul(31)
                        .wrapping_add(byte as u32 + index as u32)
                })
                ^ (index as u32).wrapping_mul(7919);
            let left = 18. + (seed as f32 % logical_width);
            let top = 28. + ((seed / 7) as f32 % logical_height);
            let size = 13. + (seed % 9) as f32;
            let opacity = 0.04 + (seed % 6) as f32 * 0.006;
            div()
                .absolute()
                .left(px(metrics.s(left)))
                .top(px(metrics.s(top)))
                .max_w(px(metrics.s(180.)))
                .text_size(px(metrics.t(size)))
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(colors::accent())
                .opacity(opacity)
                .truncate()
                .child(keyword)
        }))
}

fn render_trailer_strip(trailers: &[SeerrVideo], metrics: &DisplayMetrics) -> impl IntoElement {
    div().flex().flex_wrap().gap(px(metrics.s(10.))).children(
        trailers
            .iter()
            .enumerate()
            .filter_map(|(index, trailer)| render_trailer_card(trailer, index, metrics)),
    )
}

fn render_trailer_card(
    trailer: &SeerrVideo,
    index: usize,
    metrics: &DisplayMetrics,
) -> Option<gpui::AnyElement> {
    let url = trailer_url(trailer)?;
    let title = trailer
        .name
        .clone()
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| "Watch trailer".to_string());
    let thumbnail = (!trailer.key.is_empty())
        .then(|| format!("https://i.ytimg.com/vi/{}/mqdefault.jpg", trailer.key));
    let card_url = url.clone();
    let card_id = SharedString::from(format!("seerr-trailer-{index}-{}", trailer.key));
    let card = div()
        .id(card_id)
        .w(px(metrics.s(188.)))
        .flex_shrink_0()
        .rounded(radii::control())
        .bg(colors::details_card_bg())
        .border_1()
        .border_color(colors::border_faint())
        .cursor(CursorStyle::PointingHand)
        .hover(|style| style.bg(colors::pill_hover()))
        .on_click(move |_, _, cx| cx.open_url(&card_url))
        .child(
            div()
                .relative()
                .h(px(metrics.s(104.)))
                .w_full()
                .rounded(radii::control())
                .overflow_hidden()
                .bg(colors::card_placeholder())
                .when_some(thumbnail, |card, uri| {
                    card.child(
                        img(SharedUri::from(uri))
                            .size_full()
                            .object_fit(ObjectFit::Cover),
                    )
                })
                .when(trailer.key.is_empty(), |card| {
                    card.flex().items_center().justify_center().child(icon(
                        IconName::Video,
                        24.,
                        colors::text_subtle(),
                    ))
                })
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .bg(colors::overlay_heavy())
                        .opacity(0.48)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(IconName::Youtube, 28., colors::white())),
                ),
        )
        .child(
            div()
                .px(px(metrics.s(10.)))
                .py(px(metrics.s(8.)))
                .flex()
                .items_center()
                .gap(px(metrics.s(6.)))
                .text_size(px(metrics.t(11.)))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(colors::text_secondary())
                .child(icon(IconName::Youtube, 13., colors::text_subtle()))
                .child(div().flex_1().min_w_0().truncate().child(title)),
        );
    Some(card.into_any_element())
}

fn trailer_url(video: &SeerrVideo) -> Option<String> {
    video
        .url
        .clone()
        .filter(|url| is_http_url(url))
        .or_else(|| {
            (!video.key.is_empty())
                .then(|| format!("https://www.youtube.com/watch?v={}", video.key))
        })
}

fn is_http_url(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}

fn detail_link_row(
    icon_name: IconName,
    label: &'static str,
    url: String,
    metrics: &DisplayMetrics,
) -> impl IntoElement {
    let valid = is_http_url(&url);
    let display_url = url.clone();
    let click_url = url.clone();
    div()
        .id(SharedString::from(format!("seerr-link-{label}")))
        .items_start()
        .flex()
        .gap(px(metrics.s(8.)))
        .text_size(px(metrics.t(12.)))
        .line_height(px(metrics.lh(18.)))
        .when(valid, |row| {
            row.cursor(CursorStyle::PointingHand)
                .on_click(move |_, _, cx| cx.open_url(&click_url))
        })
        .child(icon(icon_name, metrics.s(14.), colors::accent()))
        .child(
            div()
                .w(px(metrics.s(88.)))
                .flex_shrink_0()
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(colors::text_muted())
                .child(format!("{label}:")),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(if valid {
                    colors::accent()
                } else {
                    colors::text_secondary()
                })
                .child(display_url),
        )
        .when(valid, |row| {
            row.child(icon(
                IconName::ExternalLink,
                metrics.s(13.),
                colors::accent(),
            ))
        })
}

#[derive(Clone)]
struct SiteRating {
    label: String,
    values: Vec<(String, String)>,
    icon: IconName,
    color: Hsla,
}

fn render_rating_badges(ratings: &[SiteRating], metrics: &DisplayMetrics) -> impl IntoElement {
    div().flex().flex_wrap().gap(px(metrics.s(8.))).children(
        ratings.iter().cloned().enumerate().map(|(index, rating)| {
            div()
                .id(SharedString::from(format!("seerr-rating-{index}")))
                .px(px(metrics.s(10.)))
                .py(px(metrics.s(8.)))
                .rounded(radii::control())
                .bg(colors::details_card_bg())
                .border_1()
                .border_color(colors::border_faint())
                .flex()
                .items_center()
                .gap(px(metrics.s(7.)))
                .child(icon(rating.icon, metrics.s(17.), rating.color))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(metrics.s(1.)))
                        .child(
                            div()
                                .text_size(px(metrics.t(10.)))
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(colors::text_muted())
                                .child(rating.label),
                        )
                        .children(rating.values.into_iter().map(|(label, value)| {
                            div()
                                .flex()
                                .items_center()
                                .gap(px(metrics.s(5.)))
                                .text_size(px(metrics.t(11.)))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rating.color)
                                .child(
                                    div()
                                        .text_color(colors::text_muted())
                                        .child(format!("{label}:")),
                                )
                                .child(value)
                        })),
                )
        }),
    )
}

fn format_currency(value: i64) -> String {
    let value = value as f64;
    if value >= 1_000_000_000. {
        format!("${:.1}B", value / 1_000_000_000.)
    } else if value >= 1_000_000. {
        format!("${:.1}M", value / 1_000_000.)
    } else if value >= 1_000. {
        format!("${:.0}K", value / 1_000.)
    } else {
        format!("${value:.0}")
    }
}

fn rating_entries(value: &serde_json::Value) -> Vec<SiteRating> {
    let Some(object) = value.as_object() else {
        return Vec::new();
    };
    let mut entries = Vec::new();
    let has_rotten_tomatoes = object.contains_key("rt")
        || object.contains_key("rottenTomatoes")
        || object.contains_key("rotten_tomatoes");
    if !has_rotten_tomatoes
        && (object.contains_key("criticsScore")
            || object.contains_key("criticScore")
            || object.contains_key("critics")
            || object.contains_key("audienceScore")
            || object.contains_key("audience"))
    {
        let mut values = Vec::new();
        for key in [
            "criticsScore",
            "criticScore",
            "critics",
            "audienceScore",
            "audience",
        ] {
            if let Some(number) = object.get(key).and_then(rating_number) {
                let label = if key.starts_with("critic") {
                    "Critics"
                } else {
                    "Audience"
                };
                if values.iter().any(|(existing, _)| existing == label) {
                    continue;
                }
                values.push((label.to_string(), format!("{number:.0}%")));
            }
        }
        if !values.is_empty() {
            entries.push(SiteRating {
                label: "Rotten Tomatoes".to_string(),
                values,
                icon: IconName::RottenTomatoes,
                color: colors::emerald_light(),
            });
        }
    }
    for (source, source_value) in object {
        if matches!(
            source.as_str(),
            "criticsScore" | "criticScore" | "critics" | "audienceScore" | "audience"
        ) {
            continue;
        }
        let (label, icon, color, percentage) = match source.as_str() {
            "imdb" => ("IMDb", IconName::Imdb, colors::amber_light(), false),
            "rt" | "rottenTomatoes" | "rotten_tomatoes" => (
                "Rotten Tomatoes",
                IconName::RottenTomatoes,
                colors::emerald_light(),
                true,
            ),
            "metacritic" => (
                "Metacritic",
                IconName::Metacritic,
                colors::cyan_light(),
                false,
            ),
            "tmdb" => ("TMDB", IconName::Film, colors::accent(), false),
            other => (other, IconName::Star, colors::text_secondary(), false),
        };
        let Some(source_values) = source_value.as_object() else {
            let Some(number) = rating_number(source_value) else {
                continue;
            };
            entries.push(SiteRating {
                label: label.to_string(),
                values: vec![(
                    "Score".to_string(),
                    if percentage {
                        format!("{number:.0}%")
                    } else {
                        format!("{number:.1}")
                    },
                )],
                icon,
                color,
            });
            continue;
        };
        let mut rating_values = Vec::new();
        for key in [
            "rating",
            "score",
            "criticsScore",
            "criticScore",
            "critics",
            "audienceScore",
            "audience",
            "value",
        ] {
            let Some(number) = source_values.get(key).and_then(rating_number) else {
                continue;
            };
            let metric_label = match key {
                "criticsScore" | "criticScore" | "critics" => "Critics",
                "audienceScore" | "audience" => "Audience",
                "rating" => "Rating",
                _ => "Score",
            };
            if rating_values
                .iter()
                .any(|(existing, _)| existing == metric_label)
            {
                continue;
            }
            let formatted = if percentage {
                format!("{number:.0}%")
            } else {
                format!("{number:.1}")
            };
            rating_values.push((metric_label.to_string(), formatted));
        }
        if !rating_values.is_empty() {
            entries.push(SiteRating {
                label: label.to_string(),
                values: rating_values,
                icon,
                color,
            });
        }
    }
    entries
}

fn rating_number(value: &serde_json::Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str().and_then(|value| value.parse().ok()))
}

fn primary_button(
    id: &'static str,
    label: &'static str,
    disabled: bool,
    click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .cursor(if disabled {
            CursorStyle::Arrow
        } else {
            CursorStyle::PointingHand
        })
        .h(px(42.))
        .px(px(18.))
        .rounded(radii::pill())
        .bg(if disabled {
            colors::with_alpha(colors::accent(), 0.55)
        } else {
            colors::accent()
        })
        .flex()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .text_size(px(12.))
        .font_weight(gpui::FontWeight::BOLD)
        .text_color(colors::on_accent())
        .on_click(click)
        .when(disabled, |button| {
            button.child(spinner("seerr-button-loading", 13., colors::on_accent()))
        })
        .when(!disabled && label == "Request", |button| {
            button.child(icon(IconName::CloudDownload, 14., colors::on_accent()))
        })
        .child(label)
}

fn quiet_button(
    id: &'static str,
    label: &'static str,
    click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .cursor(CursorStyle::PointingHand)
        .px(px(12.))
        .py(px(8.))
        .rounded(radii::pill())
        .bg(colors::nav_pill_bg())
        .text_size(px(11.))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(colors::text_secondary())
        .flex()
        .items_center()
        .gap(px(6.))
        .hover(|style| style.bg(colors::pill_hover()))
        .on_click(click)
        .child(label)
        .when(label == "Close", |button| {
            button.child(icon(IconName::X, 13., colors::text_secondary()))
        })
}

fn filter_pill(
    id: String,
    label: String,
    selected: bool,
    click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(SharedString::from(id))
        .cursor(CursorStyle::PointingHand)
        .px(px(11.))
        .py(px(7.))
        .rounded(radii::pill())
        .bg(if selected {
            colors::accent()
        } else {
            colors::nav_pill_bg()
        })
        .text_size(px(11.))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(if selected {
            colors::on_accent()
        } else {
            colors::text_secondary()
        })
        .hover(|style| style.bg(colors::pill_hover()))
        .on_click(click)
        .child(label)
}

fn error_banner(error: &str) -> impl IntoElement {
    div()
        .w_full()
        .px(px(12.))
        .py(px(10.))
        .rounded(radii::control())
        .bg(colors::red_tint())
        .border_1()
        .border_color(colors::red_border())
        .flex()
        .items_center()
        .gap(px(8.))
        .text_size(px(12.))
        .text_color(colors::red_light())
        .child(icon(IconName::AlertCircle, 15., colors::red_light()))
        .child(div().flex_1().min_w_0().child(error.to_string()))
}
