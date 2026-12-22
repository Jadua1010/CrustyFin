//! Seerr-backed page for browsing titles and managing requests.

use std::collections::HashSet;

use gpui::{
    AppContext, Context, CursorStyle, Entity, Focusable, IntoElement, ObjectFit, SharedString,
    SharedUri, Subscription, Window, div, img, prelude::*, px,
};

use crate::backend::seerr::{SeerrMedia, SeerrRecommendationSeed, SeerrService};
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
    Requested,
    Downloading,
    Search,
}

impl SeerrTab {
    fn label(self) -> &'static str {
        match self {
            Self::Movies => "Movies",
            Self::Series => "Series",
            Self::Recommendations => "For you",
            Self::Requested => "Requested",
            Self::Downloading => "Downloading",
            Self::Search => "Search",
        }
    }
}

pub struct SeerrPage {
    app_state: Entity<CrustyFinState>,
    service: Option<SeerrService>,
    username_input: Entity<TextInput>,
    password_input: Entity<TextInput>,
    search_input: Entity<TextInput>,
    tab: SeerrTab,
    results: Vec<SeerrMedia>,
    signed_in_as: Option<String>,
    loading: bool,
    error: Option<String>,
    requesting_id: Option<i64>,
    requested_ids: HashSet<i64>,
    selected_media: Option<SeerrMedia>,
    remember_session: bool,
    request_epoch: u64,
    _subs: Vec<Subscription>,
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
            tab: SeerrTab::Movies,
            results: Vec::new(),
            signed_in_as,
            loading: false,
            error,
            requesting_id: None,
            requested_ids: HashSet::new(),
            selected_media: None,
            remember_session,
            request_epoch: 0,
            _subs: vec![sub_login, sub_search],
        };
        if page.signed_in_as.is_some() {
            page.load_tab(SeerrTab::Movies, cx);
        }
        page
    }

    fn login(&mut self, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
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
                let results = service.discover("movie").await?;
                anyhow::Ok((account, results))
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                if this.request_epoch != epoch {
                    return;
                }
                this.loading = false;
                match result {
                    Ok((account, results)) => {
                        this.signed_in_as = Some(account.name);
                        this.results = results;
                        this.tab = SeerrTab::Movies;
                        this.error = None;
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
            cx.notify();
            return;
        }
        self.load_tab(tab, cx);
    }

    fn load_tab(&mut self, tab: SeerrTab, cx: &mut Context<Self>) {
        let Some(service) = self.service.clone() else {
            return;
        };
        let recommendation_seeds = if tab == SeerrTab::Recommendations {
            self.recommendation_seeds(cx)
        } else {
            Vec::new()
        };
        self.loading = true;
        self.error = None;
        let epoch = self.begin_request();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = crate::tokio_rt::run_tokio(async move {
                match tab {
                    SeerrTab::Movies => service.discover("movie").await,
                    SeerrTab::Series => service.discover("tv").await,
                    SeerrTab::Recommendations => {
                        service.recommendations(&recommendation_seeds).await
                    }
                    SeerrTab::Requested | SeerrTab::Downloading => service.requests().await,
                    SeerrTab::Search => Ok(Vec::new()),
                }
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                if this.request_epoch != epoch {
                    return;
                }
                this.loading = false;
                match result {
                    Ok(mut results) => {
                        if tab == SeerrTab::Requested {
                            results.retain(|media| {
                                matches!(
                                    media.media_info.as_ref().and_then(|info| info.status),
                                    Some(2 | 3 | 4)
                                )
                            });
                        } else if tab == SeerrTab::Downloading {
                            results.retain(|media| {
                                media.media_info.as_ref().and_then(|info| info.status) == Some(3)
                            });
                        }
                        this.results = results;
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

    fn request_media(&mut self, media: SeerrMedia, cx: &mut Context<Self>) {
        if self.requesting_id.is_some() || self.requested_ids.contains(&media.id) {
            return;
        }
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
                service.request_media(&media).await?;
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

    fn begin_request(&mut self) -> u64 {
        self.request_epoch = self.request_epoch.wrapping_add(1);
        self.request_epoch
    }

    fn open_details(&mut self, media: SeerrMedia, cx: &mut Context<Self>) {
        self.selected_media = Some(media);
        cx.notify();
    }

    pub fn close_details(&mut self, cx: &mut Context<Self>) {
        self.selected_media = None;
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
                        this.requested_ids.clear();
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
                    .child(self.render_catalog(cx))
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
                                    .child("Sign in with the same account you use for Jadua Media. Search the full Seerr catalog, even when a title is not in Jellyfin yet."),
                            ),
                    )
                    .child(input_field("Username", self.username_input.clone()))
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
                                            .child("Saves your Seerr session, never your password."),
                                    ),
                            ),
                    )
                    .when_some(self.error.as_ref(), |body, error| {
                        body.child(error_banner(error))
                    })
                    .child(primary_button(
                        "seerr-login",
                        if self.loading { "Connecting..." } else { "Sign in to Seerr" },
                        self.loading,
                        cx.listener(|this, _, _, cx| this.login(cx)),
                    ))
                    .child(
                        div()
                            .text_size(px(11.))
                            .line_height(px(16.))
                            .text_color(colors::text_subtle())
                            .child("The requested Jellyfin and Seerr services use HTTP, so your password is not encrypted in transit."),
                    ),
            )
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tabs = [
            SeerrTab::Recommendations,
            SeerrTab::Movies,
            SeerrTab::Series,
            SeerrTab::Requested,
            SeerrTab::Downloading,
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
            .when(self.tab == SeerrTab::Search, |toolbar| {
                toolbar
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(220.))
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
                    ))
            })
    }

    fn render_catalog(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = self.tab;
        let no_recommendation_seeds =
            tab == SeerrTab::Recommendations && self.recommendation_seeds(cx).is_empty();
        let cards = self
            .results
            .iter()
            .map(|media| self.render_media_card(media, cx))
            .collect::<Vec<_>>();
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
                                SeerrTab::Movies => "Popular movies",
                                SeerrTab::Series => "Popular series",
                                SeerrTab::Recommendations => "Picked for you",
                                SeerrTab::Requested => "Your requests",
                                SeerrTab::Downloading => "On the way",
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
                                SeerrTab::Requested => "Titles you have requested through Seerr.",
                                SeerrTab::Downloading => "Requests approved and currently being downloaded.",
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
                                    } else if tab == SeerrTab::Requested {
                                        "No requests yet"
                                    } else if tab == SeerrTab::Downloading {
                                        "Nothing is downloading right now"
                                    } else {
                                        "No titles to show right now"
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(colors::text_muted())
                                    .child("Your Seerr requests and recommendations will appear here."),
                            ),
                    )
                },
            )
            .when(!self.results.is_empty(), |body| {
                body.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .gap(px(18.))
                        .children(cards),
                )
            })
    }

    fn render_media_card(
        &self,
        media: &SeerrMedia,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let request_status = media.request_status().or_else(|| {
            self.requested_ids
                .contains(&media.id)
                .then_some("Requested")
        });
        let requested = request_status.is_some();
        let requesting = self.requesting_id == Some(media.id);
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
                    .id(SharedString::from(format!("discover-poster-{}", media.id)))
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
                            .id(SharedString::from(format!("seerr-title-{}", media.id)))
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
            .child(if requested {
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
    let poster = media
        .poster_path
        .as_deref()
        .filter(|path| path.starts_with('/'))
        .map(|path| format!("https://image.tmdb.org/t/p/w500{path}"));
    let has_poster = poster.is_some();
    let status = media.request_status();
    let requesting = page.read(cx).requesting_id == Some(media.id);
    let details_width = metrics
        .s(820.)
        .min((metrics.vw - metrics.s(48.)).max(metrics.s(380.)));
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
                .max_h_full()
                .p(px(metrics.s(24.)))
                .rounded(radii::wizard())
                .bg(colors::surface())
                .border_1()
                .border_color(colors::border_subtle())
                .shadow_2xl()
                .flex()
                .gap(px(metrics.s(24.)))
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .w(px(metrics.s(240.)))
                        .h(px(metrics.s(360.)))
                        .flex_shrink_0()
                        .rounded(radii::control())
                        .overflow_hidden()
                        .bg(colors::card_placeholder())
                        .when_some(poster, |container, uri| {
                            container.child(
                                img(SharedUri::from(uri))
                                    .size_full()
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
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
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
                                                .text_size(px(metrics.t(25.)))
                                                .font_weight(gpui::FontWeight::BLACK)
                                                .text_color(colors::text_primary())
                                                .child(title),
                                        )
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
                        .when_some(
                            media.vote_average.filter(|rating| *rating > 0.0),
                            |details, rating| {
                                details.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(7.))
                                        .text_size(px(metrics.t(13.)))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(colors::amber_light())
                                        .child(icon(
                                            IconName::Star,
                                            metrics.s(15.),
                                            colors::amber_light(),
                                        ))
                                        .child(format!("{rating:.1} / 10")),
                                )
                            },
                        )
                        .child(
                            div()
                                .id("discover-details-overview")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .text_size(px(metrics.t(13.)))
                                .line_height(px(metrics.lh(20.)))
                                .text_color(colors::text_secondary())
                                .child(overview),
                        )
                        .when_some(status, |details, status| {
                            details.child(
                                div()
                                    .text_size(px(metrics.t(12.)))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(colors::text_muted())
                                    .child(status),
                            )
                        })
                        .when(status.is_none(), |details| {
                            details.child(primary_button(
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
                            ))
                        }),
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
