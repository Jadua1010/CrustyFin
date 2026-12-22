//! The Profiles & Servers dialog: one page lists the profiles saved on this device, the servers
//! and the Unified Library; signing in, adding a server and editing one open as sub-pages with a
//! Back button.

use crate::i18n::{tr, trf};
use gpui::{
    AnimationExt, AppContext, Context, CursorStyle, Div, ElementId, Entity, Focusable, Hsla,
    IntoElement, SharedString, Stateful, Subscription, Window, div, prelude::*, px,
};
use std::collections::HashMap;

use crate::backend::{
    jellyfin::JellyfinAuthResponse,
    models::{JellyfinPublicUser, JellyfinServer, JellyfinSession},
    normalizer::{
        build_user_avatar_url, is_probable_local_url, normalize_server_url, server_urls_equal,
    },
};
use crate::ui::app_state::{ActiveModal, CrustyFinState};
use crate::ui::components::loading_skeleton::status_loading_pill;
use crate::ui::icons::{IconName, icon};
use crate::ui::theme::{self, colors, ft, radii};
use crate::ui::widgets::cover_image::circle_avatar_img;
use crate::ui::widgets::ellipsis_text::ellipsis;
use crate::ui::widgets::text_input::{TextInput, TextInputEvent};

/// The page on show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProfileViewMode {
    /// Saved profiles, servers and the Unified Library.
    Home,
    /// Who is signing in to `target_server`.
    SignIn,
    Password,
    ManualLogin,
    QuickConnect,
    AddServer,
    EditServer,
}

#[derive(Debug, Clone)]
enum ServerPingState {
    Checking,
    Online {
        ms: u64,
        version: String,
        is_local: bool,
    },
    Offline,
}

pub struct ProfileSwitcherModal {
    app_state: Entity<CrustyFinState>,
    mode: ProfileViewMode,
    target_server: Option<JellyfinServer>,
    public_users: Vec<JellyfinPublicUser>,
    loading_users: bool,
    selected_user: Option<JellyfinPublicUser>,
    is_logging_in: bool,
    error_msg: Option<String>,
    ping_states: HashMap<String, ServerPingState>,
    delete_confirm_server_id: Option<String>,
    /// The profile (`profile_key`) whose Sign out or Forget was clicked once; a second click
    /// within a few seconds acts.
    armed_profile: Option<String>,
    /// Signing in to `target_server` adds it to the Unified Library instead of switching to it.
    adding_to_unified: bool,
    /// Turn the Unified Library on once that server is linked (the user chose to combine it
    /// from the sign-in page rather than from the Unified Library section).
    enable_library_after_link: bool,
    /// The Quick Connect code on show, and what is happening with it.
    qc_code: Option<String>,
    qc_status: Option<String>,
    /// Bumped to stop a Quick Connect wait that was cancelled or replaced.
    qc_epoch: u64,

    pass_input: Entity<TextInput>,
    manual_user_input: Entity<TextInput>,
    manual_pass_input: Entity<TextInput>,
    srv_name_input: Entity<TextInput>,
    srv_addr_input: Entity<TextInput>,
    srv_alt_input: Entity<TextInput>,
    _subs: Vec<Subscription>,
}

/// Identifies a saved profile across servers.
fn profile_key(server_url: &str, user_id: &str) -> String {
    format!("{}::{user_id}", normalize_server_url(server_url))
}

/// Whether two addresses reach the same saved server.
fn same_server(servers: &[JellyfinServer], a: &str, b: &str) -> bool {
    server_urls_equal(a, b) || servers.iter().any(|s| s.matches_url(a) && s.matches_url(b))
}

/// A public user standing in for a saved profile, to sign in to it again.
fn user_of(profile: &JellyfinSession) -> JellyfinPublicUser {
    JellyfinPublicUser {
        id: profile.user_id.clone(),
        name: profile.username.clone(),
        primary_image_tag: profile.primary_image_tag.clone(),
        has_password: Some(true),
        server_id: profile.server_id.clone(),
    }
}

/// Whether an address sends passwords unencrypted over the internet.
fn is_plain_http_off_lan(raw: &str) -> bool {
    let url = normalize_server_url(raw.trim());
    !url.is_empty()
        && url.to_ascii_lowercase().starts_with("http://")
        && !is_probable_local_url(&url)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Btn {
    Primary,
    Plain,
    Danger,
    DangerArmed,
}

fn button(id: impl Into<ElementId>, kind: Btn) -> Stateful<Div> {
    let (bg, hover, border, fg) = match kind {
        Btn::Primary => (
            colors::accent(),
            colors::accent_hover(),
            colors::accent(),
            colors::on_accent(),
        ),
        Btn::Plain => (
            colors::pill_surface(),
            colors::pill_hover(),
            colors::border_medium(),
            colors::text_primary(),
        ),
        Btn::Danger => (
            colors::red_tint(),
            colors::with_alpha(colors::red(), 0.19),
            colors::red_border(),
            colors::red_light(),
        ),
        Btn::DangerArmed => (colors::red(), colors::red(), colors::red(), colors::white()),
    };
    div()
        .id(id.into())
        .flex_shrink_0()
        .cursor(CursorStyle::PointingHand)
        .h(px(34.))
        .px(px(14.))
        .rounded(radii::pill())
        .bg(bg)
        .border_1()
        .border_color(border)
        .hover(move |s| s.bg(hover))
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(px(ft(12.)))
        .font_weight(gpui::FontWeight::BOLD)
        .text_color(fg)
}

fn icon_button(id: impl Into<ElementId>, name: IconName, color: Hsla) -> Stateful<Div> {
    div()
        .id(id.into())
        .flex_shrink_0()
        .cursor(CursorStyle::PointingHand)
        .size(px(34.))
        .rounded(radii::pill())
        .bg(colors::pill_surface())
        .border_1()
        .border_color(colors::border_subtle())
        .hover(|s| s.bg(colors::pill_hover()))
        .flex()
        .items_center()
        .justify_center()
        .child(icon(name, 14., color))
}

/// A small uppercase heading over a section, with room for a button on the right.
fn section_header(label: &'static str) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(10.))
        .min_h(px(34.))
        .child(
            div()
                .font_family(theme::FONT_MONO)
                .text_size(px(ft(10.)))
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(colors::text_muted())
                .child(label),
        )
}

fn tag(text: impl Into<SharedString>, fg: Hsla, bg: Hsla) -> Div {
    div()
        .flex_shrink_0()
        .px(px(8.))
        .py(px(2.))
        .rounded(radii::pill())
        .bg(bg)
        .text_size(px(ft(11.)))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(fg)
        .child(text.into())
}

/// An on/off switch: its state reads at a glance, where an "On"/"Off" button leaves it unclear
/// whether the label is the state or the action.
fn switch(id: &'static str, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(8.))
        .cursor(CursorStyle::PointingHand)
        .child(
            div()
                .text_size(px(ft(12.)))
                .font_weight(gpui::FontWeight::SEMIBOLD)
.text_color(if on { colors::emerald_light() } else { colors::text_muted() })
                .child(if on { tr("On") } else { tr("Off") }),
        )
        .child(
            div()
                .w(px(38.))
                .h(px(22.))
                .p(px(3.))
                .rounded(radii::pill())
                .bg(if on {
                    colors::emerald()
                } else {
                    colors::border_medium()
                })
                .flex()
                .items_center()
                .when(on, |track| track.justify_end())
                .child(div().size(px(16.)).rounded_full().bg(colors::white())),
        )
}

fn avatar(id: SharedString, url: String, name: &str, size: f32, ring: Hsla) -> Div {
    let init = name
        .chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "?".into());
    let text_px = (size * 0.36).round();
    div()
        .size(px(size))
        .flex_shrink_0()
        .rounded(radii::pill())
        .bg(colors::modal_wizard())
        .border_2()
        .border_color(ring)
        .overflow_hidden()
        .child(circle_avatar_img(id, url).with_fallback(move || {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(ft(text_px)))
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(colors::text_primary())
                .child(init.clone())
                .into_any_element()
        }))
}

fn error_box(msg: String) -> Div {
    div()
        .px(px(12.))
        .py(px(8.))
        .rounded(radii::control())
        .bg(colors::red_tint())
        .border_1()
        .border_color(colors::red_border())
        .text_size(px(ft(12.)))
        .text_color(colors::red_light())
        .child(msg)
}

fn field(label: &'static str, input: Entity<TextInput>, hint: Option<&'static str>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .text_size(px(ft(12.)))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(colors::text_secondary())
                .child(label),
        )
        .child(
            div()
                .h(px(42.))
                .px(px(14.))
                .rounded(radii::control())
                .bg(colors::modal_wizard())
                .border_1()
                .border_color(colors::border_medium())
                .flex()
                .items_center()
                .child(div().flex_1().h_full().flex().items_center().child(input)),
        )
        .when_some(hint, |col, hint| {
            col.child(
                div()
                    .text_size(px(ft(11.)))
                    .text_color(colors::text_muted())
                    .child(hint),
            )
        })
}

impl ProfileSwitcherModal {
    /// Escape inside this dialog: backs out of what is open within it and returns `true`, or
    /// returns `false` when nothing is, so the dialog itself closes.
    pub fn back_out(&mut self, cx: &mut Context<Self>) -> bool {
        if self.delete_confirm_server_id.take().is_some() || self.armed_profile.take().is_some() {
            cx.notify();
            return true;
        }
        if self.mode != ProfileViewMode::Home {
            // Like its back button; nothing happens while signing in.
            self.back(cx);
            return true;
        }
        false
    }

    /// `sign_in_to`: open on signing in to that saved server instead of the overview.
    pub fn new(
        app_state: Entity<CrustyFinState>,
        sign_in_to: Option<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        let pass_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder(tr("Password"))
                .password(true)
                .centered(true)
                .text_size(px(ft(14.)))
        });
        let manual_user_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder(tr("Username"))
                .text_size(px(ft(13.)))
        });
        let manual_pass_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder(tr("Password"))
                .password(true)
                .text_size(px(ft(13.)))
        });
        let srv_name_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder(tr("Uses the server's own name"))
                .text_size(px(ft(13.)))
        });
        let srv_addr_input = cx.new(|cx| {
            TextInput::new(cx)
.with_placeholder(tr("http://192.168.1.100:8096 or https://jellyfin.example.com"))
                .monospace(true)
                .text_size(px(ft(13.)))
        });
        let srv_alt_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder(tr("Optional"))
                .monospace(true)
                .text_size(px(ft(13.)))
        });

        let mut subs = vec![
            cx.subscribe(&pass_input, |this, _, ev: &TextInputEvent, cx| {
                if matches!(ev, TextInputEvent::Submit(_)) {
                    this.submit_password_login(cx);
                }
            }),
            cx.subscribe(&manual_pass_input, |this, _, ev: &TextInputEvent, cx| {
                if matches!(ev, TextInputEvent::Submit(_)) {
                    this.submit_manual_login(cx);
                }
            }),
        ];
        for input in [&srv_name_input, &srv_addr_input, &srv_alt_input] {
            subs.push(cx.subscribe(input, |this, _, ev: &TextInputEvent, cx| {
                if matches!(ev, TextInputEvent::Submit(_)) {
                    let is_edit = this.mode == ProfileViewMode::EditServer;
                    this.save_new_or_edited_server(is_edit, cx);
                }
            }));
        }

        let state = app_state.read(cx);
        let requested = sign_in_to.as_deref().and_then(|url| {
            state
                .saved_servers
                .iter()
                .find(|s| s.matches_url(url))
                .cloned()
        });
        let active_server = state.active_session.as_ref().and_then(|sess| {
            state
                .saved_servers
                .iter()
                .find(|s| s.matches_url(&sess.server_url))
                .cloned()
        });
        // A sign-in the server rejected opens straight on that profile's password.
        let reauth = state.active_session.clone().filter(|_| {
            state.session_auth_failed && requested.is_none() && active_server.is_some()
        });

        let mut modal = Self {
            app_state,
            mode: ProfileViewMode::Home,
            target_server: active_server,
            public_users: Vec::new(),
            loading_users: false,
            selected_user: None,
            is_logging_in: false,
            error_msg: None,
            ping_states: HashMap::new(),
            delete_confirm_server_id: None,
            armed_profile: None,
            adding_to_unified: false,
            enable_library_after_link: false,
            qc_code: None,
            qc_status: None,
            qc_epoch: 0,
            pass_input,
            manual_user_input,
            manual_pass_input,
            srv_name_input,
            srv_addr_input,
            srv_alt_input,
            _subs: subs,
        };
        modal.ping_all_servers(cx);
        if let Some(srv) = requested {
            modal.select_target_server(srv, true, cx);
        } else if let Some(sess) = reauth {
            modal.selected_user = Some(user_of(&sess));
            modal.mode = ProfileViewMode::Password;
        }
        modal
    }

    /// Put the cursor where typing starts on the page the dialog opened on.
    pub fn focus_initial(&self, window: &mut Window, cx: &gpui::App) {
        if self.mode == ProfileViewMode::Password {
            self.pass_input.read(cx).focus_handle(cx).focus(window);
        }
    }

    fn ping_all_servers(&mut self, cx: &mut Context<Self>) {
        let servers = self.app_state.read(cx).saved_servers.clone();
        let jf = self.app_state.read(cx).jellyfin.clone();
        let cache = self.app_state.read(cx).cache.clone();

        for srv in servers {
            let Ok(expected) = self.app_state.read(cx).cache.jellyfin_id(&srv) else {
                continue;
            };
            let sid = srv.id.clone();
            let (local_ep, remote_ep) = srv.normalized_endpoints();
            self.ping_states
                .insert(sid.clone(), ServerPingState::Checking);
            let jf_c = jf.clone();
            let cache_c = cache.clone();
            cx.spawn(async move |this, cx| {
                let res = crate::tokio_rt::run_tokio(async move {
                    jf_c.resolve_verified_endpoint(
                        local_ep.as_deref(),
                        remote_ep.as_deref(),
                        expected.as_deref(),
                    )
                    .await
                })
                .await;
                let _ = this.update(cx, |this, cx| {
                    match res {
                        Ok(ep) => {
                            let _ =
                                cache_c.update_server_ping(&ep.url, ep.ping_ms, &ep.info.version);
                            this.app_state.update(cx, |s, _| s.persist_from_cache());
                            this.ping_states.insert(
                                sid,
                                ServerPingState::Online {
                                    ms: ep.ping_ms,
                                    version: ep.info.version,
                                    is_local: ep.is_local,
                                },
                            );
                        }
                        Err(_) => {
                            this.ping_states.insert(sid, ServerPingState::Offline);
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    fn fetch_public_users_for_target(&mut self, cx: &mut Context<Self>) {
        let Some(srv) = self.target_server.clone() else {
            self.public_users.clear();
            return;
        };
        let jf = self.app_state.read(cx).jellyfin.clone();
        let (local_ep, remote_ep) = srv.normalized_endpoints();
        let Ok(expected) = self.app_state.read(cx).cache.jellyfin_id(&srv) else {
            self.error_msg = Some(tr("Could not read the saved server identity").into());
            cx.notify();
            return;
        };
        let expected_id = srv.id.clone();
        self.public_users.clear();
        self.loading_users = true;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let res = crate::tokio_rt::run_tokio(async move {
                let ep = jf
                    .resolve_verified_endpoint(
                        local_ep.as_deref(),
                        remote_ep.as_deref(),
                        expected.as_deref(),
                    )
                    .await?;
                let users = jf.get_public_users(&ep.url).await?;
                anyhow::Ok((ep.url, users))
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                let still_target = this
                    .target_server
                    .as_ref()
                    .map(|s| s.id == expected_id)
                    .unwrap_or(false);
                if !still_target {
                    return;
                }
                this.loading_users = false;
                match res {
                    Ok((_, users)) => {
                        this.public_users = users;
                    }
                    Err(e) => {
                        this.public_users.clear();
                        this.error_msg = Some(trf(
                            "Could not load this server's profiles: {}",
                            &[&crate::backend::jellyfin::user_facing_error(&e)],
                        ));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Whether signing in to `srv` should add it to the Unified Library rather than switch to
    /// it: when the library is on and `srv` is another server.
    fn links_by_default(&self, srv: &JellyfinServer, cx: &Context<Self>) -> bool {
        let st = self.app_state.read(cx);
        st.federation_settings.enabled
            && st
                .active_session
                .as_ref()
                .is_some_and(|a| !srv.matches_url(&a.server_url))
    }

    fn select_target_server(
        &mut self,
        srv: JellyfinServer,
        open_sign_in: bool,
        cx: &mut Context<Self>,
    ) {
        if self.is_logging_in {
            return;
        }
        self.adding_to_unified = self.links_by_default(&srv, cx);
        self.enable_library_after_link = false;
        self.target_server = Some(srv);
        self.qc_epoch = self.qc_epoch.wrapping_add(1);
        self.selected_user = None;
        self.public_users.clear();
        self.error_msg = None;
        self.armed_profile = None;
        self.pass_input.update(cx, |i, cx| i.clear(cx));
        self.manual_pass_input.update(cx, |i, cx| i.clear(cx));
        if open_sign_in {
            self.mode = ProfileViewMode::SignIn;
        }
        self.fetch_public_users_for_target(cx);
        cx.notify();
    }

    fn go_home(&mut self, cx: &mut Context<Self>) {
        if self.is_logging_in {
            return;
        }
        self.qc_epoch = self.qc_epoch.wrapping_add(1);
        self.qc_code = None;
        self.qc_status = None;
        self.error_msg = None;
        self.adding_to_unified = false;
        self.delete_confirm_server_id = None;
        self.mode = ProfileViewMode::Home;
        cx.notify();
    }

    fn back(&mut self, cx: &mut Context<Self>) {
        match self.mode {
            ProfileViewMode::Password
            | ProfileViewMode::ManualLogin
            | ProfileViewMode::QuickConnect
                if !self.is_logging_in =>
            {
                self.qc_epoch = self.qc_epoch.wrapping_add(1);
                self.qc_code = None;
                self.qc_status = None;
                self.error_msg = None;
                self.manual_pass_input.update(cx, |i, cx| i.clear(cx));
                self.mode = ProfileViewMode::SignIn;
                if self.public_users.is_empty() && !self.loading_users {
                    self.fetch_public_users_for_target(cx);
                }
                cx.notify();
            }
            _ => self.go_home(cx),
        }
    }

    fn switch_to_profile(&mut self, mut sess: JellyfinSession, cx: &mut Context<Self>) {
        if self.is_logging_in {
            return;
        }
        let server = self
            .app_state
            .read(cx)
            .saved_servers
            .iter()
            .find(|s| s.matches_url(&sess.server_url))
            .cloned();
        if let Some(srv) = server {
            (sess.local_url, sess.remote_url) = srv.normalized_endpoints();
        }
        self.app_state
            .update(cx, |s, cx| s.activate_session(sess, cx));
    }

    /// First click arms Sign out / Forget for a few seconds; the second does it.
    fn arm_profile(&mut self, key: String, cx: &mut Context<Self>) {
        self.armed_profile = Some(key.clone());
        cx.notify();
        cx.spawn(async move |this: gpui::WeakEntity<Self>, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(4))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.armed_profile.as_deref() == Some(key.as_str()) {
                    this.armed_profile = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn forget_profile(&mut self, profile: &JellyfinSession, cx: &mut Context<Self>) {
        self.armed_profile = None;
        let (url, uid) = (profile.server_url.clone(), profile.user_id.clone());
        self.app_state.update(cx, |s, cx| {
            if s.cache.delete_profile(Some(&url), &uid).is_err() {
                s.show_toast(tr("Could not remove this profile"), true, cx);
                return;
            }
            s.saved_accounts_changed(false, cx);
        });
        cx.notify();
    }

    /// Ask for the password of a saved profile whose sign-in no longer works.
    fn reauthenticate(
        &mut self,
        profile: &JellyfinSession,
        cx: &mut Context<Self>,
        window: &mut Window,
    ) {
        let server = self
            .app_state
            .read(cx)
            .saved_servers
            .iter()
            .find(|s| s.matches_url(&profile.server_url))
            .cloned();
        let Some(srv) = server else {
            return;
        };
        self.select_target_server(srv, true, cx);
        self.adding_to_unified = false;
        self.selected_user = Some(user_of(profile));
        self.pass_input.update(cx, |i, cx| {
            i.clear(cx);
            i.focus(window);
        });
        self.mode = ProfileViewMode::Password;
        cx.notify();
    }

    fn open_server_form(
        &mut self,
        edit: Option<JellyfinServer>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (addr, alt, name) = match edit.as_ref() {
            Some(srv) => {
                let (l, r) = srv.normalized_endpoints();
                match l {
                    Some(l) => (Some(l), r, srv.name.clone()),
                    None => (r, None, srv.name.clone()),
                }
            }
            None => (
                Some(crate::backend::REQUIRED_JELLYFIN_URL.to_string()),
                None,
                "Jadua Media".to_string(),
            ),
        };
        let set = |input: &Entity<TextInput>, text: Option<String>, cx: &mut Context<Self>| {
            input.update(cx, |i, cx| match text {
                Some(t) => i.set_text(t, cx),
                None => i.clear(cx),
            });
        };
        set(&self.srv_addr_input, addr, cx);
        set(&self.srv_alt_input, alt, cx);
        set(
            &self.srv_name_input,
            Some(name).filter(|n| !n.is_empty()),
            cx,
        );
        self.srv_addr_input.update(cx, |i, _| i.focus(window));
        self.error_msg = None;
        self.delete_confirm_server_id = None;
        self.mode = if edit.is_some() {
            ProfileViewMode::EditServer
        } else {
            ProfileViewMode::AddServer
        };
        if let Some(srv) = edit {
            self.target_server = Some(srv);
        }
        cx.notify();
    }

    fn login_with_credentials(
        &mut self,
        username: String,
        password: String,
        cx: &mut Context<Self>,
    ) {
        if self.is_logging_in {
            return;
        }
        let Some(srv) = self.target_server.clone() else {
            return;
        };
        let jf = self.app_state.read(cx).jellyfin.clone();
        let (local_ep, remote_ep) = srv.normalized_endpoints();
        let Ok(expected) = self.app_state.read(cx).cache.jellyfin_id(&srv) else {
            self.error_msg = Some(tr("Could not read the saved server identity").into());
            cx.notify();
            return;
        };
        let generation = self.app_state.read(cx).content_generation;
        let linking = self.adding_to_unified;
        self.is_logging_in = true;
        self.error_msg = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let l = local_ep.clone();
            let r = remote_ep.clone();
            let uname = username;
            let pass = password;
            let res = crate::tokio_rt::run_tokio(async move {
                let ep = jf
                    .resolve_verified_endpoint(l.as_deref(), r.as_deref(), expected.as_deref())
                    .await?;
                let mut auth = jf.authenticate(&ep.url, &uname, &pass).await?;
                auth.bind_server(&ep.info.id)?;
                anyhow::Ok((ep.url, auth))
            })
            .await;

            let _ = this.update(cx, |this, cx| {
                this.is_logging_in = false;
                if generation != this.app_state.read(cx).content_generation
                    || linking != this.adding_to_unified
                    || this.target_server.as_ref().is_none_or(|s| s.id != srv.id)
                {
                    cx.notify();
                    return;
                }
                match res {
                    Ok((resolved_url, auth)) => {
                        this.finish_sign_in(&srv, resolved_url, auth, local_ep, remote_ep, cx);
                    }
                    Err(e) => {
                        this.error_msg = Some(crate::backend::jellyfin::user_facing_error(&e));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// A sign-in succeeded: switch to that profile, or, when adding a server to the Unified
    /// Library, save it and stay where the user is.
    fn finish_sign_in(
        &mut self,
        srv: &JellyfinServer,
        resolved_url: String,
        auth: JellyfinAuthResponse,
        local_url: Option<String>,
        remote_url: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let sess = JellyfinSession {
            server_url: resolved_url,
            user_id: auth.user.id,
            username: auth.user.name,
            token: auth.access_token,
            server_name: Some(srv.name.clone()),
            server_id: auth.server_id,
            primary_image_tag: auth.user.primary_image_tag,
            local_url,
            remote_url,
        };
        let stay = self.adding_to_unified
            && self
                .app_state
                .read(cx)
                .active_session
                .as_ref()
                .is_some_and(|a| !srv.matches_url(&a.server_url));
        if stay {
            let enable = self.enable_library_after_link;
            self.adding_to_unified = false;
            self.enable_library_after_link = false;
            self.mode = ProfileViewMode::Home;
            self.app_state.update(cx, |s, cx| {
                s.add_unified_member_session(sess, cx);
                if enable {
                    s.set_federation_enabled(true, cx);
                }
            });
        } else {
            self.app_state
                .update(cx, |s, cx| s.activate_session(sess, cx));
        }
    }

    /// Use a profile already saved on `target_server` for the Unified Library.
    fn link_saved_profile(&mut self, user_id: &str, cx: &mut Context<Self>) {
        let Some(server) = self.target_server.clone() else {
            return;
        };
        let enable = self.enable_library_after_link;
        let linked = self.app_state.update(cx, |s, cx| {
            let ok = s.set_member_profile(&server, Some(user_id), cx);
            if ok && enable {
                s.set_federation_enabled(true, cx);
            }
            ok
        });
        if linked {
            self.adding_to_unified = false;
            self.enable_library_after_link = false;
            self.mode = ProfileViewMode::Home;
        }
        cx.notify();
    }

    /// Show a Quick Connect code for the target server and wait for it to be approved from a
    /// device that is already signed in.
    fn start_quick_connect(&mut self, cx: &mut Context<Self>) {
        let Some(srv) = self.target_server.clone() else {
            return;
        };
        let jf = self.app_state.read(cx).jellyfin.clone();
        let (local_ep, remote_ep) = srv.normalized_endpoints();
        let Ok(expected) = self.app_state.read(cx).cache.jellyfin_id(&srv) else {
            self.error_msg = Some(tr("Could not read the saved server identity").into());
            cx.notify();
            return;
        };
        self.qc_epoch = self.qc_epoch.wrapping_add(1);
        let epoch = self.qc_epoch;
        let generation = self.app_state.read(cx).content_generation;
        self.mode = ProfileViewMode::QuickConnect;
        self.qc_code = None;
        self.qc_status = Some(tr("Getting a code…").into());
        self.error_msg = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let still_waiting =
                |this: &Self| this.qc_epoch == epoch && this.mode == ProfileViewMode::QuickConnect;
            let (l, r) = (local_ep.clone(), remote_ep.clone());
            let jf_start = jf.clone();
            let started = crate::tokio_rt::run_tokio(async move {
                let ep = jf_start
                    .resolve_verified_endpoint(l.as_deref(), r.as_deref(), expected.as_deref())
                    .await?;
                let qc = jf_start.quick_connect_initiate(&ep.url).await?;
                anyhow::Ok((ep.url, ep.info.id, qc))
            })
            .await;
            let (url, instance, qc) = match started {
                Ok(v) => v,
                Err(e) => {
                    let _ = this.update(cx, |this, cx| {
                        if still_waiting(this) {
                            this.qc_status = None;
                            this.error_msg = Some(crate::backend::jellyfin::user_facing_error(&e));
                            cx.notify();
                        }
                    });
                    return;
                }
            };
            let ok = this
                .update(cx, |this, cx| {
                    if !still_waiting(this) {
                        return false;
                    }
                    this.qc_code = Some(qc.code.clone());
                    this.qc_status = Some(tr("Waiting for approval…").into());
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            if !ok {
                return;
            }
            // Codes last about ten minutes on the server.
            for _ in 0..200 {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(3))
                    .await;
                if !this
                    .update(cx, |this, _| still_waiting(this))
                    .unwrap_or(false)
                {
                    return;
                }
                let (jf_poll, u, sec) = (jf.clone(), url.clone(), qc.secret.clone());
                let status = crate::tokio_rt::run_tokio(async move {
                    jf_poll.quick_connect_status(&u, &sec).await
                })
                .await;
                match status {
                    Ok(st) if st.authenticated => {
                        let (jf_auth, u, sec) = (jf.clone(), url.clone(), qc.secret.clone());
                        let auth = crate::tokio_rt::run_tokio(async move {
                            jf_auth.authenticate_with_quick_connect(&u, &sec).await
                        })
                        .await;
                        let _ = this.update(cx, |this, cx| {
                            if !still_waiting(this) {
                                return;
                            }
                            this.qc_code = None;
                            this.qc_status = None;
                            if this.app_state.read(cx).content_generation != generation {
                                return;
                            }
                            match auth.and_then(|mut auth| {
                                auth.bind_server(&instance)?;
                                Ok(auth)
                            }) {
                                Ok(auth) => {
                                    this.finish_sign_in(&srv, url, auth, local_ep, remote_ep, cx);
                                }
                                Err(e) => {
                                    this.error_msg =
                                        Some(crate::backend::jellyfin::user_facing_error(&e));
                                }
                            }
                            cx.notify();
                        });
                        return;
                    }
                    Ok(_) => {}
                    Err(e) => {
                        let _ = this.update(cx, |this, cx| {
                            if still_waiting(this) {
                                this.qc_code = None;
                                this.qc_status = None;
                                this.error_msg =
                                    Some(crate::backend::jellyfin::user_facing_error(&e));
                                cx.notify();
                            }
                        });
                        return;
                    }
                }
            }
            let _ = this.update(cx, |this, cx| {
                if still_waiting(this) {
                    this.qc_code = None;
                    this.qc_status = None;
                    this.error_msg =
                        Some(tr("The Quick Connect code expired. Start again for a new one.").into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn submit_password_login(&mut self, cx: &mut Context<Self>) {
        if let Some(u) = self.selected_user.clone() {
            let pw = self.pass_input.read(cx).text().to_string();
            self.pass_input.update(cx, |i, cx| i.clear(cx));
            self.login_with_credentials(u.name, pw, cx);
        }
    }

    fn submit_manual_login(&mut self, cx: &mut Context<Self>) {
        let user = self.manual_user_input.read(cx).text().trim().to_string();
        let pass = self.manual_pass_input.read(cx).text().to_string();
        self.manual_pass_input.update(cx, |i, cx| i.clear(cx));
        if user.is_empty() {
            self.error_msg = Some(tr("Enter a username").into());
            cx.notify();
            return;
        }
        self.login_with_credentials(user, pass, cx);
    }

    fn save_new_or_edited_server(&mut self, is_edit: bool, cx: &mut Context<Self>) {
        if self.is_logging_in {
            return;
        }
        let raw_addr = self.srv_addr_input.read(cx).text().trim().to_string();
        let raw_alt = self.srv_alt_input.read(cx).text().trim().to_string();
        let name = self.srv_name_input.read(cx).text().trim().to_string();
        if !crate::backend::normalizer::server_urls_equal(
            &raw_addr,
            crate::backend::REQUIRED_JELLYFIN_URL,
        ) || !raw_alt.is_empty()
        {
            self.error_msg = Some(format!(
                "Jadua Media only connects to {}.",
                crate::backend::REQUIRED_JELLYFIN_URL
            ));
            cx.notify();
            return;
        }
        let (local_ep, remote_ep) =
            match crate::backend::normalizer::validate_dual_endpoints(&raw_addr, &raw_alt) {
                Ok(eps) => eps,
                Err(msg) => {
                    self.error_msg = Some(msg);
                    cx.notify();
                    return;
                }
            };

        let jf = self.app_state.read(cx).jellyfin.clone();
        let cache = self.app_state.read(cx).cache.clone();
        let existing_srv = if is_edit {
            self.target_server.clone()
        } else {
            None
        };

        let expected = match existing_srv
            .as_ref()
            .map(|s| cache.jellyfin_id(s))
            .unwrap_or_else(|| cache.expected_identity(local_ep.as_deref(), remote_ep.as_deref()))
        {
            Ok(v) => v,
            Err(_) => {
                self.error_msg = Some(tr("Could not read the saved server identity").into());
                cx.notify();
                return;
            }
        };
        self.is_logging_in = true;
        self.error_msg = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let l_req = local_ep.clone();
            let r_req = remote_ep.clone();
            let res = crate::tokio_rt::run_tokio(async move {
                jf.resolve_verified_endpoint(l_req.as_deref(), r_req.as_deref(), expected.as_deref())
                    .await
            })
            .await;

            let _ = this.update(cx, |this, cx| {
                this.is_logging_in = false;
                match res {
                    Ok(ep) => {
                        let candidate = JellyfinServer {
                            id: existing_srv
                                .as_ref()
                                .map(|s| s.id.clone())
                                .unwrap_or_else(|| crate::backend::cache::server_endpoint_id(&ep.url)),
                            name: if name.is_empty() {
                                ep.info.server_name.clone()
                            } else {
                                name
                            },
                            url: ep.url.clone(),
                            local_url: local_ep.clone(),
                            remote_url: remote_ep.clone(),
                            last_connected: Some(chrono::Utc::now().to_rfc3339()),
                            last_user_id: existing_srv.as_ref().and_then(|s| s.last_user_id.clone()),
                            last_username: existing_srv.as_ref().and_then(|s| s.last_username.clone()),
                            ping_ms: Some(ep.ping_ms),
                            version: Some(ep.info.version.clone()),
                        };
                        let saved_res = if let Some(prev) = existing_srv.as_ref() {
                            cache.update_server_by_id(&prev.id, &candidate, &ep.info.id)
                        } else {
                            cache.upsert_server_endpoints(&candidate, Some(&ep.info.id), false)
                        };
                        let Ok(saved_srv) = saved_res else {
                            this.error_msg = Some(tr("Could not save this server. Check for duplicate addresses or a different server identity.").into());
                            cx.notify();
                            return;
                        };
                        let matched_active = existing_srv
                            .as_ref()
                            .map(|prev| {
                                this.app_state
                                    .read(cx)
                                    .active_session
                                    .as_ref()
                                    .map(|a| prev.matches_url(&a.server_url))
                                    .unwrap_or(false)
                            })
                            .unwrap_or(false);
                        if matched_active {
                            this.app_state.update(cx, |s, _| {
                                if let Some(sess) = s.active_session.as_mut() {
                                    sess.server_url = saved_srv.url.clone();
                                    sess.server_name = Some(saved_srv.name.clone());
                                    sess.local_url = saved_srv.local_url.clone();
                                    sess.remote_url = saved_srv.remote_url.clone();
                                    let _ = s.cache.set_active_session(Some(sess));
                                }
                                s.persist_from_cache();
                            });
                        } else {
                            this.app_state.update(cx, |s, _| s.persist_from_cache());
                        }
                        this.app_state
                            .update(cx, |s, cx| s.saved_accounts_changed(matched_active, cx));
                        this.ping_all_servers(cx);
                        if is_edit {
                            this.target_server = Some(saved_srv);
                            this.mode = ProfileViewMode::Home;
                        } else {
                            // A server is only useful once someone signs in to it.
                            this.select_target_server(saved_srv, true, cx);
                        }
                    }
                    Err(e) => {
                        this.error_msg = Some(crate::backend::jellyfin::user_facing_error(&e));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn remove_target_server(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.target_server.clone() else {
            return;
        };
        self.app_state.update(cx, |st, cx| {
            if st.cache.remove_server(&s.id).is_err() {
                st.show_toast(tr("Could not remove server"), true, cx);
                return;
            }
            let removed_active = st
                .active_session
                .as_ref()
                .map(|a| s.matches_url(&a.server_url))
                .unwrap_or(false);
            st.persist_from_cache();
            if removed_active {
                let _ = st.cache.set_active_session(None);
                st.active_session = None;
                st.federation_settings = Default::default();
                st.apply_copy_choice();
                st.session_auth_failed = false;
                st.server_ping_ms = None;
                st.server_version = None;
                st.is_loading_content = false;
                st.clear_server_session_content(cx);
                st.content_generation = st.content_generation.wrapping_add(1);
                if st.saved_servers.is_empty() {
                    st.active_modal = Some(ActiveModal::StartupWizard);
                }
            } else {
                st.saved_accounts_changed(false, cx);
            }
            cx.notify();
        });
        self.delete_confirm_server_id = None;
        self.target_server = self.app_state.read(cx).saved_servers.first().cloned();
        self.mode = ProfileViewMode::Home;
        self.ping_all_servers(cx);
        cx.notify();
    }

    fn target_label(&self, cx: &Context<Self>) -> String {
        self.target_server
            .as_ref()
            .map(|s| self.app_state.read(cx).server_display_label(s))
            .unwrap_or_else(|| tr("this server").to_string())
    }

    fn heading(&self, cx: &Context<Self>) -> (IconName, String, String) {
        let st = self.app_state.read(cx);
        let target = self.target_label(cx);
        let signing_in = trf("Sign in to {}", &[&target]);
        // Pages after the profile picker keep saying where this sign-in lands.
        let purpose = |how: String| {
            if self.adding_to_unified {
                trf("{}, for your Unified Library", &[&how])
            } else {
                how
            }
        };
        match self.mode {
            ProfileViewMode::Home => (
                IconName::Users,
                tr("Profiles & Servers").into(),
                match st.active_session.as_ref() {
                    Some(a) if st.session_auth_failed => trf(
                        "{} on {} needs to sign in again",
                        &[&a.username, &st.active_server_display_label()],
                    ),
                    Some(a) => trf(
                        "Signed in as {} on {}",
                        &[&a.username, &st.active_server_display_label()],
                    ),
                    None => tr("Choose a profile to continue").into(),
                },
            ),
            ProfileViewMode::SignIn => (
                IconName::LogIn,
                signing_in,
                if self.adding_to_unified {
                    tr("Choose the profile to use in your Unified Library").into()
                } else {
                    tr("Choose who's signing in").into()
                },
            ),
            ProfileViewMode::Password => (
                IconName::LogIn,
                signing_in,
                purpose(
                    self.selected_user
                        .as_ref()
                        .map(|u| trf("As {}", &[&u.name]))
                        .unwrap_or_default(),
                ),
            ),
            ProfileViewMode::ManualLogin => (
                IconName::LogIn,
                signing_in,
                purpose(tr("With a username and password").into()),
            ),
            ProfileViewMode::QuickConnect => (
                IconName::LogIn,
                signing_in,
                purpose(tr("With Quick Connect").into()),
            ),
            ProfileViewMode::AddServer => (
                IconName::Server,
                tr("Add a server").into(),
                tr("Enter the address you use to reach Jellyfin").into(),
            ),
            ProfileViewMode::EditServer => (
                IconName::Server,
                trf("Edit {}", &[&target]),
                tr("Its name and addresses on this device").into(),
            ),
        }
    }
}

impl Render for ProfileSwitcherModal {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let has_session = self.app_state.read(cx).active_session.is_some();
        let (header_icon, title, subtitle) = self.heading(cx);
        let on_home = self.mode == ProfileViewMode::Home;

        let body = match self.mode {
            ProfileViewMode::Home => self.render_home(cx).into_any_element(),
            ProfileViewMode::SignIn => self.render_sign_in(cx).into_any_element(),
            ProfileViewMode::Password => self.render_password_view(cx).into_any_element(),
            ProfileViewMode::ManualLogin => self.render_manual_login_view(cx).into_any_element(),
            ProfileViewMode::QuickConnect => self.render_quick_connect_view(cx).into_any_element(),
            ProfileViewMode::AddServer => self.render_server_form(false, cx).into_any_element(),
            ProfileViewMode::EditServer => self.render_server_form(true, cx).into_any_element(),
        };

        super::modal_backdrop("profile-modal-backdrop")
            .font_family(theme::interface_font())
            .items_center()
            .p(px(24.))
            .child(
                div()
                    .id("profile-modal-card")
                    .w(px(720.))
                    .max_w_full()
                    .max_h_full()
                    .rounded(radii::wizard())
                    .bg(colors::surface())
                    .border_1()
                    .border_color(colors::border_subtle())
                    .shadow_2xl()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .px(px(24.))
                            .py(px(20.))
                            .border_b_1()
                            .border_color(colors::border_faint())
                            .flex()
                            .items_center()
                            .gap(px(14.))
                            .when(!on_home, |r| {
                                r.child(
                                    icon_button(
                                        "pm-back",
                                        IconName::ArrowLeft,
                                        colors::text_primary(),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| this.back(cx))),
                                )
                            })
                            .when(on_home, |r| {
                                r.child(
                                    div()
                                        .size(px(40.))
                                        .flex_shrink_0()
                                        .rounded(radii::control())
                                        .bg(colors::emerald_tint())
                                        .border_1()
                                        .border_color(colors::emerald_border())
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(icon(header_icon, 18., colors::emerald_light())),
                                )
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(px(ft(19.)))
                                            .font_weight(gpui::FontWeight::BLACK)
                                            .text_color(colors::text_primary())
                                            .truncate()
                                            .child(ellipsis(title)),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(ft(12.)))
                                            .text_color(colors::text_muted())
                                            .truncate()
                                            .child(ellipsis(subtitle)),
                                    ),
                            )
                            .when(has_session, |r| {
                                r.child(
                                    icon_button(
                                        "pm-close-btn",
                                        IconName::X,
                                        colors::text_secondary(),
                                    )
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.app_state.update(cx, |s, cx| {
                                                s.active_modal = None;
                                                cx.notify();
                                            });
                                        },
                                    )),
                                )
                            }),
                    )
                    .child(
                        div()
                            .id("pm-body-scroll")
                            .flex_1()
                            .min_h(px(0.))
                            .overflow_y_scroll()
                            .child(body),
                    )
                    .with_animation(
                        "prof-fade-in",
                        gpui::Animation::new(std::time::Duration::from_millis(160))
                            .with_easing(gpui::ease_out_quint()),
                        |el, delta| el.opacity(0.15 + delta * 0.85),
                    ),
            )
    }
}

impl ProfileSwitcherModal {
    fn render_home(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .p(px(24.))
            .flex()
            .flex_col()
            .gap(px(22.))
            .when_some(self.error_msg.clone(), |col, err| col.child(error_box(err)))
            .child(self.render_profiles_section(cx))
            .child(self.render_servers_section(cx))
            .child(self.render_unified_section(cx))
    }

    /// Every profile saved on this device, the signed-in one first: one click switches.
    fn render_profiles_section(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let st = self.app_state.read(cx);
        let servers = st.saved_servers.clone();
        let active = st.active_session.clone();
        let auth_failed = st.session_auth_failed;
        let server_rank = |url: &str| {
            servers
                .iter()
                .position(|s| s.matches_url(url))
                .unwrap_or(usize::MAX)
        };
        let is_current = |p: &JellyfinSession| {
            active.as_ref().is_some_and(|a| {
                a.user_id == p.user_id && same_server(&servers, &a.server_url, &p.server_url)
            })
        };
        let mut profiles = st.saved_profiles.clone();
        profiles.sort_by_key(|p| {
            (
                !is_current(p),
                server_rank(&p.server_url),
                p.username.to_lowercase(),
            )
        });
        let rows: Vec<_> = profiles
            .into_iter()
            .map(|p| {
                let label = servers
                    .iter()
                    .find(|s| s.matches_url(&p.server_url))
                    .map(|s| st.server_display_label(s))
                    .or_else(|| p.server_name.clone())
                    .unwrap_or_else(|| p.server_url.clone());
                let current = is_current(&p);
                (p, label, current)
            })
            .collect();
        let add_target = st
            .active_session
            .as_ref()
            .and_then(|a| servers.iter().find(|s| s.matches_url(&a.server_url)))
            .or(servers.first())
            .cloned();
        let has_session = active.is_some();

        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(section_header(tr("PROFILES")).when_some(add_target, |h, srv| {
                h.child(
                    button("pm-add-profile", Btn::Plain)
                        .child(icon(IconName::Plus, 13., colors::text_primary()))
                        .child(tr("Add profile"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.select_target_server(srv.clone(), true, cx);
                            this.adding_to_unified = false;
                        })),
                )
            }))
            .when(rows.is_empty(), |col| {
                col.child(
                    div()
                        .py(px(6.))
                        .text_size(px(ft(13.)))
                        .text_color(colors::text_muted())
                        .child(tr("No one is signed in on this device yet. Add a profile to start watching.")),
                )
            })
            .children(rows.into_iter().map(|(p, server_label, current)| {
                let key = profile_key(&p.server_url, &p.user_id);
                let armed = self.armed_profile.as_deref() == Some(key.as_str());
                let needs_sign_in = p.token.is_empty() || (current && auth_failed);
                let av = build_user_avatar_url(&p.server_url, &p.user_id, p.primary_image_tag.as_deref())
                    .unwrap_or_default();
                let clickable = !current && !needs_sign_in;
                let row_switch = p.clone();
                let action = p.clone();
                let forget = p.clone();
                let action_key = key.clone();
                let forget_key = key.clone();

                div()
                    .id(SharedString::from(format!("pm-profile-{key}")))
                    .px(px(14.))
                    .py(px(10.))
                    .rounded(radii::control())
                    .bg(colors::modal_wizard())
                    .border_1()
                    .border_color(if current {
                        colors::emerald_border()
                    } else {
                        colors::border_subtle()
                    })
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .when(clickable, |r| {
                        r.cursor(CursorStyle::PointingHand)
                            .hover(|s| s.border_color(colors::border_medium()).bg(colors::pill_surface()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.switch_to_profile(row_switch.clone(), cx);
                            }))
                    })
                    .child(avatar(
                        SharedString::from(format!("pm-av-{key}")),
                        av,
                        &p.username,
                        40.,
                        if current { colors::emerald_light() } else { colors::border_subtle() },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .min_w_0()
                                    .child(
                                        // A flex wrapper, not a block: taffy's block sizing pass re-lays
                                        // its child at min-content and a cached final layout keeps that "…".
                                        div()
                                            .flex()
                                            .min_w_0()
                                            .max_w(px(260.))
                                            .text_size(px(ft(14.)))
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(colors::text_primary())
                                            .truncate()
                                            .child(ellipsis(p.username.clone())),
                                    )
                                    .when(current && !needs_sign_in, |r| {
                                        r.child(tag(tr("Signed in"), colors::emerald_light(), colors::emerald_tint()))
                                    })
                                    .when(needs_sign_in, |r| {
                                        r.child(tag(tr("Signed out"), colors::amber_light(), colors::amber_tint()))
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(ft(12.)))
                                    .text_color(colors::text_muted())
                                    .truncate()
                                    .child(ellipsis(server_label)),
                            ),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("pm-actions-{key}")))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            // The buttons change width as Forget arms and disarms: a click that
                            // lands beside them must not fall through to the row's switch.
                            .on_click(|_, _, cx| cx.stop_propagation())
                            .map(|row| {
                            if needs_sign_in {
                                row.child(
                                    button(SharedString::from(format!("pm-reauth-{key}")), Btn::Primary)
                                        .child(tr("Sign in again"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            cx.stop_propagation();
                                            this.reauthenticate(&action, cx, window);
                                        })),
                                )
                            } else if current {
                                row.child(
                                    button(
                                        SharedString::from(format!("pm-signout-{key}")),
                                        if armed { Btn::DangerArmed } else { Btn::Danger },
                                    )
                                    .child(icon(
                                        IconName::LogOut,
                                        13.,
                                        if armed { colors::white() } else { colors::red_light() },
                                    ))
                                    .child(if armed { tr("Click again to sign out") } else { tr("Sign out") })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        if this.armed_profile.as_deref() == Some(action_key.as_str()) {
                                            // Revokes the token and forgets the saved profile.
                                            this.armed_profile = None;
                                            this.app_state.update(cx, |s, cx| s.sign_out(cx));
                                        } else {
                                            this.arm_profile(action_key.clone(), cx);
                                        }
                                    })),
                                )
                            } else {
                                row.child(
                                    button(SharedString::from(format!("pm-switch-{key}")), Btn::Plain)
                                        .child(if has_session { tr("Switch") } else { tr("Continue") })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.switch_to_profile(action.clone(), cx);
                                        })),
                                )
                            }
                        })
                        .when(!current, |row| {
                            row.child(if armed {
                                button(SharedString::from(format!("pm-forget-{key}")), Btn::DangerArmed)
                                    .child(tr("Forget"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.forget_profile(&forget, cx);
                                    }))
                                    .into_any_element()
                            } else {
                                icon_button(
                                    SharedString::from(format!("pm-forget-{key}")),
                                    IconName::Trash2,
                                    colors::text_muted(),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.arm_profile(forget_key.clone(), cx);
                                }))
                                .into_any_element()
                            })
                        })
                    )
            }))
    }

    fn render_servers_section(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let st = self.app_state.read(cx);
        let servers = st.saved_servers.clone();
        let active = st.active_session.clone();
        let is_admin = st.is_admin_for(None) == Some(true);
        let rows: Vec<_> = servers
            .iter()
            .map(|srv| {
                let is_active = active
                    .as_ref()
                    .is_some_and(|a| srv.matches_url(&a.server_url));
                let signed_in = st
                    .saved_profiles
                    .iter()
                    .any(|p| srv.matches_url(&p.server_url) && !p.token.is_empty());
                (
                    srv.clone(),
                    st.server_display_label(srv),
                    is_active,
                    signed_in,
                )
            })
            .collect();
        // The server in use first, as the profile list puts the signed-in profile first.
        let mut rows = rows;
        rows.sort_by_key(|(_, _, is_active, _)| !*is_active);

        div()
            .flex()
            .flex_col()
            .gap(px(8.))
.child(
                section_header(tr("SERVERS")).child(
                    button("pm-add-server-btn", Btn::Plain)
                        .child(icon(IconName::Plus, 13., colors::text_primary()))
                        .child(tr("Add server"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_server_form(None, window, cx);
                        })),
                ),
            )
            .children(rows.into_iter().map(|(srv, label, is_active, signed_in)| {
                let (local_ep, remote_ep) = srv.normalized_endpoints();
                let addresses = [local_ep, remote_ep]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join("  ·  ");
                let (status, fg, bg) = match self.ping_states.get(&srv.id) {
                    Some(ServerPingState::Online { ms, is_local, .. }) => (
trf(
                            "Online · {} ms · {}",
                            &[ms, &if *is_local { tr("home network") } else { tr("internet") }],
                        ),
                        colors::emerald_light(),
                        colors::emerald_tint(),
                    ),
Some(ServerPingState::Offline) => {
                        (tr("Offline").to_string(), colors::red_light(), colors::red_tint())
                    }
                    _ => (
                        tr("Checking…").to_string(),
                        colors::text_muted(),
                        colors::pill_surface(),
                    ),
                };
                let version = match self.ping_states.get(&srv.id) {
                    Some(ServerPingState::Online { version, .. }) => Some(version.clone()),
                    _ => srv.version.clone(),
                };
                let sign_in_srv = srv.clone();
                let edit_srv = srv.clone();
                let sid = srv.id.clone();

                div()
                    .id(SharedString::from(format!("srv-card-{sid}")))
                    .px(px(14.))
                    .py(px(12.))
                    .rounded(radii::control())
                    .bg(colors::modal_wizard())
                    .border_1()
                    .border_color(if is_active {
                        colors::border_medium()
                    } else {
                        colors::border_subtle()
                    })
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .size(px(40.))
                            .flex_shrink_0()
                            .rounded(radii::control())
                            .bg(colors::pill_surface())
                            .border_1()
                            .border_color(colors::border_subtle())
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(IconName::Server, 18., colors::text_secondary())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .min_w_0()
                                    .child(
                                        // A flex wrapper, not a block: taffy's block sizing pass re-lays
                                        // its child at min-content and a cached final layout keeps that "…".
                                        div()
                                            .flex()
                                            .min_w_0()
                                            .max_w(px(240.))
                                            .text_size(px(ft(14.)))
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(colors::text_primary())
                                            .truncate()
                                            .child(ellipsis(label)),
                                    )
                                    .child(tag(status, fg, bg)),
                            )
                            .child(
                                div()
                                    .font_family(theme::FONT_MONO)
                                    .text_size(px(ft(11.)))
                                    .text_color(colors::text_muted())
                                    .truncate()
                                    .child(ellipsis(match version {
                                        Some(v) => format!("{addresses}  ·  Jellyfin {v}"),
                                        None => addresses,
                                    })),
                            ),
                    )
                    .when(is_active && is_admin, |r| {
                        r.child(
                            button(SharedString::from(format!("srv-dash-{sid}")), Btn::Plain)
                                .child(icon(IconName::Activity, 13., colors::text_primary()))
                                .child(tr("Dashboard"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.app_state.update(cx, |s, cx| {
                                        s.active_modal = Some(ActiveModal::ServerDashboard);
                                        cx.notify();
                                    });
                                })),
                        )
                    })
                    .when(!signed_in, |r| {
                        r.child(
button(SharedString::from(format!("srv-signin-{sid}")), Btn::Primary)
                                .child(tr("Sign in"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.select_target_server(sign_in_srv.clone(), true, cx);
                                },
                            )),
                        )
                    })
                    .child(
                        icon_button(
                            SharedString::from(format!("srv-edit-{sid}")),
                            IconName::Edit3,
                            colors::text_secondary(),
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.open_server_form(Some(edit_srv.clone()), window, cx);
                            },
                        )),
                    )
            }))
    }

    /// One switch to show every ticked server's libraries together, and which profile each
    /// server uses. Only there once a second server is saved.
    fn render_unified_section(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let st = self.app_state.read(cx);
        let servers = st.saved_servers.clone();
        let Some(active) = st.active_session.clone().filter(|_| servers.len() > 1) else {
            return div().into_any_element();
        };
        let enabled = st.federation_settings.enabled;
        let primary_name = st.active_server_display_label();
        struct Row {
            srv: JellyfinServer,
            is_primary: bool,
            included: bool,
            label: String,
            user: Option<String>,
            expired: bool,
            health: Option<(bool, Option<u64>, Option<String>)>,
        }
        let mut rows: Vec<Row> = servers
            .iter()
            .map(|srv| {
                let is_primary = srv.matches_url(&active.server_url);
                Row {
                    srv: srv.clone(),
                    is_primary,
                    included: is_primary || st.is_federation_member(srv),
                    label: st.server_display_label(srv),
                    user: if is_primary {
                        Some(active.username.clone())
                    } else {
                        st.linked_user(srv)
                            .and_then(|uid| {
                                st.saved_profiles
                                    .iter()
                                    .find(|p| p.user_id == uid && srv.matches_url(&p.server_url))
                            })
                            .map(|p| p.username.clone())
                    },
                    expired: st
                        .federated_sessions
                        .iter()
                        .any(|m| m.tag.server_id == srv.id && m.auth_failed),
                    health: st
                        .federated_sessions
                        .iter()
                        .find(|m| m.tag.server_id == srv.id)
                        .filter(|_| enabled)
                        .map(|m| {
                            let (online, ms) = st.member_health(m);
                            (online, ms, m.last_error.clone())
                        }),
                }
            })
            .collect();
        rows.sort_by_key(|r| !r.is_primary);

        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                section_header(tr("UNIFIED LIBRARY")).child(
                    switch("pm-unified-toggle", enabled)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.app_state
                                .update(cx, |s, cx| s.set_federation_enabled(!enabled, cx));
                            cx.notify();
                        })),
                ),
            )
            .child(
                div()
                    .id("pm-unified-card")
                    .p(px(14.))
                    .rounded(radii::control())
                    .bg(colors::modal_wizard())
                    .border_1()
                    .border_color(if enabled { colors::accent_border() } else { colors::border_subtle() })
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_size(px(ft(12.)))
                            .text_color(colors::text_secondary())
                            .child(tr("Browse the ticked servers' titles together as one library, each through the profile shown.")),
                    )
                    .children(rows.into_iter().map(|row| {
                        let Row { srv, is_primary, included, label, user, expired, health } = row;
                        let change = srv.clone();
                        let toggle = srv.clone();
                        div()
                            .id(SharedString::from(format!("pm-unified-srv-{}", srv.id)))
                            .px(px(12.))
                            .py(px(8.))
                            .rounded(radii::control())
                            .bg(colors::pill_surface())
                            .border_1()
                            .border_color(colors::border_faint())
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .when(!is_primary, |r| {
                                r.cursor(CursorStyle::PointingHand)
                                    .hover(|s| s.bg(colors::pill_hover()))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if this.is_logging_in {
                                            return;
                                        }
                                        if included {
                                            this.app_state.update(cx, |s, cx| {
                                                s.set_member_profile(&toggle, None, cx);
                                            });
                                            cx.notify();
                                        } else {
                                            this.select_target_server(toggle.clone(), true, cx);
                                            this.adding_to_unified = true;
                                        }
                                    }))
                            })
                            .child(
                                div()
                                    .size(px(18.))
                                    .flex_shrink_0()
                                    .rounded(px(5.))
                                    .border_1()
                                    .border_color(if included { colors::accent() } else { colors::border_medium() })
                                    .bg(if included { colors::accent() } else { gpui::transparent_black() })
                                    .opacity(if is_primary { 0.6 } else { 1.0 })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .when(included, |b| b.child(icon(IconName::Check, 12., colors::on_accent()))),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(ft(13.)))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(colors::text_primary())
                                    .child(ellipsis(match user {
                                        Some(name) => format!("{label} · {name}"),
                                        None => label,
                                    })),
                            )
                            .when_some(health.filter(|_| included && !expired), |r, (online, ms, err)| {
                                r.child(if online {
                                    tag(
                                        ms.map(|m| format!("{m} ms")).unwrap_or_else(|| tr("Online").into()),
                                        colors::emerald_light(),
                                        colors::emerald_tint(),
                                    )
                                    .into_any_element()
                                } else {
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .min_w_0()
                                        .when_some(err, |d, e| {
                                            d.child(
                                                div()
                                                    .max_w(px(200.))
                                                    .text_size(px(ft(11.)))
                                                    .text_color(colors::text_muted())
                                                    .child(ellipsis(e)),
                                            )
                                        })
                                        .child(tag(tr("Offline"), colors::red_light(), colors::red_tint()))
                                        .into_any_element()
                                })
                            })
                            .map(|r| {
                                if is_primary {
                                    r.child(tag(tr("Signed in here"), colors::emerald_light(), colors::emerald_tint()))
                                } else {
                                    r.child(
                                        button(SharedString::from(format!("pm-choose-{}", srv.id)), Btn::Plain)
                                            .child(if expired {
                                                tr("Sign in again")
                                            } else if included {
                                                tr("Change profile")
                                            } else {
                                                tr("Choose profile")
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                if this.is_logging_in {
                                                    return;
                                                }
                                                this.select_target_server(change.clone(), true, cx);
                                                this.adding_to_unified = true;
                                            })),
                                    )
                                }
                            })
                    }))
                    .child(
                        div()
                            .text_size(px(ft(11.)))
                            .text_color(colors::text_subtle())
                            .child(trf(
                                "Home layout, preferences and the dashboard follow {}. Pick which server's copy plays under Video Versions on a title's page.",
                                &[&primary_name],
                            )),
                    ),
            )
            .into_any_element()
    }

    /// Who is signing in to the target server: its people, then a username and password or
    /// Quick Connect.
    fn render_sign_in(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let st = self.app_state.read(cx);
        let servers = st.saved_servers.clone();
        let active = st.active_session.clone();
        let target = self.target_server.clone();
        let srv_url = target
            .as_ref()
            .map(|s| normalize_server_url(&s.url))
            .unwrap_or_default();
        let target_label = self.target_label(cx);
        let linking = self.adding_to_unified;
        let library_on = st.federation_settings.enabled || self.enable_library_after_link;
        let other_server = active
            .as_ref()
            .zip(target.as_ref())
            .is_some_and(|(a, t)| !t.matches_url(&a.server_url));
        let active_label = st.active_server_display_label();
        let strip: Vec<(JellyfinServer, String)> = servers
            .iter()
            .map(|s| (s.clone(), st.server_display_label(s)))
            .collect();

        // The server's people, plus saved profiles it doesn't list (hidden users).
        let saved_here: Vec<JellyfinSession> = st
            .saved_profiles
            .iter()
            .filter(|p| {
                target
                    .as_ref()
                    .is_some_and(|s| s.matches_url(&p.server_url))
            })
            .cloned()
            .collect();
        let mut people = self.public_users.clone();
        for p in &saved_here {
            if !people.iter().any(|u| u.id == p.user_id) {
                people.push(user_of(p));
            }
        }
        let expired_member = |uid: &str| {
            st.federated_sessions.iter().any(|m| {
                m.auth_failed
                    && m.session.user_id == uid
                    && target.as_ref().is_some_and(|s| s.id == m.tag.server_id)
            })
        };
        let entries: Vec<_> = people
            .into_iter()
            .map(|u| {
                let is_cur = active.as_ref().is_some_and(|a| {
                    a.user_id == u.id
                        && target
                            .as_ref()
                            .is_some_and(|s| s.matches_url(&a.server_url))
                });
                let saved = saved_here
                    .iter()
                    .find(|p| p.user_id == u.id && !p.token.is_empty())
                    .filter(|_| !(is_cur && st.session_auth_failed))
                    .filter(|_| !(linking && expired_member(&u.id)))
                    .cloned();
                (u, saved, is_cur)
            })
            .collect();

        div()
            .p(px(24.))
            .flex()
            .flex_col()
            .gap(px(16.))
            // Which server to sign in to; a server being linked stays fixed.
            .when(!linking && strip.len() > 1, |col| {
                col.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .children(strip.into_iter().map(|(s, label)| {
                            let selected = target.as_ref().is_some_and(|t| t.id == s.id);
                            let sc = s.clone();
                            div()
                                .id(SharedString::from(format!("pstrip-{}", s.id)))
                                .cursor(CursorStyle::PointingHand)
                                .px(px(12.))
                                .py(px(5.))
                                .rounded(radii::pill())
                                .bg(if selected { colors::accent() } else { colors::pill_surface() })
                                .border_1()
                                .border_color(if selected { colors::accent() } else { colors::border_subtle() })
                                .text_size(px(ft(12.)))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(if selected { colors::on_accent() } else { colors::text_secondary() })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.select_target_server(sc.clone(), false, cx);
                                }))
                                .child(label)
                        })),
                )
            })
            .when(other_server, |col| {
                let (text, flip) = if linking {
                    (
                        if library_on {
                            trf("You stay signed in to {}, and the titles on {} join your Unified Library.", &[&active_label, &target_label])
                        } else {
                            trf("You stay signed in to {}. {} is added to your Unified Library, which is off; turn it on to see its titles.", &[&active_label, &target_label])
                        },
                        trf("Switch to {} instead", &[&target_label]),
                    )
                } else {
                    (
                        trf("Signing in switches CrustyFin to {}.", &[&target_label]),
                        trf("Combine it with {} instead", &[&active_label]),
                    )
                };
                col.child(
                    div()
                        .px(px(14.))
                        .py(px(10.))
                        .rounded(radii::control())
                        .bg(colors::accent_tint())
                        .border_1()
                        .border_color(colors::accent_border())
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(10.))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(240.))
                                .text_size(px(ft(12.)))
                                .text_color(colors::text_primary())
                                .child(text),
                        )
                        .child(
                            button("pm-flip-link", Btn::Plain)
                                .child(flip)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if this.is_logging_in {
                                        return;
                                    }
                                    this.adding_to_unified = !linking;
                                    this.enable_library_after_link = !linking;
                                    this.error_msg = None;
                                    cx.notify();
                                })),
                        ),
                )
            })
            .when_some(self.error_msg.clone(), |col, err| col.child(error_box(err)))
            .when(self.loading_users && entries.is_empty(), |col| {
                col.child(
                    div()
                        .py(px(24.))
                        .flex()
                        .justify_center()
                        .child(status_loading_pill(
                            "pm-profiles-loading",
                            tr("Loading this server's profiles…").into(),
                            1.0,
                        )),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_center()
                    .gap(px(20.))
                    .py(px(6.))
                    .children(entries.into_iter().map(|(u, saved, is_cur)| {
                        let av = build_user_avatar_url(&srv_url, &u.id, u.primary_image_tag.as_deref())
                            .unwrap_or_default();
                        let u_click = u.clone();
                        let saved_click = saved.clone();
                        let has_saved = saved.is_some();
                        div()
                            .id(SharedString::from(format!("pm-prof-{}-{}", srv_url, u.id)))
                            .cursor(CursorStyle::PointingHand)
                            .w(px(104.))
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(8.))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if this.is_logging_in {
                                    return;
                                }
                                match saved_click.clone() {
                                    Some(sess) if this.adding_to_unified => {
                                        this.link_saved_profile(&sess.user_id, cx);
                                    }
                                    Some(_) if is_cur => {
                                        this.app_state.update(cx, |s, cx| {
                                            s.active_modal = None;
                                            cx.notify();
                                        });
                                    }
                                    Some(sess) => this.switch_to_profile(sess, cx),
                                    None if u_click.has_password.unwrap_or(true) => {
                                        this.selected_user = Some(u_click.clone());
                                        this.error_msg = None;
                                        this.pass_input.update(cx, |i, cx| {
                                            i.clear(cx);
                                            i.focus(window);
                                        });
                                        this.mode = ProfileViewMode::Password;
                                        cx.notify();
                                    }
                                    None => this.login_with_credentials(
                                        u_click.name.clone(),
                                        String::new(),
                                        cx,
                                    ),
                                }
                            }))
                            .child(
                                div()
                                    .relative()
                                    .size(px(76.))
                                    .child(
                                        avatar(
                                            SharedString::from(format!("pm-av-{}-{}", srv_url, u.id)),
                                            av,
                                            &u.name,
                                            76.,
                                            if is_cur { colors::emerald_light() } else { colors::border_subtle() },
                                        )
                                        .hover(|s| s.border_color(colors::accent())),
                                    )
                                    .child(
                                        div()
                                            .absolute()
                                            .bottom(px(0.))
                                            .right(px(0.))
                                            .size(px(24.))
                                            .rounded(radii::pill())
                                            .bg(colors::surface())
                                            .border_1()
                                            .border_color(colors::border_medium())
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(icon(
                                                if is_cur && has_saved {
                                                    IconName::Check
                                                } else if has_saved {
                                                    IconName::KeyRound
                                                } else {
                                                    IconName::Lock
                                                },
                                                12.,
                                                if has_saved {
                                                    colors::emerald_light()
                                                } else {
                                                    colors::text_secondary()
                                                },
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .max_w_full()
                                    .text_size(px(ft(13.)))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(colors::text_primary())
                                    .truncate()
                                    .child(ellipsis(u.name.clone())),
                            )
                            .child(
                                div()
                                    .text_size(px(ft(11.)))
                                    .text_color(if has_saved { colors::emerald_light() } else { colors::text_muted() })
                                    .child(if is_cur && has_saved {
                                        tr("Signed in")
                                    } else if has_saved {
                                        tr("Saved")
                                    } else {
                                        tr("Password")
                                    }),
                            )
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap(px(8.))
                    .child(
                        button("pm-open-manual", Btn::Plain)
                            .child(icon(IconName::User, 13., colors::text_secondary()))
                            .child(tr("Use a username and password"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.error_msg = None;
                                this.mode = ProfileViewMode::ManualLogin;
                                this.manual_user_input.update(cx, |i, cx| {
                                    i.clear(cx);
                                    i.focus(window);
                                });
                                cx.notify();
                            })),
                    )
                    .child(
                        button("pm-open-quick-connect", Btn::Plain)
                            .child(icon(IconName::Smartphone, 13., colors::text_secondary()))
                            .child(tr("Use Quick Connect"))
                            .on_click(cx.listener(|this, _, _, cx| this.start_quick_connect(cx))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .justify_center()
                    .font_family(theme::FONT_MONO)
                    .text_size(px(ft(11.)))
                    .text_color(colors::text_subtle())
                    .child(srv_url),
            )
    }

    fn render_quick_connect_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .p(px(28.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(14.))
            .when_some(self.qc_code.clone(), |col, code| {
                col.child(
                    div()
                        .px(px(22.))
                        .py(px(12.))
                        .rounded(radii::control())
                        .bg(colors::modal_wizard())
                        .border_1()
                        .border_color(colors::accent_border())
                        .font_family(theme::FONT_MONO)
                        .text_size(px(ft(34.)))
                        .font_weight(gpui::FontWeight::BLACK)
                        .text_color(colors::text_primary())
                        .child(code),
                )
                .child(
                    div()
                        .max_w(px(460.))
                        .text_size(px(ft(12.)))
                        .text_color(colors::text_muted())
                        .child(tr("On a phone, browser or TV already signed in to this server as you, open your profile's Quick Connect page and enter this code. No password is sent from this device.")),
                )
            })
            .when_some(self.qc_status.clone(), |col, status| {
                col.child(
                    div()
                        .text_size(px(ft(12.)))
                        .text_color(colors::text_subtle())
                        .child(status),
                )
            })
            .when_some(self.error_msg.clone(), |col, err| col.child(error_box(err)))
            .when(self.qc_code.is_none() && self.qc_status.is_none(), |col| {
                col.child(
                    button("pm-qc-retry", Btn::Primary)
                        .child(tr("Get a new code"))
                        .on_click(cx.listener(|this, _, _, cx| this.start_quick_connect(cx))),
                )
            })
    }

    fn render_password_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(u) = self.selected_user.as_ref() else {
            return div().into_any_element();
        };
        let srv_url = self
            .target_server
            .as_ref()
            .map(|s| normalize_server_url(&s.url))
            .unwrap_or_default();
        let av = build_user_avatar_url(&srv_url, &u.id, u.primary_image_tag.as_deref())
            .unwrap_or_default();

        div()
            .p(px(28.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(14.))
            .child(avatar(
                SharedString::from(format!("pm-pw-{}", u.id)),
                av,
                &u.name,
                84.,
                colors::emerald_border(),
            ))
            .child(
                div()
                    .text_size(px(ft(18.)))
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(colors::text_primary())
                    .child(u.name.clone()),
            )
            .when_some(self.error_msg.clone(), |col, err| col.child(error_box(err)))
            .child(
                div()
                    .w(px(300.))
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
                            .child(self.pass_input.clone()),
                    ),
            )
            .child(
                button("pm-pw-submit", Btn::Primary)
                    .px(px(28.))
.child(if self.is_logging_in { tr("Signing in…") } else { tr("Sign in") })
                    .on_click(cx.listener(|this, _, _, cx| this.submit_password_login(cx))),
            )
            .into_any_element()
    }

    fn render_manual_login_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .p(px(28.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .when_some(self.error_msg.clone(), |col, err| col.child(error_box(err)))
            .child(field(tr("Username"), self.manual_user_input.clone(), None))
            .child(field(tr("Password"), self.manual_pass_input.clone(), None))
            .child(
                div().flex().justify_end().child(
                    button("pm-man-go", Btn::Primary)
                        .px(px(24.))
.child(if self.is_logging_in { tr("Signing in…") } else { tr("Sign in") })
                        .on_click(cx.listener(|this, _, _, cx| this.submit_manual_login(cx))),
                ),
            )
    }

    fn render_server_form(&self, is_edit: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let srv_id = self.target_server.as_ref().map(|s| s.id.clone());
        let confirming_del = srv_id.is_some() && self.delete_confirm_server_id == srv_id;
        let insecure = is_plain_http_off_lan(self.srv_addr_input.read(cx).text())
            || is_plain_http_off_lan(self.srv_alt_input.read(cx).text());

        div()
            .p(px(24.))
            .flex()
            .flex_col()
            .gap(px(16.))
            .when_some(self.error_msg.clone(), |col, err| col.child(error_box(err)))
.child(field(tr("Server address"), self.srv_addr_input.clone(), None))
            .child(field(
                tr("Name"),
                self.srv_name_input.clone(),
Some(tr("Optional. How the server appears in CrustyFin.")),
            ))
            .child(field(
                tr("Other address"),
                self.srv_alt_input.clone(),
Some(tr("Optional. If you reach this server differently at home and away (say 192.168.1.20 and jellyfin.example.com), add the other one. CrustyFin uses the home address when it can.")),
            ))
            .when(insecure, |col| {
                col.child(
                    div()
                        .px(px(12.))
                        .py(px(8.))
                        .rounded(radii::control())
                        .bg(colors::amber_tint())
                        .border_1()
                        .border_color(colors::amber_border())
                        .text_size(px(ft(12.)))
                        .text_color(colors::amber_light())
                        .child(tr("An address outside your home network starts with http://, so passwords would travel unencrypted. Use https:// if your server has it.")),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .child(div().when(is_edit, |d| {
                        if confirming_del {
                            d.child(
                                button("pm-confirm-del-srv", Btn::DangerArmed)
                                    .child(tr("Click again to remove"))
                                    .on_click(cx.listener(|this, _, _, cx| this.remove_target_server(cx))),
                            )
                        } else {
                            d.child(
                                button("pm-del-srv", Btn::Danger)
                                    .child(icon(IconName::Trash2, 13., colors::red_light()))
                                    .child(tr("Remove server"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.delete_confirm_server_id =
                                            this.target_server.as_ref().map(|s| s.id.clone());
                                        cx.notify();
                                    })),
                            )
                        }
                    }))
                    .child(
                        button("pm-srv-save", Btn::Primary)
                            .px(px(22.))
                            .child(if self.is_logging_in {
                                tr("Checking…")
                            } else if is_edit {
                                tr("Save")
                            } else {
                                tr("Add server")
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.save_new_or_edited_server(is_edit, cx);
                            })),
                    ),
            )
    }
}
