#![allow(dead_code)]

use crate::i18n::{tr, trf};
use crate::ui::widgets::ellipsis_text::ellipsis;
use gpui::{
    AnimationExt, AppContext, Context, CursorStyle, Entity, IntoElement, SharedString,
    Subscription, Window, div, linear_color_stop, linear_gradient, prelude::*, px,
};

use crate::backend::{
    jellyfin::PublicServerInfo,
    models::{JellyfinPublicUser, JellyfinServer, JellyfinSession},
    normalizer::{build_user_avatar_url, server_urls_equal},
};
use crate::ui::app_state::CrustyFinState;
use crate::ui::icons::{IconName, app_logo, icon, spinner};
use crate::ui::theme::{self, colors, radii};
use crate::ui::widgets::cover_image::circle_avatar_img;
use crate::ui::widgets::text_input::{TextInput, TextInputEvent};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WizardStep {
    Server = 1,
    Profile = 2,
    Ready = 3,
}

pub struct StartupWizardModal {
    app_state: Entity<CrustyFinState>,
    step: WizardStep,

    url_input: Entity<TextInput>,
    remote_url_input: Entity<TextInput>,
    name_input: Entity<TextInput>,
    manual_user_input: Entity<TextInput>,
    manual_pass_input: Entity<TextInput>,
    unlock_pass_input: Entity<TextInput>,
    _subs: Vec<Subscription>,

    is_testing: bool,
    test_ok: Option<PublicServerInfo>,
    test_ping_ms: Option<u64>,
    test_error: Option<String>,

    verified_url: String,
    verified_local_url: Option<String>,
    verified_remote_url: Option<String>,
    server_name: String,

    loading_users: bool,
    public_users: Vec<JellyfinPublicUser>,
    selected_user: Option<JellyfinPublicUser>,
    manual_mode: bool,
    is_logging_in: bool,
    auth_error: Option<String>,

    ready_session: Option<JellyfinSession>,
}

impl StartupWizardModal {
    pub fn new(app_state: Entity<CrustyFinState>, cx: &mut Context<Self>) -> Self {
        let url_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_initial_value(crate::backend::REQUIRED_JELLYFIN_URL)
                .monospace(true)
                .text_size(px(crate::ui::theme::ft(13.)))
        });
        let remote_url_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder(tr("https://jellyfin.example.com (optional)"))
                .monospace(true)
                .text_size(px(crate::ui::theme::ft(13.)))
        });
        let name_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder(tr("Home Media Server (optional)"))
                .text_size(px(crate::ui::theme::ft(13.)))
        });
        let manual_user_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder(tr("Username"))
                .text_size(px(crate::ui::theme::ft(13.)))
        });
        let manual_pass_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder(tr("Password"))
                .password(true)
                .text_size(px(crate::ui::theme::ft(13.)))
        });
        let unlock_pass_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder(tr("Enter password..."))
                .password(true)
                .centered(true)
                .text_size(px(crate::ui::theme::ft(14.)))
        });

        let sub1 = cx.subscribe(&url_input, |this, _, ev: &TextInputEvent, cx| {
            if matches!(ev, TextInputEvent::Submit(_)) {
                this.test_and_continue(false, cx);
            } else {
                this.test_error = None;
                this.test_ok = None;
                cx.notify();
            }
        });
        let sub_remote = cx.subscribe(&remote_url_input, |this, _, ev: &TextInputEvent, cx| {
            if matches!(ev, TextInputEvent::Submit(_)) {
                this.test_and_continue(false, cx);
            } else {
                this.test_error = None;
                this.test_ok = None;
                cx.notify();
            }
        });
        let sub2 = cx.subscribe(&unlock_pass_input, |this, _, ev: &TextInputEvent, cx| {
            if matches!(ev, TextInputEvent::Submit(_)) {
                this.submit_selected_user_login(cx);
            }
        });
        let sub3 = cx.subscribe(&manual_pass_input, |this, _, ev: &TextInputEvent, cx| {
            if matches!(ev, TextInputEvent::Submit(_)) {
                this.submit_manual_login(cx);
            }
        });

        Self {
            app_state,
            step: WizardStep::Server,
            url_input,
            remote_url_input,
            name_input,
            manual_user_input,
            manual_pass_input,
            unlock_pass_input,
            _subs: vec![sub1, sub_remote, sub2, sub3],
            is_testing: false,
            test_ok: None,
            test_ping_ms: None,
            test_error: None,
            verified_url: String::new(),
            verified_local_url: None,
            verified_remote_url: None,
            server_name: String::new(),
            loading_users: false,
            public_users: Vec::new(),
            selected_user: None,
            manual_mode: false,
            is_logging_in: false,
            auth_error: None,
            ready_session: None,
        }
    }

    pub fn focus_initial(&self, _window: &mut Window, _cx: &gpui::App) {}

    fn test_and_continue(&mut self, advance_if_ok: bool, cx: &mut Context<Self>) {
        if self.is_testing {
            return;
        }
        let raw_primary = crate::backend::REQUIRED_JELLYFIN_URL.to_string();
        let raw_remote = String::new();
        let (local_ep, remote_ep) =
            match crate::backend::normalizer::validate_dual_endpoints(&raw_primary, &raw_remote) {
                Ok(eps) => eps,
                Err(msg) => {
                    self.test_error = Some(msg);
                    cx.notify();
                    return;
                }
            };

        let custom_name = "Jadua Media".to_string();
        let jf = self.app_state.read(cx).jellyfin.clone();

        let cache = self.app_state.read(cx).cache.clone();
        self.is_testing = true;
        self.test_error = None;
        self.test_ok = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let l_req = local_ep.clone();
            let r_req = remote_ep.clone();
            let res = crate::tokio_rt::run_tokio(async move {
                let expected = cache.expected_identity(l_req.as_deref(), r_req.as_deref())?;
                let ep = jf
                    .resolve_verified_endpoint(
                        l_req.as_deref(),
                        r_req.as_deref(),
                        expected.as_deref(),
                    )
                    .await?;
                let users = jf.get_public_users(&ep.url).await.unwrap_or_default();
                anyhow::Ok((ep, users))
            })
            .await;

            let _ = this.update(cx, |this, cx| {
                this.is_testing = false;
                match res {
                    Ok((ep, users)) => {
                        let sname = if custom_name.is_empty()
                            || (!this.verified_url.is_empty()
                                && !server_urls_equal(&this.verified_url, &ep.url)
                                && custom_name == this.server_name)
                        {
                            ep.info.server_name.clone()
                        } else {
                            custom_name
                        };
                        if this.name_input.read(cx).text().trim().is_empty()
                            || (!this.verified_url.is_empty()
                                && !server_urls_equal(&this.verified_url, &ep.url))
                        {
                            this.name_input
                                .update(cx, |i, cx| i.set_text(sname.clone(), cx));
                        }
                        this.verified_url = ep.url;
                        this.verified_local_url = local_ep;
                        this.verified_remote_url = remote_ep;
                        this.server_name = sname;
                        this.test_ping_ms = Some(ep.ping_ms);
                        this.test_ok = Some(ep.info);
                        this.public_users = users;
                        if advance_if_ok {
                            this.manual_mode = this.public_users.is_empty();
                            this.step = WizardStep::Profile;
                        }
                    }
                    Err(e) => {
                        this.test_error = Some(crate::backend::jellyfin::user_facing_error(&e));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn authenticate_user(&mut self, username: String, password: String, cx: &mut Context<Self>) {
        if self.is_logging_in {
            return;
        }
        let url = self.verified_url.clone();
        let local_ep = self.verified_local_url.clone();
        let remote_ep = self.verified_remote_url.clone();
        let jf = self.app_state.read(cx).jellyfin.clone();
        let cache = self.app_state.read(cx).cache.clone();
        let sname = self.server_name.clone();
        let server_info = self.test_ok.clone();
        let ping_ms = self.test_ping_ms;
        self.is_logging_in = true;
        self.auth_error = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let url_c = url.clone();
            let expected = server_info.as_ref().map(|s| s.id.clone());
            let res = crate::tokio_rt::run_tokio(async move {
                let identity =
                    expected.ok_or_else(|| anyhow::anyhow!(tr("Test the server before signing in")))?;
                jf.resolve_verified_endpoint(None, Some(&url_c), Some(&identity))
                    .await?;
                jf.authenticate(&url_c, &username, &password).await
            })
            .await;

            let _ = this.update(cx, |this, cx| {
                this.is_logging_in = false;
                match res {
                    Ok(mut auth) => {
                        if let Err(e) = auth.bind_server(
                            server_info
                                .as_ref()
                                .map(|s| s.id.as_str())
                                .unwrap_or_default(),
                        ) {
                            this.auth_error = Some(e.to_string());
                            cx.notify();
                            return;
                        }
                        let resolved_sid = auth
                            .server_id
                            .clone()
                            .or_else(|| server_info.as_ref().map(|i| i.id.clone()));
                        if let Err(_err) = cache.upsert_server_endpoints(
                            &JellyfinServer {
                                id: resolved_sid.clone().unwrap_or_else(|| url.clone()),
                                name: sname.clone(),
                                url: url.clone(),
                                local_url: local_ep.clone(),
                                remote_url: remote_ep.clone(),
                                last_connected: Some(chrono::Utc::now().to_rfc3339()),
                                last_user_id: Some(auth.user.id.clone()),
                                last_username: Some(auth.user.name.clone()),
                                ping_ms,
                                version: server_info.as_ref().map(|i| i.version.clone()),
                            },
                            resolved_sid.as_deref(),
                            false,
                        ) {
                            this.auth_error = Some(
                                tr("Could not save the verified server. Check its addresses.").into(),
                            );
                            cx.notify();
                            return;
                        }
                        this.app_state.update(cx, |s, _| {
                            s.server_ping_ms = ping_ms;
                            s.server_version = server_info.as_ref().map(|i| i.version.clone());
                            s.persist_from_cache();
                        });
                        this.ready_session = Some(JellyfinSession {
                            server_url: url,
                            user_id: auth.user.id,
                            username: auth.user.name,
                            token: auth.access_token,
                            server_name: Some(sname),
                            server_id: resolved_sid,
                            primary_image_tag: auth.user.primary_image_tag,
                            local_url: local_ep,
                            remote_url: remote_ep,
                        });
                        this.step = WizardStep::Ready;
                    }
                    Err(e) => {
                        this.auth_error = Some(crate::backend::jellyfin::user_facing_error(&e));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn submit_selected_user_login(&mut self, cx: &mut Context<Self>) {
        if let Some(u) = self.selected_user.clone() {
            let pass = self.unlock_pass_input.read(cx).text().to_string();
            self.unlock_pass_input.update(cx, |i, cx| i.clear(cx));
            self.authenticate_user(u.name, pass, cx);
        }
    }

    fn submit_manual_login(&mut self, cx: &mut Context<Self>) {
        let user = self.manual_user_input.read(cx).text().trim().to_string();
        let pass = self.manual_pass_input.read(cx).text().to_string();
        self.manual_pass_input.update(cx, |i, cx| i.clear(cx));
        if user.is_empty() {
            self.auth_error = Some(tr("Username is required").to_string());
            cx.notify();
            return;
        }
        self.authenticate_user(user, pass, cx);
    }

    fn launch_crustyfin(&mut self, cx: &mut Context<Self>) {
        if let Some(sess) = self.ready_session.clone() {
            self.app_state.update(cx, |s, cx| {
                s.activate_session(sess, cx);
            });
        }
    }
}

impl Render for StartupWizardModal {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        super::modal_backdrop("wizard-overlay")
            .font_family(theme::interface_font())
            .items_center()
            .p(px(24.))
            .child(
                div()
                    .id("wizard-panel")
                    .relative()
                    .w(px(640.))
                    .max_w_full()
                    .max_h_full()
                    .flex()
                    .flex_col()
                    .rounded(radii::wizard())
                    .bg(colors::surface())
                    .border_1()
                    .border_color(colors::border_subtle())
                    .shadow_2xl()
                    .overflow_hidden()
                    // Smooth corner ambient washes (no hard circle edges)
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(radii::wizard())
                            .bg(linear_gradient(
                                135.0,
                                linear_color_stop(colors::with_alpha(colors::emerald(), 0.10), 0.0),
                                linear_color_stop(colors::with_alpha(colors::emerald(), 0.0), 0.42),
                            )),
                    )
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(radii::wizard())
                            .bg(linear_gradient(
                                315.0,
                                linear_color_stop(colors::with_alpha(colors::accent(), 0.08), 0.0),
                                linear_color_stop(colors::with_alpha(colors::accent(), 0.0), 0.42),
                            )),
                    )
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h(px(0.))
                            .flex()
                            .flex_col()
                            // Header + Stepper pills
                            .child(
                                div()
                                    .px(px(28.))
                                    .pt(px(22.))
                                    .pb(px(18.))
                                    .border_b_1()
                                    .border_color(colors::border_faint())
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(12.))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(12.))
                                            .child(
                                                div()
                                                    .size(px(38.))
                                                    .rounded(radii::control())
                                                    .overflow_hidden()
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .child(app_logo(38.)),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .gap(px(2.))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(8.))
                                                            .child(
                                                                div()
                                                                    .text_size(px(crate::ui::theme::ft(16.)))
                                                                    .font_weight(gpui::FontWeight::BLACK)
                                                                    .text_color(colors::text_primary())
.child(tr("CrustyFin Setup")),
                                                            )
                                                            .child(
                                                                div()
                                                                    .px(px(8.))
                                                                    .py(px(1.5))
                                                                    .rounded(radii::pill())
                                                                    .bg(colors::emerald_tint())
                                                                    .border_1()
                                                                    .border_color(colors::emerald_border())
                                                                    .font_family(theme::FONT_MONO)
                                                                    .text_size(px(crate::ui::theme::ft(9.)))
                                                                    .font_weight(gpui::FontWeight::BOLD)
                                                                    .text_color(colors::emerald_light())
                                                                    .child(tr("WIZARD")),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(crate::ui::theme::ft(11.)))
                                                            .text_color(colors::text_muted())
                                                            .child(tr("First-time configuration & profile setup")),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(step_pill(1, tr("Server"), self.step))
                                            .child(div().w(px(10.)).h(px(1.)).bg(colors::border_subtle()))
                                            .child(step_pill(2, tr("Profile"), self.step))
                                            .child(div().w(px(10.)).h(px(1.)).bg(colors::border_subtle()))
                                            .child(step_pill(3, tr("Ready"), self.step)),
                                    ),
                            )
                            // Body per step
                            .child(
                                div()
                                    .id("wiz-body-scroll")
                                    .flex_1()
                                    .min_h(px(0.))
                                    .overflow_y_scroll()
                                    .child(match self.step {
                                        WizardStep::Server => self.render_step_server(cx).into_any_element(),
                                        WizardStep::Profile => self.render_step_profile(cx).into_any_element(),
                                        WizardStep::Ready => self.render_step_ready(cx).into_any_element(),
                                    }),
                            ),
                    )
                    .with_animation(
                        "wiz-fade-in",
                        gpui::Animation::new(std::time::Duration::from_millis(180))
                            .with_easing(gpui::ease_out_quint()),
                        |el, delta| el.opacity(0.15 + delta * 0.85),
                    ),
            )
    }
}

impl StartupWizardModal {
    fn render_step_server(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let has_url = !self.url_input.read(cx).text().trim().is_empty()
            || !self.remote_url_input.read(cx).text().trim().is_empty();
        div()
            .p(px(28.))
            .flex()
            .flex_col()
            .gap(px(16.))
            // Heading + Subtitle matching Tauri wizard
            .child(
                div()
.flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(px(crate::ui::theme::ft(22.)))
                            .font_weight(gpui::FontWeight::BLACK)
                            .text_color(colors::text_primary())
                            .child(tr("Connect your Jellyfin Server")),
                    )
                    .child(
                        div()
                            .text_size(px(crate::ui::theme::ft(13.)))
                            .line_height(px(crate::ui::theme::flh(19.)))
                            .text_color(colors::text_muted())
                            .child(tr("Enter the address you use to reach Jellyfin. If you reach it differently at home and away, add the other address too; CrustyFin uses the home one when it can.")),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(7.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .font_family(theme::FONT_MONO)
                            .text_size(px(crate::ui::theme::ft(11.)))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(colors::text_muted())
                            .child(icon(IconName::Wifi, 12., colors::emerald_light()))
.child(tr("SERVER ADDRESS")),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .flex_1()
                                    .h(px(44.))
                                    .px(px(14.))
                                    .rounded(radii::control())
                                    .bg(colors::modal_wizard())
                                    .border_1()
                                    .border_color(colors::border_medium())
                                    .flex()
                                    .items_center()
                                    .child(div().flex_1().h_full().flex().items_center().text_color(colors::text_primary()).child(crate::backend::REQUIRED_JELLYFIN_URL)),
                            )
                            .child(
                                div()
                                    .id("wiz-test-btn")
                                    .cursor(CursorStyle::PointingHand)
                                    .h(px(44.))
                                    .px(px(18.))
                                    .rounded(radii::control())
                                    .bg(colors::modal_wizard())
                                    .border_1()
                                    .border_color(colors::border_subtle())
                                    .hover(|s| s.bg(colors::pill_hover()).border_color(colors::border_strong()))
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .text_size(px(crate::ui::theme::ft(12.)))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(colors::text_primary())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.test_and_continue(false, cx);
                                    }))
                                    .child(if self.is_testing {
                                        spinner("wiz-test-spinner", 14., colors::emerald_light())
                                            .into_any_element()
                                    } else {
                                        icon(IconName::Wifi, 14., colors::emerald_light())
                                            .into_any_element()
                                    })
                                    .child(if self.is_testing { tr("Testing...") } else { tr("Test") }),
                            ),
                    )
                    .child(
                        div()
                            .pt(px(4.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .font_family(theme::FONT_MONO)
                            .text_size(px(crate::ui::theme::ft(11.)))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(colors::text_muted())
                            .child(icon(IconName::ShieldCheck, 12., colors::emerald_light()))
.child(tr("OTHER ADDRESS (OPTIONAL)")),
                    )
                    .child(
                        div()
                            .h(px(44.))
                            .px(px(14.))
                            .rounded(radii::control())
                            .bg(colors::modal_wizard())
                            .border_1()
                            .border_color(colors::border_subtle())
                            .flex()
                            .items_center()
                            .child(div().flex_1().h_full().flex().items_center().text_size(px(crate::ui::theme::ft(12.))).text_color(colors::text_muted()).child("Managed by Jadua Studios; alternate servers are disabled.")),
                    )
                    .when(
                        {
                            let r_norm = crate::backend::normalizer::normalize_server_url(
                                self.remote_url_input.read(cx).text().trim(),
                            );
                            let p_norm = crate::backend::normalizer::normalize_server_url(
                                self.url_input.read(cx).text().trim(),
                            );
                            (!r_norm.is_empty()
                                && r_norm.to_ascii_lowercase().starts_with("http://")
                                && !crate::backend::normalizer::is_probable_local_url(&r_norm))
                                || (!p_norm.is_empty()
                                    && p_norm.to_ascii_lowercase().starts_with("http://")
                                    && !crate::backend::normalizer::is_probable_local_url(&p_norm))
                        },
                        |col| {
                            col.child(
                                div()
                                    .px(px(10.))
                                    .py(px(6.))
                                    .rounded(px(8.))
                                    .bg(colors::amber_tint())
                                    .border_1()
                                    .border_color(colors::amber_border())
                                    .text_size(px(crate::ui::theme::ft(11.)))
                                    .text_color(colors::amber_light())
                                    .child(tr("An address outside your home network starts with http://, so passwords would travel unencrypted. Use https:// if your server has it.")),
                            )
                        },
                    ),
            )
            // Live test feedback banner
            .when_some(self.test_ok.as_ref(), |col, info| {
                col.child(
                    div()
                        .px(px(14.))
                        .py(px(10.))
                        .rounded(radii::control())
                        .bg(colors::emerald_tint())
                        .border_1()
                        .border_color(colors::emerald_border())
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .text_size(px(crate::ui::theme::ft(12.)))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(colors::emerald_light())
                                .child(icon(IconName::CheckCircle2, 15., colors::emerald_light()))
                                .child(trf("Connected: {} (v{})", &[&info.server_name, &info.version])),
                        )
                        .when_some(self.test_ping_ms, |r, ms| {
                            r.child(
                                div()
                                    .font_family(theme::FONT_MONO)
                                    .text_size(px(crate::ui::theme::ft(11.)))
                                    .text_color(colors::emerald_light())
                                    .child(format!("{}ms", ms)),
                            )
                        }),
                )
            })
            .when_some(self.test_error.as_ref(), |col, err| {
                col.child(
                    div()
                        .w_full()
                        .px(px(14.))
                        .py(px(10.))
                        .rounded(radii::control())
                        .bg(colors::red_tint())
                        .border_1()
                        .border_color(colors::red_border())
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .text_size(px(crate::ui::theme::ft(12.)))
                        .text_color(colors::red_light())
                        .child(
                            div()
                                .flex_shrink_0()
                                .child(icon(IconName::AlertCircle, 15., colors::red_light())),
                        )
                        .child(div().flex_1().min_w_0().child(err.clone())),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(7.))
                    .child(
                        div()
                            .font_family(theme::FONT_MONO)
                            .text_size(px(crate::ui::theme::ft(11.)))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(colors::text_muted())
.child(tr("NAME (OPTIONAL)")),
                    )
                    .child(
                        div()
                            .h(px(44.))
                            .px(px(14.))
                            .rounded(radii::control())
                            .bg(colors::modal_wizard())
                            .border_1()
                            .border_color(colors::border_subtle())
                            .flex()
                            .items_center()
                            .child(div().flex_1().h_full().flex().items_center().text_color(colors::text_primary()).child("Jadua Media")),
                    ),
            )
            // Quick Tips box
            .child(
                div()
                    .p(px(14.))
                    .rounded(radii::control())
                    .bg(colors::ink_alpha(0.025))
                    .border_1()
                    .border_color(colors::border_faint())
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(crate::ui::theme::ft(11.)))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(colors::text_primary())
.child(tr("Quick Tips:")),
                    )
                    .child(tip_row(tr("Running on same PC: use"), "http://localhost:8096"))
                    .child(tip_row(tr("Local Home Network: use your server IP, like"), "http://192.168.1.100:8096"))
                    .child(tip_row(tr("Remote access: enter your full domain, like"), "https://jellyfin.example.com")),
            )
            // Continue CTA
            .child(
                div()
                    .pt(px(4.))
                    .flex()
                    .justify_end()
                    .child(
                        div()
                            .id("wiz-continue-btn")
                            .cursor(CursorStyle::PointingHand)
                            .h(px(42.))
                            .px(px(22.))
                            .rounded(radii::pill())
                            .bg(if has_url {
                                colors::accent()
                            } else {
                                colors::with_alpha(colors::accent(), 0.40)
                            })
                            .hover(|s| s.bg(colors::accent_hover()))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .font_family(theme::FONT_MONO)
                            .text_size(px(crate::ui::theme::ft(12.)))
                            .font_weight(gpui::FontWeight::EXTRA_BOLD)
                            .text_color(colors::on_accent())
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.test_ok.is_some() {
                                    this.step = WizardStep::Profile;
                                    if this.public_users.is_empty() {
                                        this.manual_mode = true;
                                    }
                                    cx.notify();
                                } else {
                                    this.test_and_continue(true, cx);
                                }
                            }))
                            .child(if self.is_testing {
                                tr("CONNECTING...")
                            } else {
                                tr("CONTINUE TO PROFILES")
                            })
                            .child(icon(IconName::ArrowRight, 14., colors::on_accent())),
                    ),
            )
    }

    fn render_step_profile(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .p(px(28.))
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .id("wiz-back-srv")
                                    .cursor(CursorStyle::PointingHand)
                                    .size(px(32.))
                                    .rounded(radii::pill())
                                    .bg(colors::pill_surface())
                                    .border_1()
                                    .border_color(colors::border_subtle())
                                    .hover(|s| s.bg(colors::pill_hover()))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.step = WizardStep::Server;
                                        this.selected_user = None;
                                        this.manual_mode = false;
                                        this.auth_error = None;
                                        this.unlock_pass_input.update(cx, |i, cx| i.clear(cx));
                                        this.manual_pass_input.update(cx, |i, cx| i.clear(cx));
                                        cx.notify();
                                    }))
                                    .child(icon(IconName::ArrowLeft, 14., colors::text_primary())),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_size(px(crate::ui::theme::ft(16.)))
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(colors::text_primary())
                                            .child(trf("Sign in to {}", &[&self.server_name])),
                                    )
                                    .child(
                                        div()
                                            .font_family(theme::FONT_MONO)
                                            .text_size(px(crate::ui::theme::ft(11.)))
                                            .text_color(colors::text_muted())
                                            .child(self.verified_url.clone()),
                                    ),
                            ),
                    )
                    .when(!self.public_users.is_empty(), |r| {
                        let is_man = self.manual_mode;
                        r.child(
                            div()
                                .id("wiz-toggle-manual")
                                .cursor(CursorStyle::PointingHand)
                                .px(px(12.))
                                .py(px(6.))
                                .rounded(radii::pill())
                                .bg(colors::pill_surface())
                                .border_1()
                                .border_color(colors::border_subtle())
                                .hover(|s| s.bg(colors::pill_hover()))
                                .text_size(px(crate::ui::theme::ft(12.)))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(colors::text_secondary())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.manual_mode = !this.manual_mode;
                                    this.selected_user = None;
                                    this.auth_error = None;
                                    cx.notify();
                                }))
.child(if is_man { tr("Choose a profile") } else { tr("Use username & password") }),
                        )
                    }),
            )
            .when_some(self.auth_error.as_ref(), |col, err| {
                col.child(
                    div()
                        .w_full()
                        .px(px(14.))
                        .py(px(10.))
                        .rounded(radii::control())
                        .bg(colors::red_tint())
                        .border_1()
                        .border_color(colors::red_border())
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .text_size(px(crate::ui::theme::ft(12.)))
                        .text_color(colors::red_light())
                        .child(div().flex_shrink_0().child(icon(
                            IconName::AlertCircle,
                            14.,
                            colors::red_light(),
                        )))
                        .child(div().flex_1().min_w_0().child(err.clone())),
                )
            })
            .map(|col| {
                if self.manual_mode || self.public_users.is_empty() {
                    col.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(12.))
                            .child(
                                div()
                                    .h(px(44.))
                                    .px(px(14.))
                                    .rounded(radii::control())
                                    .bg(colors::modal_wizard())
                                    .border_1()
                                    .border_color(colors::border_medium())
                                    .flex()
                                    .items_center()
                                    .gap(px(10.))
                                    .child(icon(IconName::User, 14., colors::text_muted()))
                                    .child(
                                        div()
                                            .flex_1()
                                            .h_full()
                                            .flex()
                                            .items_center()
                                            .child(self.manual_user_input.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .h(px(44.))
                                    .px(px(14.))
                                    .rounded(radii::control())
                                    .bg(colors::modal_wizard())
                                    .border_1()
                                    .border_color(colors::border_medium())
                                    .flex()
                                    .items_center()
                                    .gap(px(10.))
                                    .child(icon(IconName::Lock, 14., colors::text_muted()))
                                    .child(
                                        div()
                                            .flex_1()
                                            .h_full()
                                            .flex()
                                            .items_center()
.gap(px(8.))
                                            .text_size(px(crate::ui::theme::ft(13.)))
                                            .font_weight(gpui::FontWeight::EXTRA_BOLD)
                                            .text_color(colors::on_accent())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.submit_manual_login(cx);
                                            }))
                                            .child(icon(IconName::LogIn, 14., colors::on_accent()))
                                            .child(if self.is_logging_in { tr("Signing in...") } else { tr("Sign In") }),
                                    ),
                            )
                            .child(
                                div().pt(px(4.)).flex().justify_end().child(
                                    div()
                                        .id("wiz-manual-signin")
                                        .cursor(CursorStyle::PointingHand)
                                        .h(px(42.))
                                        .px(px(24.))
                                        .rounded(radii::pill())
                                        .bg(colors::accent())
                                        .hover(|s| s.bg(colors::accent_hover()))
                                        .flex()
                                        .items_center()
                                        .gap(px(8.))
                                        .text_size(px(crate::ui::theme::ft(13.)))
                                        .font_weight(gpui::FontWeight::EXTRA_BOLD)
                                        .text_color(colors::on_accent())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.submit_manual_login(cx);
                                        }))
                                        .child(icon(IconName::LogIn, 14., colors::on_accent()))
                                        .child(if self.is_logging_in {
                                            "Signing in..."
                                        } else {
                                            "Sign In"
                                        }),
                                ),
                            ),
                    )
                } else if let Some(sel) = self.selected_user.as_ref() {
                    let av = build_user_avatar_url(
                        &self.verified_url,
                        &sel.id,
                        sel.primary_image_tag.as_deref(),
                    )
                    .unwrap_or_default();
                    let init = sel
                        .name
                        .chars()
                        .next()
                        .map(|c| c.to_uppercase().to_string())
                        .unwrap_or_else(|| "U".into());
                    col.child(
                        div()
                            .py(px(10.))
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(14.))
                            .child(
                                div()
                                    .size(px(84.))
                                    .rounded(radii::pill())
                                    .bg(colors::modal_wizard())
                                    .border_2()
                                    .border_color(colors::emerald_border())
                                    .overflow_hidden()
                                    .child(
                                        circle_avatar_img(
                                            SharedString::from(format!("wiz-sel-av-{}", sel.id)),
                                            av,
                                        )
                                        .with_fallback(
                                            move || {
                                                div()
                                                    .size_full()
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .text_size(px(crate::ui::theme::ft(28.)))
                                                    .font_weight(gpui::FontWeight::BOLD)
                                                    .text_color(colors::text_primary())
                                                    .child(init.clone())
                                                    .into_any_element()
                                            },
                                        ),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(crate::ui::theme::ft(18.)))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(colors::text_primary())
                                    .child(sel.name.clone()),
                            )
                            .child(
                                div()
                                    .w(px(320.))
                                    .h(px(44.))
                                    .px(px(18.))
                                    .rounded(radii::pill())
                                    .bg(colors::modal_wizard())
                                    .border_1()
                                    .border_color(colors::border_medium())
                                    .flex()
                                    .items_center()
                                    .child(
                                        div()
                                            .flex_1()
                                            .h_full()
                                            .flex()
                                            .items_center()
                                            .child(self.unlock_pass_input.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(10.))
                                    .child(
                                        div()
                                            .id("wiz-user-back")
                                            .cursor(CursorStyle::PointingHand)
                                            .h(px(40.))
                                            .px(px(18.))
                                            .rounded(radii::pill())
                                            .bg(colors::pill_surface())
                                            .border_1()
                                            .border_color(colors::border_subtle())
                                            .hover(|s| s.bg(colors::pill_hover()))
                                            .flex()
                                            .items_center()
                                            .text_size(px(crate::ui::theme::ft(12.)))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(colors::text_secondary())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.selected_user = None;
                                                this.auth_error = None;
                                                cx.notify();
                                            }))
                                            .child(tr("Back")),
                                    )
                                    .child(
                                        div()
                                            .id("wiz-user-unlock")
                                            .cursor(CursorStyle::PointingHand)
                                            .h(px(40.))
                                            .px(px(24.))
                                            .rounded(radii::pill())
                                            .bg(colors::accent())
                                            .hover(|s| s.bg(colors::accent_hover()))
                                            .flex()
                                            .items_center()
                                            .gap(px(8.))
                                            .text_size(px(crate::ui::theme::ft(13.)))
                                            .font_weight(gpui::FontWeight::EXTRA_BOLD)
                                            .text_color(colors::on_accent())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.submit_selected_user_login(cx);
                                            }))
.child(if self.is_logging_in { tr("Unlocking...") } else { tr("Unlock Profile") }),
                                    ),
                            ),
                    )
                } else {
                    col.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_center()
                            .gap(px(20.))
                            .py(px(12.))
                            .children(self.public_users.iter().map(|u| {
                                let u_click = u.clone();
                                let av = build_user_avatar_url(
                                    &self.verified_url,
                                    &u.id,
                                    u.primary_image_tag.as_deref(),
                                )
                                .unwrap_or_default();
                                let has_pw = u.has_password.unwrap_or(true);
                                let init = u
                                    .name
                                    .chars()
                                    .next()
                                    .map(|c| c.to_uppercase().to_string())
                                    .unwrap_or_else(|| "U".into());

                                div()
                                    .id(SharedString::from(format!("wiz-u-{}", u.id)))
                                    .cursor(CursorStyle::PointingHand)
                                    .w(px(108.))
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap(px(8.))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if has_pw {
                                            this.selected_user = Some(u_click.clone());
                                            this.unlock_pass_input.update(cx, |i, cx| {
                                                i.clear(cx);
                                                i.focus(window);
                                            });
                                            cx.notify();
                                        } else {
                                            this.authenticate_user(
                                                u_click.name.clone(),
                                                String::new(),
                                                cx,
                                            );
                                        }
                                    }))
                                    .child({
                                        let wiz_av_id: SharedString =
                                            format!("wiz-u-av-{}", u.id).into();
                                        div()
                                            .relative()
                                            .size(px(76.))
                                            .child(
                                                div()
                                                    .size(px(76.))
                                                    .rounded(radii::pill())
                                                    .bg(colors::modal_wizard())
                                                    .border_2()
                                                    .border_color(colors::border_subtle())
                                                    .hover(|s| s.border_color(colors::accent()))
                                                    .overflow_hidden()
                                                    .child(
                                                        circle_avatar_img(wiz_av_id, av)
                                                            .with_fallback(move || {
                                                                div()
                                                                    .size_full()
                                                                    .flex()
                                                                    .items_center()
                                                                    .justify_center()
                                                                    .text_size(px(
                                                                        crate::ui::theme::ft(26.),
                                                                    ))
                                                                    .font_weight(
                                                                        gpui::FontWeight::BOLD,
                                                                    )
                                                                    .text_color(
                                                                        colors::text_primary(),
                                                                    )
                                                                    .child(init.clone())
                                                                    .into_any_element()
                                                            }),
                                                    ),
                                            )
                                            .when(has_pw, |d| {
                                                d.child(
                                                    div()
                                                        .absolute()
                                                        .bottom(px(0.))
                                                        .right(px(0.))
                                                        .size(px(22.))
                                                        .rounded(radii::pill())
                                                        .bg(colors::surface())
                                                        .border_1()
                                                        .border_color(colors::border_medium())
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .child(icon(
                                                            IconName::Lock,
                                                            11.,
                                                            colors::text_secondary(),
                                                        )),
                                                )
                                            })
                                    })
                                    .child(
                                        div()
                                            .text_size(px(crate::ui::theme::ft(13.)))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(colors::text_primary())
                                            .truncate()
                                            .child(ellipsis(u.name.clone())),
                                    )
                            })),
                    )
                }
            })
    }

    fn render_step_ready(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let username = self
            .ready_session
            .as_ref()
            .map(|s| s.username.clone())
            .unwrap_or_default();

        div()
            .p(px(32.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(18.))
            .child(
                div()
                    .size(px(64.))
                    .rounded(radii::pill())
                    .bg(colors::emerald_tint())
                    .border_1()
                    .border_color(colors::emerald_border())
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(IconName::Sparkles, 28., colors::emerald_light())),
            )
            .child(
                div()
                    .text_size(px(crate::ui::theme::ft(22.)))
                    .font_weight(gpui::FontWeight::BLACK)
                    .text_color(colors::text_primary())
                    .child(tr("You're All Set!")),
            )
            .child(
                div()
                    .w_full()
                    .p(px(18.))
                    .rounded(radii::modal())
                    .bg(colors::modal_wizard())
                    .border_1()
                    .border_color(colors::border_subtle())
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(crate::ui::theme::ft(14.)))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(colors::text_primary())
                                    .child(self.server_name.clone()),
                            )
                            .child(
                                div()
                                    .font_family(theme::FONT_MONO)
                                    .text_size(px(crate::ui::theme::ft(11.)))
                                    .text_color(colors::text_muted())
                                    .child(self.verified_url.clone()),
                            ),
                    )
                    .child(
                        div()
                            .px(px(12.))
                            .py(px(6.))
                            .rounded(radii::pill())
                            .bg(colors::emerald_tint())
                            .border_1()
                            .border_color(colors::emerald_border())
                            .text_size(px(crate::ui::theme::ft(12.)))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(colors::emerald_light())
                            .child(username),
                    ),
            )
            .child(
                div()
                    .id("wiz-launch-btn")
                    .cursor(CursorStyle::PointingHand)
                    .h(px(46.))
                    .px(px(32.))
                    .rounded(radii::pill())
                    .bg(colors::accent())
                    .hover(|s| s.bg(colors::accent_hover()))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .text_size(px(crate::ui::theme::ft(14.)))
                    .font_weight(gpui::FontWeight::EXTRA_BOLD)
                    .text_color(colors::on_accent())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.launch_crustyfin(cx);
                    }))
                    .child(icon(IconName::PlayFilled, 14., colors::on_accent()))
.child(tr("Launch CrustyFin")),
            )
    }
}

fn tip_row(prefix: &'static str, code: &'static str) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(px(crate::ui::theme::ft(11.)))
        .text_color(colors::text_muted())
        .child("•")
        .child(prefix)
        .child(
            div()
                .font_family(theme::FONT_MONO)
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(colors::text_primary())
                .child(code),
        )
}

fn step_pill(num: usize, label: &'static str, active_step: WizardStep) -> impl IntoElement {
    let cur = active_step as usize;
    let is_active = cur == num;
    let is_done = cur > num;
    div()
        .px(px(11.))
        .py(px(4.))
        .rounded(radii::pill())
        .bg(if is_active {
            colors::accent()
        } else if is_done {
            colors::emerald_tint()
        } else {
            colors::pill_surface()
        })
        .border_1()
        .border_color(if is_active {
            colors::accent()
        } else if is_done {
            colors::emerald_border()
        } else {
            colors::border_subtle()
        })
        .flex()
        .items_center()
        .gap(px(5.))
        .text_size(px(crate::ui::theme::ft(11.)))
        .font_weight(gpui::FontWeight::BOLD)
        .text_color(if is_active {
            colors::on_accent()
        } else if is_done {
            colors::emerald_light()
        } else {
            colors::text_muted()
        })
        .child(num.to_string())
        .child(label)
}
