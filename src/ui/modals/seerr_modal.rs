use std::collections::HashSet;

use gpui::{
    AppContext, Context, CursorStyle, Entity, Focusable, IntoElement, ObjectFit, SharedString,
    SharedUri, Subscription, Window, div, img, prelude::*, px,
};

use crate::backend::seerr::{SeerrMedia, SeerrService};
use crate::ui::app_state::CrustyFinState;
use crate::ui::icons::{IconName, icon, spinner};
use crate::ui::theme::{colors, radii};
use crate::ui::widgets::text_input::{TextInput, TextInputEvent};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SeerrTab {
    Movies,
    Series,
    Recommendations,
    Search,
}

impl SeerrTab {
    fn label(self) -> &'static str {
        match self {
            Self::Movies => "Movies",
            Self::Series => "Series",
            Self::Recommendations => "For you",
            Self::Search => "Search",
        }
    }
}

pub struct SeerrModal {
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
    request_epoch: u64,
    _subs: Vec<Subscription>,
}

impl SeerrModal {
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

        let (service, error, signed_in_as) = {
            let state = app_state.read(cx);
            let service = state.seerr.clone();
            let error = state.seerr_init_error.clone();
            let signed_in_as = service.as_ref().and_then(SeerrService::signed_in_as);
            (service, error, signed_in_as)
        };
        let mut modal = Self {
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
            request_epoch: 0,
            _subs: vec![sub_login, sub_search],
        };
        if modal.signed_in_as.is_some() {
            modal.load_tab(SeerrTab::Movies, cx);
        }
        modal
    }

    pub fn focus_initial(&self, window: &mut Window, cx: &gpui::App) {
        let username = self.username_input.read(cx);
        if username.text().is_empty() {
            username.focus_handle(cx).focus(window);
        } else {
            self.password_input.read(cx).focus_handle(cx).focus(window);
        }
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
        self.loading = true;
        self.error = None;
        let epoch = self.begin_request();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = crate::tokio_rt::run_tokio(async move {
                let account = service.login(&username, &password).await?;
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
        if tab == SeerrTab::Search {
            self.results.clear();
            cx.notify();
            return;
        }
        self.load_tab(tab, cx);
    }

    fn load_tab(&mut self, tab: SeerrTab, cx: &mut Context<Self>) {
        let Some(service) = self.service.clone() else {
            return;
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
                    SeerrTab::Recommendations => service.recommendations().await,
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
                    Ok(results) => this.results = results,
                    Err(error) => this.error = Some(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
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

    fn logout(&mut self, cx: &mut Context<Self>) {
        let Some(service) = self.service.clone() else {
            self.error = Some("The Seerr connection could not be initialized.".into());
            cx.notify();
            return;
        };
        self.loading = true;
        self.error = None;
        let epoch = self.begin_request();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = crate::tokio_rt::run_tokio(async move { service.logout().await }).await;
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

    fn close(&self, cx: &mut Context<Self>) {
        self.app_state.update(cx, |state, cx| {
            state.active_modal = None;
            cx.notify();
        });
    }
}

impl Render for SeerrModal {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_signed_in = self.signed_in_as.is_some();
        super::modal_backdrop("seerr-overlay")
            .items_center()
            .p(px(24.))
            .child(
                div()
                    .id("seerr-panel")
                    .relative()
                    .w(px(1120.))
                    .max_w_full()
                    .h(px(820.))
                    .max_h_full()
                    .flex()
                    .flex_col()
                    .rounded(radii::wizard())
                    .bg(colors::surface())
                    .border_1()
                    .border_color(colors::border_subtle())
                    .shadow_2xl()
                    .overflow_hidden()
                    .child(
                        div()
                            .px(px(26.))
                            .py(px(18.))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(18.))
                            .border_b_1()
                            .border_color(colors::border_faint())
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(12.))
                                    .child(
                                        div()
                                            .size(px(42.))
                                            .rounded(px(13.))
                                            .bg(colors::accent())
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(icon(
                                                IconName::Sparkles,
                                                20.,
                                                colors::on_accent(),
                                            )),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(3.))
                                            .child(
                                                div()
                                                    .text_size(px(19.))
                                                    .font_weight(gpui::FontWeight::BLACK)
                                                    .text_color(colors::text_primary())
                                                    .child("Jadua Discover"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .text_color(colors::text_muted())
                                                    .child("Browse, discover and request on Seerr"),
                                            ),
                                    ),
                            )
                            .when(is_signed_in, |header| {
                                header.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(12.))
                                        .child(
                                            div()
                                                .text_size(px(12.))
                                                .text_color(colors::text_secondary())
                                                .child(format!(
                                                    "Signed in as {}",
                                                    self.signed_in_as
                                                        .as_deref()
                                                        .unwrap_or_default()
                                                )),
                                        )
                                        .child(quiet_button(
                                            "seerr-logout",
                                            "Sign out",
                                            cx.listener(|this, _, _, cx| this.logout(cx)),
                                        )),
                                )
                            })
                            .child(quiet_button(
                                "seerr-close",
                                "Close",
                                cx.listener(|this, _, _, cx| this.close(cx)),
                            )),
                    )
                    .when(!is_signed_in, |panel| panel.child(self.render_login(cx)))
                    .when(is_signed_in, |panel| {
                        panel
                            .child(self.render_toolbar(cx))
                            .child(self.render_catalog(cx))
                    }),
            )
    }
}

impl SeerrModal {
    fn render_login(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .items_center()
            .justify_center()
            .p(px(32.))
            .child(
                div()
                    .w(px(460.))
                    .max_w_full()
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
            SeerrTab::Movies,
            SeerrTab::Series,
            SeerrTab::Recommendations,
            SeerrTab::Search,
        ];
        div()
            .px(px(24.))
            .py(px(14.))
            .flex()
            .items_center()
            .gap(px(8.))
            .border_b_1()
            .border_color(colors::border_faint())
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
                            .min_w_0()
                            .h(px(40.))
                            .px(px(12.))
                            .rounded(radii::control())
                            .bg(colors::modal_wizard())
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
        let mut rows = Vec::new();
        for media in &self.results {
            rows.push(self.render_media_row(media, cx));
        }
        div()
            .id("seerr-results-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(24.))
            .py(px(20.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .when_some(self.error.as_ref(), |body, error| body.child(error_banner(error)))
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
                        .child("Loading Seerr catalog..."),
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
                            .py(px(60.))
                            .child(icon(IconName::Search, 25., colors::text_subtle()))
                            .child(
                                div()
                                    .text_size(px(14.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(colors::text_secondary())
                                    .child(if tab == SeerrTab::Search {
                                        "Search for a movie or series"
                                    } else {
                                        "No titles to show right now"
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(colors::text_muted())
                                    .child("Seerr lets you request titles that are not in your Jellyfin library yet."),
                            ),
                    )
                },
            )
            .children(rows)
    }

    fn render_media_row(
        &self,
        media: &SeerrMedia,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let request_status = media.request_status().or_else(|| {
            self.requested_ids
                .contains(&media.id)
                .then_some("Already requested")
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
        let overview = media
            .overview
            .as_deref()
            .unwrap_or("No synopsis is available.")
            .to_string();
        let poster = media
            .poster_path
            .as_deref()
            .filter(|path| path.starts_with('/'))
            .map(|path| format!("https://image.tmdb.org/t/p/w185{path}"));
        let has_poster = poster.is_some();

        div()
            .w_full()
            .p(px(12.))
            .rounded(radii::control())
            .bg(colors::card_placeholder())
            .border_1()
            .border_color(colors::border_faint())
            .flex()
            .items_center()
            .gap(px(16.))
            .child(
                div()
                    .w(px(74.))
                    .h(px(110.))
                    .flex_shrink_0()
                    .rounded(px(7.))
                    .overflow_hidden()
                    .bg(colors::surface())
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
                            22.,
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
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(px(9.))
                            .child(
                                div()
                                    .text_size(px(16.))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(colors::text_primary())
                                    .child(title),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(colors::text_muted())
                                    .child(format!("{kind} · {year}")),
                            )
                            .when_some(
                                media.vote_average.filter(|score| *score > 0.0),
                                |row, score| {
                                    row.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .text_size(px(11.))
                                            .text_color(colors::amber_light())
                                            .child(icon(IconName::Star, 11., colors::amber_light()))
                                            .child(format!("{score:.1}")),
                                    )
                                },
                            ),
                    )
                    .child(
                        div()
                            .max_h(px(42.))
                            .overflow_hidden()
                            .text_size(px(12.))
                            .line_height(px(18.))
                            .text_color(colors::text_secondary())
                            .child(overview),
                    ),
            )
            .child(if requested {
                div()
                    .flex_shrink_0()
                    .px(px(14.))
                    .py(px(9.))
                    .rounded(radii::pill())
                    .bg(colors::nav_pill_bg())
                    .text_size(px(11.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(colors::text_muted())
                    .child(request_status.unwrap_or("Already requested"))
                    .into_any_element()
            } else {
                div()
                    .id(SharedString::from(format!("seerr-request-{}", media.id)))
                    .flex_shrink_0()
                    .cursor(CursorStyle::PointingHand)
                    .px(px(14.))
                    .py(px(9.))
                    .rounded(radii::pill())
                    .bg(colors::accent())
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
