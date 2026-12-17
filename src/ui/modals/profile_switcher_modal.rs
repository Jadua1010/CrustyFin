use gpui::{
    AnimationExt, AppContext, Context, CursorStyle, Entity, IntoElement, SharedString,
    Subscription, Window, div, prelude::*, px,
};
use crate::ui::widgets::ellipsis_text::ellipsis;
use std::collections::HashMap;

use crate::backend::{
    jellyfin::JellyfinAuthResponse,
    models::{JellyfinPublicUser, JellyfinServer, JellyfinSession},
    normalizer::{build_user_avatar_url, normalize_server_url},
};
use crate::ui::app_state::{ActiveModal, CrustyFinState, SettingsTab};
use crate::ui::icons::{IconName, icon};
use crate::ui::theme::{self, colors, radii};
use crate::ui::widgets::cover_image::circle_avatar_img;
use crate::ui::widgets::text_input::{TextInput, TextInputEvent};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileViewMode {
    Profiles,
    Password,
    ManualLogin,
    QuickConnect,
    Servers,
    AddServer,
    EditServer,
}

#[derive(Debug, Clone)]
enum ServerPingState {
    Checking,
    Online { ms: u64, version: String, is_local: bool },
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
    /// First click on "Sign Out" arms this; a second click within a few seconds signs out.
    sign_out_armed: bool,
    /// Signing in to `target_server` adds it to the Unified Library instead of switching to it.
    adding_to_unified: bool,
    /// The Quick Connect code on show, and what is happening with it.
    qc_code: Option<String>,
    qc_status: Option<String>,
    /// Bumped to stop a Quick Connect wait that was cancelled or replaced.
    qc_epoch: u64,

    pass_input: Entity<TextInput>,
    manual_user_input: Entity<TextInput>,
    manual_pass_input: Entity<TextInput>,
    srv_name_input: Entity<TextInput>,
    srv_local_url_input: Entity<TextInput>,
    srv_remote_url_input: Entity<TextInput>,
    _subs: Vec<Subscription>,
}

impl ProfileSwitcherModal {
    pub fn new(
        app_state: Entity<CrustyFinState>,
        initial_tab_servers: bool,
        initial_server_url: Option<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        let pass_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder("Password")
                .password(true)
                .centered(true)
                .text_size(px(crate::ui::theme::ft(14.)))
        });
        let manual_user_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder("Username")
                .text_size(px(crate::ui::theme::ft(13.)))
        });
        let manual_pass_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder("Password")
                .password(true)
                .text_size(px(crate::ui::theme::ft(13.)))
        });
        let srv_name_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder("Server Name / Alias (optional)")
                .text_size(px(crate::ui::theme::ft(13.)))
        });
        let srv_local_url_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder("http://192.168.1.100:8096")
                .monospace(true)
                .text_size(px(crate::ui::theme::ft(13.)))
        });
        let srv_remote_url_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder("https://jellyfin.example.com (optional)")
                .monospace(true)
                .text_size(px(crate::ui::theme::ft(13.)))
        });

        let sub1 = cx.subscribe(&pass_input, |this, _, ev: &TextInputEvent, cx| {
            if matches!(ev, TextInputEvent::Submit(_)) {
                this.submit_password_login(cx);
            }
        });
        let sub2 = cx.subscribe(&manual_pass_input, |this, _, ev: &TextInputEvent, cx| {
            if matches!(ev, TextInputEvent::Submit(_)) {
                this.submit_manual_login(cx);
            }
        });
        let sub3 = cx.subscribe(&srv_local_url_input, |this, _, ev: &TextInputEvent, cx| {
            if matches!(ev, TextInputEvent::Submit(_)) {
                let is_edit = this.mode == ProfileViewMode::EditServer;
                this.save_new_or_edited_server(is_edit, cx);
            }
        });
        let sub5 = cx.subscribe(&srv_remote_url_input, |this, _, ev: &TextInputEvent, cx| {
            if matches!(ev, TextInputEvent::Submit(_)) {
                let is_edit = this.mode == ProfileViewMode::EditServer;
                this.save_new_or_edited_server(is_edit, cx);
            }
        });
        let sub4 = cx.subscribe(&srv_name_input, |this, _, ev: &TextInputEvent, cx| {
            if matches!(ev, TextInputEvent::Submit(_)) {
                let is_edit = this.mode == ProfileViewMode::EditServer;
                this.save_new_or_edited_server(is_edit, cx);
            }
        });

        let state = app_state.read(cx);
        let requested_server = initial_server_url.as_deref().and_then(|req_url| {
            state
                .saved_servers
                .iter()
                .find(|s| s.matches_url(req_url))
                .cloned()
        });
        let target_server = requested_server
            .or_else(|| {
                state.active_session.as_ref().and_then(|sess| {
                    let norm = normalize_server_url(&sess.server_url);
                    state
                        .saved_servers
                        .iter()
                        .find(|s| s.matches_url(&norm))
                        .cloned()
                        .or_else(|| {
                            Some(JellyfinServer {
                                id: crate::backend::cache::server_endpoint_id(&norm),
                                name: sess
                                    .server_name
                                    .clone()
                                    .unwrap_or_else(|| "Jellyfin".into()),
                                url: norm,
                                local_url: sess.local_url.clone(),
                                remote_url: sess.remote_url.clone(),
                                last_connected: None,
                                last_user_id: Some(sess.user_id.clone()),
                                last_username: Some(sess.username.clone()),
                                ping_ms: state.server_ping_ms,
                                version: state.server_version.clone(),
                            })
                        })
                })
            })
            .or_else(|| state.saved_servers.first().cloned());

        let mode = if initial_tab_servers || target_server.is_none() {
            ProfileViewMode::Servers
        } else {
            ProfileViewMode::Profiles
        };

        let mut modal = Self {
            app_state,
            mode,
            target_server,
            public_users: Vec::new(),
            loading_users: false,
            selected_user: None,
            is_logging_in: false,
            error_msg: None,
            ping_states: HashMap::new(),
            delete_confirm_server_id: None,
            sign_out_armed: false,
            adding_to_unified: false,
            qc_code: None,
            qc_status: None,
            qc_epoch: 0,
            pass_input,
            manual_user_input,
            manual_pass_input,
            srv_name_input,
            srv_local_url_input,
            srv_remote_url_input,
            _subs: vec![sub1, sub2, sub3, sub4, sub5],
        };
        modal.ping_all_servers(cx);
        modal.fetch_public_users_for_target(cx);
        modal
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
            self.error_msg = Some("Could not read the saved server identity".into());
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
                        this.error_msg = Some(format!(
                            "Could not load profiles: {}",
                            crate::backend::jellyfin::user_facing_error(&e)
                        ));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn select_target_server(
        &mut self,
        srv: JellyfinServer,
        open_profiles: bool,
        cx: &mut Context<Self>,
    ) {
        if self.is_logging_in {
            return;
        }
        self.target_server = Some(srv);
        self.adding_to_unified = false;
        self.qc_epoch = self.qc_epoch.wrapping_add(1);
        self.selected_user = None;
        self.public_users.clear();
        self.error_msg = None;
        self.pass_input.update(cx, |i, cx| i.clear(cx));
        self.manual_pass_input.update(cx, |i, cx| i.clear(cx));
        if open_profiles {
            self.mode = ProfileViewMode::Profiles;
        }
        self.fetch_public_users_for_target(cx);
        cx.notify();
    }

    fn switch_to_server(&mut self, srv: JellyfinServer, cx: &mut Context<Self>) {
        if self.is_logging_in {
            return;
        }
        if let Some(mut sess) = self.app_state.read(cx).preferred_profile_for_server(&srv) {
            (sess.local_url, sess.remote_url) = srv.normalized_endpoints();
            self.app_state
                .update(cx, |s, cx| s.activate_session(sess, cx));
        } else {
            self.select_target_server(srv, true, cx);
        }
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
            self.error_msg = Some("Could not read the saved server identity".into());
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
            self.adding_to_unified = false;
            self.mode = ProfileViewMode::Servers;
            self.app_state
                .update(cx, |s, cx| s.add_unified_member_session(sess, cx));
        } else {
            self.app_state
                .update(cx, |s, cx| s.activate_session(sess, cx));
        }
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
            self.error_msg = Some("Could not read the saved server identity".into());
            cx.notify();
            return;
        };
        self.qc_epoch = self.qc_epoch.wrapping_add(1);
        let epoch = self.qc_epoch;
        let generation = self.app_state.read(cx).content_generation;
        self.mode = ProfileViewMode::QuickConnect;
        self.qc_code = None;
        self.qc_status = Some("Getting a code…".into());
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
                    this.qc_status = Some("Waiting for approval…".into());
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
                        Some("The Quick Connect code expired. Start again for a new one.".into());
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
            self.error_msg = Some("Enter username".into());
            cx.notify();
            return;
        }
        self.login_with_credentials(user, pass, cx);
    }

    fn save_new_or_edited_server(&mut self, is_edit: bool, cx: &mut Context<Self>) {
        if self.is_logging_in {
            return;
        }
        let raw_local = self.srv_local_url_input.read(cx).text().trim().to_string();
        let raw_remote = self.srv_remote_url_input.read(cx).text().trim().to_string();
        let name = self.srv_name_input.read(cx).text().trim().to_string();
        let (local_ep, remote_ep) =
            match crate::backend::normalizer::validate_dual_endpoints(&raw_local, &raw_remote) {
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
                self.error_msg = Some("Could not read the saved server identity".into());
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
                        if let Ok(saved_srv) = saved_res {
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
                            this.target_server = Some(saved_srv);
                            this.app_state.update(cx, |s,cx| s.saved_accounts_changed(cx));
                        } else {
                            this.error_msg = Some("Could not save this server. Check for duplicate addresses or a different server identity.".into());
                        }
                        this.mode = ProfileViewMode::Servers;
                        this.ping_all_servers(cx);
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
}

impl Render for ProfileSwitcherModal {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.app_state.read(cx);
        let active_session = state.active_session.clone();
        let saved_servers = state.saved_servers.clone();
        let saved_profiles = state.saved_profiles.clone();
        let has_session = active_session.is_some();

        let is_servers_view = matches!(
            self.mode,
            ProfileViewMode::Servers | ProfileViewMode::AddServer | ProfileViewMode::EditServer
        );

        let title = match self.mode {
            ProfileViewMode::Servers => "Saved Jellyfin Servers",
            ProfileViewMode::AddServer => "Add Jellyfin Server",
            ProfileViewMode::EditServer => "Edit Server",
            _ if self.adding_to_unified => "Choose a linked profile",
            _ => "Switch Profile",
        };
        let subtitle = match self.mode {
            ProfileViewMode::Servers => {
                "Local LAN prioritized first • Automatic HTTPS fallback"
            }
            ProfileViewMode::AddServer => "Add a local LAN address, remote HTTPS URL, or both",
            ProfileViewMode::EditServer => "Configure local LAN + remote HTTPS URLs or remove server",
            _ => "Select a saved profile or sign in to continue watching",
        };

        super::modal_backdrop("profile-modal-backdrop")
            .font_family(theme::interface_font())
            .items_center()
            .p(px(24.))
            .child(
                div()
                    .id("profile-modal-card")
                    .w(px(768.))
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
                    // UNIFIED HEADER (matches screenshots 1 & 3)
                    .child(
                        div()
                            .px(px(26.))
                            .py(px(22.))
                            .border_b_1()
                            .border_color(colors::border_faint())
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(14.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap(px(14.))
                                    .child(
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
                                            .child(icon(IconName::Server, 18., colors::emerald_light())),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.))
                                            .child(
                                                div()
                                                    .text_size(px(crate::ui::theme::ft(19.)))
                                                    .font_weight(gpui::FontWeight::BLACK)
                                                    .text_color(colors::text_primary())
                                                    .truncate()
                                                    .child(ellipsis(title)),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(crate::ui::theme::ft(12.)))
                                                    .text_color(colors::text_muted())
                                                    .truncate()
                                                    .child(ellipsis(subtitle)),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .gap(px(10.))
                                    .when(self.mode == ProfileViewMode::Servers, |r| {
                                        r.child(
                                            div()
                                                .id("pm-add-server-btn")
                                                .cursor(CursorStyle::PointingHand)
                                                .h(px(36.))
                                                .px(px(15.))
                                                .rounded(radii::pill())
                                                .bg(colors::accent())
                                                .hover(|s| s.bg(colors::accent_hover()))
                                                .flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .text_size(px(crate::ui::theme::ft(12.)))
                                                .font_weight(gpui::FontWeight::EXTRA_BOLD)
                                                .text_color(colors::on_accent())
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.srv_name_input.update(cx, |i, cx| i.clear(cx));
                                                    this.srv_local_url_input.update(cx, |i, cx| {
                                                        i.clear(cx);
                                                        i.focus(window);
                                                    });
                                                    this.srv_remote_url_input.update(cx, |i, cx| i.clear(cx));
                                                    this.error_msg = None;
                                                    this.mode = ProfileViewMode::AddServer;
                                                    cx.notify();
                                                }))
                                                .child(icon(IconName::Plus, 14., colors::on_accent()))
                                                .child("ADD SERVER"),
                                        )
                                    })
                                    .child(
                                        div()
                                            .id("pm-toggle-view-btn")
                                            .cursor(CursorStyle::PointingHand)
                                            .h(px(36.))
                                            .px(px(15.))
                                            .rounded(radii::pill())
                                            .bg(colors::pill_surface())
                                            .border_1()
                                            .border_color(colors::border_medium())
                                            .hover(|s| s.bg(colors::pill_hover()))
                                            .flex()
                                            .items_center()
                                            .text_size(px(crate::ui::theme::ft(12.)))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(colors::text_primary())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.error_msg = None;
                                                if this.is_logging_in { return; }
                                    this.adding_to_unified = false;
                                    this.mode = if is_servers_view {
                                                    ProfileViewMode::Profiles
                                                } else {
                                                    ProfileViewMode::Servers
                                                };
                                                cx.notify();
                                            }))
                                            .child(if is_servers_view {
                                                "View Profiles"
                                            } else {
                                                "Manage Servers"
                                            }),
                                    )
                                    .when(has_session, |r| {
                                        r.child(
                                            div()
                                                .id("pm-close-btn")
                                                .flex_shrink_0()
                                                .cursor(CursorStyle::PointingHand)
                                                .size(px(36.))
                                                .rounded(radii::pill())
                                                .bg(colors::pill_surface())
                                                .border_1()
                                                .border_color(colors::border_subtle())
                                                .hover(|s| s.bg(colors::pill_hover()))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.app_state.update(cx, |s, cx| {
                                                        s.active_modal = None;
                                                        cx.notify();
                                                    });
                                                }))
                                                .child(icon(IconName::X, 15., colors::text_secondary())),
                                        )
                                    }),
                            ),
                    )
                    // BODY
                    .child(
                        div()
                            .id("pm-body-scroll")
                            .flex_1()
                            .min_h(px(0.))
                            .overflow_y_scroll()
                            .child(match self.mode {
                                ProfileViewMode::Servers => self
                                    .render_servers_list(
                                        &saved_servers,
                                        &saved_profiles,
                                        active_session.as_ref(),
                                        cx,
                                    )
                                    .into_any_element(),
                                ProfileViewMode::AddServer => {
                                    self.render_server_form(false, cx).into_any_element()
                                }
                                ProfileViewMode::EditServer => {
                                    self.render_server_form(true, cx).into_any_element()
                                }
                                ProfileViewMode::Password => {
                                    self.render_password_view(cx).into_any_element()
                                }
                                ProfileViewMode::ManualLogin => {
                                    self.render_manual_login_view(cx).into_any_element()
                                }
                                ProfileViewMode::QuickConnect => {
                                    self.render_quick_connect_view(cx).into_any_element()
                                }
                                ProfileViewMode::Profiles => self
                                    .render_profiles_view(
                                        &saved_servers,
                                        &saved_profiles,
                                        active_session.as_ref(),
                                        cx,
                                    )
                                    .into_any_element(),
                            }),
                    )
                    // FOOTER (matches screenshots 1 & 3)
                    .child(
                        div()
                            .px(px(28.))
                            .py(px(18.))
                            .border_t_1()
                            .border_color(colors::border_faint())
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .id("pm-footer-settings")
                                    .cursor(CursorStyle::PointingHand)
                                    .h(px(38.))
                                    .px(px(16.))
                                    .rounded(radii::pill())
                                    .bg(colors::pill_surface())
                                    .border_1()
                                    .border_color(colors::border_subtle())
                                    .hover(|s| s.bg(colors::pill_hover()).border_color(colors::border_medium()))
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .text_size(px(crate::ui::theme::ft(12.)))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(colors::text_secondary())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.app_state.update(cx, |s, cx| {
                                            s.active_modal =
                                                Some(ActiveModal::Settings(SettingsTab::Preferences));
                                            cx.notify();
                                        });
                                    }))
                                    .child(icon(IconName::Settings, 14., colors::text_muted()))
                                    .child("Settings & Preferences"),
                            )
                            .when(has_session, |r| {
                                let armed = self.sign_out_armed;
                                r.child(
                                    div()
                                        .id("pm-footer-signout")
                                        .cursor(CursorStyle::PointingHand)
                                        .h(px(38.))
                                        .px(px(16.))
                                        .rounded(radii::pill())
                                        .bg(colors::red_tint())
                                        .border_1()
                                        .border_color(colors::red_border())
                                        .hover(|s| s.bg(colors::with_alpha(colors::red(), 0.19)))
                                        .flex()
                                        .items_center()
                                        .gap(px(8.))
                                        .text_size(px(crate::ui::theme::ft(12.)))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(colors::red_light())
                                        .when(armed, |b| b.bg(colors::with_alpha(colors::red(), 0.26)))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if this.sign_out_armed {
                                                this.sign_out_armed = false;
                                                this.app_state.update(cx, |s, cx| s.sign_out(cx));
                                                return;
                                            }
                                            // Signing out revokes the token and forgets the saved
                                            // profile, so ask for a second click.
                                            this.sign_out_armed = true;
                                            cx.notify();
                                            cx.spawn(async move |this: gpui::WeakEntity<Self>, cx| {
                                                cx.background_executor()
                                                    .timer(std::time::Duration::from_secs(4))
                                                    .await;
                                                let _ = this.update(cx, |this, cx| {
                                                    if this.sign_out_armed {
                                                        this.sign_out_armed = false;
                                                        cx.notify();
                                                    }
                                                });
                                            })
                                            .detach();
                                        }))
                                        .child(icon(IconName::LogOut, 14., colors::red_light()))
                                        .child(if armed {
                                            "Click again to sign out"
                                        } else {
                                            "Sign Out Current Profile"
                                        }),
                                )
                            }),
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
    fn render_servers_list(
        &self,
        servers: &[JellyfinServer],
        saved_profiles: &[JellyfinSession],
        active_session: Option<&JellyfinSession>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let unified = self.render_unified_card(servers, active_session, cx);
        let state_ref = self.app_state.read(cx);
        div()
            .p(px(24.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(unified)
            .when_some(self.error_msg.as_ref(), |col, err| {
                col.child(
                    div()
                        .px(px(12.))
                        .py(px(8.))
                        .rounded(radii::control())
                        .bg(colors::red_tint())
                        .border_1()
                        .border_color(colors::red_border())
                        .text_size(px(crate::ui::theme::ft(12.)))
                        .text_color(colors::red_light())
                        .child(err.clone()),
                )
            })
            .children(servers.iter().enumerate().map(|(idx, srv)| {
                let is_active = active_session
                    .map(|a| srv.matches_url(&a.server_url))
                    .unwrap_or(false);
                let ping = self.ping_states.get(&srv.id).cloned();
                let (local_ep, remote_ep) = srv.normalized_endpoints();
                let srv_profiles: Vec<_> = saved_profiles
                    .iter()
                    .filter(|p| srv.matches_url(&p.server_url))
                    .cloned()
                    .collect();
                let has_saved_prof = state_ref.preferred_profile_for_server(srv).is_some();

                let srv_select = srv.clone();
                let srv_edit = srv.clone();
                let srv_profiles_btn = srv.clone();
                let srv_key = srv.id.clone();

                div()
                    .id(SharedString::from(format!("srv-card-{}-{}", idx, srv.id)))
                    .p(px(18.))
                    .rounded(radii::modal())
                    .bg(colors::modal_wizard())
                    .border_1()
                    .border_color(if is_active {
                        colors::border_medium()
                    } else {
                        colors::border_subtle()
                    })
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(16.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(16.))
                            .child(
                                div()
                                    .size(px(46.))
                                    .rounded(radii::control())
                                    .bg(colors::pill_surface())
                                    .border_1()
                                    .border_color(colors::border_subtle())
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icon(IconName::Server, 20., colors::text_secondary())),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(5.))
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
                                                    .child(srv.name.clone()),
                                            )
                                            .when(is_active, |r| {
                                                r.child(
                                                    div()
                                                        .px(px(8.))
                                                        .py(px(2.))
                                                        .rounded(radii::pill())
                                                        .bg(colors::emerald_tint())
                                                        .border_1()
                                                        .border_color(colors::emerald_border())
                                                        .font_family(theme::FONT_MONO)
                                                        .text_size(px(crate::ui::theme::ft(10.)))
                                                        .font_weight(gpui::FontWeight::BOLD)
                                                        .text_color(colors::emerald_light())
                                                        .child("ACTIVE"),
                                                )
                                            })
                                            .child(match ping {
                                                Some(ServerPingState::Online { ms, version, is_local }) => div()
                                                    .px(px(8.))
                                                    .py(px(2.))
                                                    .rounded(radii::pill())
                                                    .bg(colors::emerald_tint())
                                                    .font_family(theme::FONT_MONO)
                                                    .text_size(px(crate::ui::theme::ft(11.)))
                                                    .text_color(colors::emerald_light())
                                                    .child(format!(
                                                        "• {}ms • {} • {}",
                                                        ms,
                                                        if is_local { "Local" } else { "Remote" },
                                                        version
                                                    ))
                                                    .into_any_element(),
                                                Some(ServerPingState::Offline) => div()
                                                    .px(px(8.))
                                                    .py(px(2.))
                                                    .rounded(radii::pill())
                                                    .bg(colors::red_tint())
                                                    .font_family(theme::FONT_MONO)
                                                    .text_size(px(crate::ui::theme::ft(11.)))
                                                    .text_color(colors::red_light())
                                                    .child("• OFFLINE")
                                                    .into_any_element(),
                                                _ => div()
                                                    .px(px(8.))
                                                    .py(px(2.))
                                                    .rounded(radii::pill())
                                                    .bg(colors::pill_surface())
                                                    .font_family(theme::FONT_MONO)
                                                    .text_size(px(crate::ui::theme::ft(11.)))
                                                    .text_color(colors::text_muted())
                                                    .child("CHECKING")
                                                    .into_any_element(),
                                            }),
                                    )
                                    .when_some(local_ep, |col, l| {
                                        col.child(
                                            div()
                                                .font_family(theme::FONT_MONO)
                                                .text_size(px(crate::ui::theme::ft(11.)))
                                                .text_color(colors::text_muted())
                                                .truncate()
                                                .child(ellipsis(format!("LAN   {}", l))),
                                        )
                                    })
                                    .when_some(remote_ep, |col, r| {
                                        col.child(
                                            div()
                                                .font_family(theme::FONT_MONO)
                                                .text_size(px(crate::ui::theme::ft(11.)))
                                                .text_color(colors::text_muted())
                                                .truncate()
                                                .child(ellipsis(format!("HTTPS {}", r))),
                                        )
                                    })
                                    .when(!srv_profiles.is_empty(), |col| {
                                        col.child(
                                            div()
                                                .pt(px(2.))
                                                .flex()
                                                .flex_wrap()
                                                .items_center()
                                                .gap(px(6.))
                                                .child(
                                                    div()
                                                        .font_family(theme::FONT_MONO)
                                                        .text_size(px(crate::ui::theme::ft(10.)))
                                                        .text_color(colors::text_subtle())
                                                        .child("PROFILES:"),
                                                )
                                                .children(srv_profiles.into_iter().map(|prof| {
                                                    let p_login = prof.clone();
                                                    let p_del_url = prof.server_url.clone();
                                                    let p_del_uid = prof.user_id.clone();
                                                    div()
                                                        .px(px(9.))
                                                        .py(px(3.))
                                                        .rounded(px(7.))
                                                        .bg(colors::pill_surface())
                                                        .border_1()
                                                        .border_color(colors::border_subtle())
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(6.))
                                                        .text_size(px(crate::ui::theme::ft(11.)))
                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                        .text_color(colors::text_primary())
                                                        .child(
                                                            div()
                                                                .id(SharedString::from(format!("sp-pick-{}-{}", srv_key, prof.user_id)))
                                                                .cursor(CursorStyle::PointingHand)
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    this.app_state.update(cx, |s, cx| {
                                                                        s.activate_session(p_login.clone(), cx);
                                                                    });
                                                                }))
                                                                .child(prof.username),
                                                        )
                                                        .child(
                                                            div()
                                                                .id(SharedString::from(format!("sp-del-{}-{}", srv_key, prof.user_id)))
                                                                .cursor(CursorStyle::PointingHand)
                                                                .text_color(colors::text_muted())
                                                                .hover(|s| s.text_color(colors::red_light()))
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    cx.stop_propagation();
                                                                    this.app_state.update(cx, |s, cx| {
                                                                        let is_cur = s
                                                                            .active_session
                                                                            .as_ref()
                                                                            .map(|a| {
                                                                                a.user_id == p_del_uid
                                                                                    && s.saved_servers.iter().any(|srv| srv.matches_url(&a.server_url) && srv.matches_url(&p_del_url))
                                                                            })
                                                                            .unwrap_or(false);
                                                                        if is_cur {
                                                                            s.sign_out(cx);
                                                                        } else {
                                                                            if s.cache.delete_profile(
                                                                                Some(&p_del_url),
                                                                                &p_del_uid,
                                                                            ).is_err() {
                                                                                s.show_toast("Could not remove profile",true,cx);
                                                                                return;
                                                                            }
                                                                            s.saved_accounts_changed(cx);
                                                                            cx.notify();
                                                                        }
                                                                    });
                                                                }))
                                                                .child("×"),
                                                        )
                                                })),
                                        )
                                    }),
                            ),
                    )
                    // Right buttons
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .when(!is_active, |r| {
                                let s_pick = srv_select.clone();
                                r.child(
                                    div()
                                        .id(SharedString::from(format!("srv-sel-{}-{}", idx, srv.id)))
                                        .cursor(CursorStyle::PointingHand)
                                        .h(px(36.))
                                        .px(px(16.))
                                        .rounded(radii::pill())
                                        .bg(colors::accent())
                                        .hover(|s| s.bg(colors::accent_hover()))
                                        .flex()
                                        .items_center()
                                        .text_size(px(crate::ui::theme::ft(12.)))
                                        .font_weight(gpui::FontWeight::EXTRA_BOLD)
                                        .text_color(colors::on_accent())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.switch_to_server(s_pick.clone(), cx);
                                        }))
                                        .child(if has_saved_prof { "Switch Server" } else { "Connect" }),
                                )
                            })
                            .child(
                                div()
                                    .id(SharedString::from(format!("srv-prof-{}-{}", idx, srv.id)))
                                    .cursor(CursorStyle::PointingHand)
                                    .h(px(36.))
                                    .px(px(16.))
                                    .rounded(radii::pill())
                                    .bg(colors::pill_surface())
                                    .border_1()
                                    .border_color(colors::border_medium())
                                    .hover(|s| s.bg(colors::pill_hover()))
                                    .flex()
                                    .items_center()
                                    .text_size(px(crate::ui::theme::ft(12.)))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(colors::text_primary())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.select_target_server(srv_profiles_btn.clone(), true, cx);
                                    }))
                                    .child(if is_active { "View Profiles" } else { "Profiles" }),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("srv-edit-{}-{}", idx, srv.id)))
                                    .cursor(CursorStyle::PointingHand)
                                    .size(px(36.))
                                    .rounded(radii::pill())
                                    .bg(colors::pill_surface())
                                    .border_1()
                                    .border_color(colors::border_subtle())
                                    .hover(|s| s.bg(colors::pill_hover()))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let (l, r) = srv_edit.normalized_endpoints();
                                        this.target_server = Some(srv_edit.clone());
                                        this.srv_name_input.update(cx, |i, cx| i.set_text(srv_edit.name.clone(), cx));
                                        this.srv_local_url_input.update(cx, |i, cx| {
                                            if let Some(lu) = l {
                                                i.set_text(lu, cx);
                                            } else {
                                                i.clear(cx);
                                            }
                                            i.focus(window);
                                        });
                                        this.srv_remote_url_input.update(cx, |i, cx| {
                                            if let Some(ru) = r {
                                                i.set_text(ru, cx);
                                            } else {
                                                i.clear(cx);
                                            }
                                        });
                                        this.error_msg = None;
                                        this.delete_confirm_server_id = None;
                                        this.mode = ProfileViewMode::EditServer;
                                        cx.notify();
                                    }))
                                    .child(icon(IconName::Edit3, 14., colors::text_secondary())),
                            ),
                    )
            }))
    }

    /// The Unified Library card: one switch to show every ticked server's libraries together,
    /// and the servers to include with how each is doing.
    fn render_unified_card(
        &self,
        servers: &[JellyfinServer],
        active_session: Option<&JellyfinSession>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let Some(active) = active_session else {
            return div().into_any_element();
        };
        let st = self.app_state.read(cx);
        let enabled = st.federation_settings.enabled;
        let status = st.federation_label();
        let primary_name = st.active_server_display_label();
        let can_combine = servers.len() > 1;
        struct Row {
            srv: JellyfinServer,
            is_primary: bool,
            included: bool,
            label: String,
            user: Option<String>,
            expired: bool,
            health: Option<(bool, Option<u64>, Option<String>)>,
        }
        let rows: Vec<Row> = servers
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

        let pill = |text: String, fg: gpui::Hsla, bg: gpui::Hsla| {
            div()
                .flex_shrink_0()
                .px(px(8.))
                .py(px(2.))
                .rounded(radii::pill())
                .bg(bg)
                .font_family(theme::FONT_MONO)
                .text_size(px(crate::ui::theme::ft(10.)))
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(fg)
                .child(text)
        };

        div()
            .id("pm-unified-card")
            .p(px(18.))
            .rounded(radii::modal())
            .bg(colors::modal_wizard())
            .border_1()
            .border_color(if enabled { colors::accent_border() } else { colors::border_subtle() })
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .child(
                        div()
                            .size(px(46.))
                            .flex_shrink_0()
                            .rounded(radii::control())
                            .bg(if enabled { colors::accent_tint() } else { colors::pill_surface() })
                            .border_1()
                            .border_color(if enabled { colors::accent_border() } else { colors::border_subtle() })
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(
                                IconName::Layers,
                                20.,
                                if enabled { colors::accent() } else { colors::text_secondary() },
                            )),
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
                                    .child(
                                        div()
                                            .text_size(px(crate::ui::theme::ft(16.)))
                                            .font_weight(gpui::FontWeight::BLACK)
                                            .text_color(colors::text_primary())
                                            .child("Unified Library (All Servers)"),
                                    )
                                    .when_some(status, |r, label| {
                                        r.child(pill(label, colors::emerald_light(), colors::emerald_tint()))
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(crate::ui::theme::ft(12.)))
                                    .text_color(colors::text_muted())
                                    .child("Choose one account per server for this profile. Clear a checkmark to unlink it. Switching profiles loads a separate library."),
                            ),
                    )
                    .child(
                        div()
                            .id("pm-unified-toggle")
                            .flex_shrink_0()
                            .cursor(CursorStyle::PointingHand)
                            .h(px(36.))
                            .px(px(16.))
                            .rounded(radii::pill())
                            .bg(if enabled { colors::accent() } else { colors::pill_surface() })
                            .border_1()
                            .border_color(if enabled { colors::accent() } else { colors::border_medium() })
                            .hover(move |s| {
                                s.bg(if enabled { colors::accent_hover() } else { colors::pill_hover() })
                            })
                            .flex()
                            .items_center()
                            .text_size(px(crate::ui::theme::ft(12.)))
                            .font_weight(gpui::FontWeight::EXTRA_BOLD)
                            .text_color(if enabled { colors::on_accent() } else { colors::text_primary() })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.app_state
                                    .update(cx, |s, cx| s.set_federation_enabled(!enabled, cx));
                                cx.notify();
                            }))
                            .child(if enabled { "On" } else { "Off" }),
                    ),
            )
            .when(!can_combine, |col| {
                col.child(
                    div()
                        .text_size(px(crate::ui::theme::ft(12.)))
                        .text_color(colors::text_muted())
                        .child("Add a second server with ADD SERVER to combine libraries."),
                )
            })
            .when(can_combine, |col| {
                col.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .children(rows.into_iter().map(|row| {
                            let Row { srv, is_primary, included, label, user, expired, health } = row;
                            let change = srv.clone();
                            let srv_click = srv.clone();
                            let clickable = !is_primary;
                            div()
                                .id(SharedString::from(format!("pm-unified-srv-{}", srv.id)))
                                .px(px(12.))
                                .py(px(9.))
                                .rounded(radii::control())
                                .bg(colors::pill_surface())
                                .border_1()
                                .border_color(colors::border_faint())
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .when(clickable, |r| {
                                    r.cursor(CursorStyle::PointingHand)
                                        .hover(|s| s.bg(colors::pill_hover()))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if this.is_logging_in {return;}
                                            if included {
                                                this.app_state.update(cx, |s, cx| {s.set_member_profile(&srv_click,None,cx);});
                                                cx.notify();
                                            } else {
                                                this.select_target_server(srv_click.clone(), true, cx);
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
                                        .text_size(px(crate::ui::theme::ft(13.)))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(colors::text_primary())
                                        .child(ellipsis(match user {
                                            Some(name) => format!("{label} · {name}"),
                                            None => label,
                                        })),
                                )
                                .when(is_primary, |r| r.child(pill("PRIMARY".into(), colors::emerald_light(), colors::emerald_tint())))
                                .when(!is_primary, |r| r.child(
                                    div().id(SharedString::from(format!("pm-choose-{}",srv.id)))
                                        .cursor(CursorStyle::PointingHand)
                                        .px(px(10.)).py(px(5.)).rounded(radii::pill())
                                        .bg(colors::pill_surface()).hover(|s|s.bg(colors::pill_hover()))
                                        .text_size(px(crate::ui::theme::ft(12.))).text_color(colors::text_primary())
                                        .on_click(cx.listener(move |this,_,_,cx|{
                                            cx.stop_propagation();
                                            if this.is_logging_in {return;}
                                            this.select_target_server(change.clone(),true,cx);
                                            this.adding_to_unified=true;
                                        }))
                                        .child(if expired {"Sign in again"} else if included {"Change profile"} else {"Choose profile"})
                                ))
                                .when_some(health.filter(|_| included && !expired), |r, (online, ms, err)| {
                                    r.child(if online {
                                        pill(
                                            ms.map(|m| format!("• {m}ms")).unwrap_or_else(|| "• ONLINE".into()),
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
                                                        .max_w(px(220.))
                                                        .text_size(px(crate::ui::theme::ft(11.)))
                                                        .text_color(colors::text_muted())
                                                        .child(ellipsis(e)),
                                                )
                                            })
                                            .child(pill("• OFFLINE".into(), colors::red_light(), colors::red_tint()))
                                            .into_any_element()
                                    })
                                })
                        })),
                )
                .child(
                    div()
                        .text_size(px(crate::ui::theme::ft(11.)))
                        .text_color(colors::text_subtle())
                        .child(format!(
                            "Home layout, preferences and the admin dashboard follow the signed-in server ({primary_name}). Pick which server's copy plays under Video Versions on a title's page."
                        )),
                )
            })
            .into_any_element()
    }

    fn render_profiles_view(
        &self,
        servers: &[JellyfinServer],
        saved_profiles: &[JellyfinSession],
        active_session: Option<&JellyfinSession>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let srv_url = self
            .target_server
            .as_ref()
            .map(|s| normalize_server_url(&s.url))
            .unwrap_or_default();
        let state_ref = self.app_state.read(cx);
        let srv_label = self
            .target_server
            .as_ref()
            .map(|s| state_ref.server_display_label(s))
            .unwrap_or_else(|| "Server".to_string());

        let unified_note = self.adding_to_unified.then(|| {
            format!(
                "Choose a saved profile or sign in to {srv_label}. You stay signed in to {}.",
                state_ref.active_server_display_label()
            )
        });

        div()
            .p(px(24.))
            .flex()
            .flex_col()
            .gap(px(16.))
            .when_some(unified_note, |col, note| {
                col.child(
                    div()
                        .px(px(12.))
                        .py(px(8.))
                        .rounded(radii::control())
                        .bg(colors::accent_tint())
                        .border_1()
                        .border_color(colors::accent_border())
                        .text_size(px(crate::ui::theme::ft(12.)))
                        .text_color(colors::text_primary())
                        .child(note),
                )
            })
            .when(self.adding_to_unified, |column| {
                let target = self.target_server.as_ref();
                column.child(
                    div().flex().flex_wrap().gap(px(8.)).children(
                        saved_profiles
                            .iter()
                            .filter(|p| {
                                target.is_some_and(|s| s.matches_url(&p.server_url))
                                    && !p.token.is_empty()
                            })
                            .map(|profile| {
                                let uid = profile.user_id.clone();
                                let expired = state_ref.federated_sessions.iter().any(|m| {
                                    m.auth_failed
                                        && m.session.user_id == uid
                                        && target.is_some_and(|s| s.id == m.tag.server_id)
                                });
                                div()
                                    .id(SharedString::from(format!("pm-link-{uid}")))
                                    .px(px(14.))
                                    .py(px(8.))
                                    .rounded(radii::pill())
                                    .bg(colors::pill_surface())
                                    .cursor(CursorStyle::PointingHand)
                                    .hover(|s| s.bg(colors::pill_hover()))
                                    .text_color(colors::text_primary())
                                    .text_size(px(crate::ui::theme::ft(13.)))
                                    .child(if expired {
                                        format!("Sign in again · {}", profile.username)
                                    } else {
                                        format!("Use {}", profile.username)
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if this.is_logging_in {
                                            return;
                                        }
                                        let Some(server) = this.target_server.clone() else {
                                            return;
                                        };
                                        if expired {
                                            let name = this
                                                .app_state
                                                .read(cx)
                                                .saved_profiles
                                                .iter()
                                                .find(|p| {
                                                    p.user_id == uid
                                                        && server.matches_url(&p.server_url)
                                                })
                                                .map(|p| p.username.clone())
                                                .unwrap_or_default();
                                            this.manual_user_input
                                                .update(cx, |i, cx| i.set_text(name, cx));
                                            this.manual_pass_input.update(cx, |i, cx| {
                                                i.clear(cx);
                                                i.focus(window);
                                            });
                                            this.mode = ProfileViewMode::ManualLogin;
                                        } else if this.app_state.update(cx, |s, cx| {
                                            s.set_member_profile(&server, Some(&uid), cx)
                                        }) {
                                            this.adding_to_unified = false;
                                            this.mode = ProfileViewMode::Servers;
                                        }
                                        cx.notify();
                                    }))
                            }),
                    ),
                )
            })
            // Quick Server switcher strip
            .when(!self.adding_to_unified && servers.len() > 1, |col| {
                col.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .children(servers.iter().enumerate().map(|(idx, s)| {
                            let active =
                                crate::backend::normalizer::server_urls_equal(&s.url, &srv_url);
                            let sc = s.clone();
                            let label = state_ref.server_display_label(s);
                            div()
                                .id(SharedString::from(format!("pstrip-{}-{}", idx, s.id)))
                                .cursor(CursorStyle::PointingHand)
                                .px(px(12.))
                                .py(px(5.))
                                .rounded(radii::pill())
                                .bg(if active {
                                    colors::accent()
                                } else {
                                    colors::pill_surface()
                                })
                                .border_1()
                                .border_color(if active {
                                    colors::accent()
                                } else {
                                    colors::border_subtle()
                                })
                                .text_size(px(crate::ui::theme::ft(12.)))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(if active {
                                    colors::on_accent()
                                } else {
                                    colors::text_secondary()
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.select_target_server(sc.clone(), false, cx);
                                }))
                                .child(label)
                        })),
                )
            })
            .when(!srv_url.is_empty(), |col| {
                col.child(
                    div()
                        .px(px(12.))
                        .py(px(7.))
                        .rounded(radii::control())
                        .bg(colors::ink_alpha(0.03))
                        .border_1()
                        .border_color(colors::border_faint())
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(10.))
                        .child(
                            div()
                                .text_size(px(crate::ui::theme::ft(12.)))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(colors::text_secondary())
                                .child(format!("Server: {}", srv_label)),
                        )
                        .child(
                            div()
                                .font_family(theme::FONT_MONO)
                                .text_size(px(crate::ui::theme::ft(11.)))
                                .text_color(colors::text_muted())
                                .truncate()
                                .child(ellipsis(srv_url.clone())),
                        ),
                )
            })
            .when_some(self.error_msg.as_ref(), |col, err| {
                col.child(
                    div()
                        .px(px(12.))
                        .py(px(8.))
                        .rounded(radii::control())
                        .bg(colors::red_tint())
                        .border_1()
                        .border_color(colors::red_border())
                        .text_size(px(crate::ui::theme::ft(12.)))
                        .text_color(colors::red_light())
                        .child(err.clone()),
                )
            })
            .when(self.loading_users && self.public_users.is_empty(), |col| {
                col.child(
                    div()
                        .py(px(24.))
                        .flex()
                        .justify_center()
                        .text_size(px(crate::ui::theme::ft(12.)))
                        .text_color(colors::text_muted())
                        .child("Loading server profiles..."),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_center()
                    .gap(px(20.))
                    .py(px(10.))
                    .children(self.public_users.iter().map(|u| {
                        let saved_match = saved_profiles.iter().find(|p| {
                            !self.adding_to_unified
                                && self
                                    .target_server
                                    .as_ref()
                                    .is_some_and(|s| s.matches_url(&p.server_url))
                                && p.user_id == u.id
                                && !p.token.is_empty()
                                && !(state_ref.session_auth_failed
                                    && active_session.is_some_and(|a| {
                                        a.user_id == p.user_id
                                            && self
                                                .target_server
                                                .as_ref()
                                                .is_some_and(|s| s.matches_url(&a.server_url))
                                    }))
                        });
                        let is_cur = active_session
                            .map(|a| {
                                self.target_server
                                    .as_ref()
                                    .is_some_and(|s| s.matches_url(&a.server_url))
                                    && a.user_id == u.id
                            })
                            .unwrap_or(false);
                        let av =
                            build_user_avatar_url(&srv_url, &u.id, u.primary_image_tag.as_deref())
                                .unwrap_or_default();
                        let init = u
                            .name
                            .chars()
                            .next()
                            .map(|c| c.to_uppercase().to_string())
                            .unwrap_or_else(|| "U".into());
                        let u_clone = u.clone();
                        let saved_opt = saved_match.cloned();

                        div()
                            .id(SharedString::from(format!("pm-prof-{}-{}", srv_url, u.id)))
                            .cursor(CursorStyle::PointingHand)
                            .w(px(110.))
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(8.))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if let Some(sess) = saved_opt.clone() {
                                    this.app_state
                                        .update(cx, |s, cx| s.activate_session(sess, cx));
                                } else if u_clone.has_password.unwrap_or(true) {
                                    this.selected_user = Some(u_clone.clone());
                                    this.error_msg = None;
                                    this.pass_input.update(cx, |i, cx| {
                                        i.clear(cx);
                                        i.focus(window);
                                    });
                                    this.mode = ProfileViewMode::Password;
                                    cx.notify();
                                } else {
                                    this.login_with_credentials(
                                        u_clone.name.clone(),
                                        String::new(),
                                        cx,
                                    );
                                }
                            }))
                            .child({
                                let prof_img_id: SharedString =
                                    format!("pm-av-{}-{}", srv_url, u.id).into();
                                div()
                                    .relative()
                                    .size(px(80.))
                                    .child(
                                        div()
                                            .size(px(80.))
                                            .rounded(radii::pill())
                                            .bg(colors::modal_wizard())
                                            .border_2()
                                            .border_color(if is_cur {
                                                colors::emerald_light()
                                            } else {
                                                colors::border_subtle()
                                            })
                                            .hover(|s| s.border_color(colors::accent()))
                                            .overflow_hidden()
                                            .child(
                                                circle_avatar_img(prof_img_id, av).with_fallback(
                                                    move || {
                                                        div()
                                                            .size_full()
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .text_size(px(crate::ui::theme::ft(
                                                                26.,
                                                            )))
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
                                                if is_cur {
                                                    IconName::Check
                                                } else if saved_match.is_some() {
                                                    IconName::KeyRound
                                                } else {
                                                    IconName::Lock
                                                },
                                                12.,
                                                if is_cur || saved_match.is_some() {
                                                    colors::emerald_light()
                                                } else {
                                                    colors::text_secondary()
                                                },
                                            )),
                                    )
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
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .id("pm-open-manual")
                            .cursor(CursorStyle::PointingHand)
                            .px(px(14.))
                            .py(px(7.))
                            .rounded(radii::pill())
                            .bg(colors::pill_surface())
                            .border_1()
                            .border_color(colors::border_subtle())
                            .hover(|s| s.bg(colors::pill_hover()))
                            .text_size(px(crate::ui::theme::ft(12.)))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(colors::text_secondary())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.error_msg = None;
                                this.mode = ProfileViewMode::ManualLogin;
                                this.manual_user_input.update(cx, |i, cx| {
                                    i.clear(cx);
                                    i.focus(window);
                                });
                                cx.notify();
                            }))
                            .child("Sign in with username & password"),
                    )
                    .child(
                        div()
                            .id("pm-open-quick-connect")
                            .cursor(CursorStyle::PointingHand)
                            .px(px(14.))
                            .py(px(7.))
                            .rounded(radii::pill())
                            .bg(colors::pill_surface())
                            .border_1()
                            .border_color(colors::border_subtle())
                            .hover(|s| s.bg(colors::pill_hover()))
                            .text_size(px(crate::ui::theme::ft(12.)))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(colors::text_secondary())
                            .on_click(cx.listener(|this, _, _, cx| this.start_quick_connect(cx)))
                            .child("Sign in with Quick Connect"),
                    ),
            )
    }

    fn render_quick_connect_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let srv_label = self
            .target_server
            .as_ref()
            .map(|s| self.app_state.read(cx).server_display_label(s))
            .unwrap_or_else(|| "this server".to_string());
        div()
            .p(px(28.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(14.))
            .child(
                div()
                    .text_size(px(crate::ui::theme::ft(13.)))
                    .text_color(colors::text_secondary())
                    .child(format!("Quick Connect to {srv_label}")),
            )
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
                        .text_size(px(crate::ui::theme::ft(34.)))
                        .font_weight(gpui::FontWeight::BLACK)
                        .text_color(colors::text_primary())
                        .child(code),
                )
                .child(
                    div()
                        .max_w(px(460.))
                        .text_size(px(crate::ui::theme::ft(12.)))
                        .text_color(colors::text_muted())
                        .child("On a phone, browser or TV already signed in to this server as you, open your profile's Quick Connect page and enter this code. No password is sent from this device."),
                )
            })
            .when_some(self.qc_status.clone(), |col, status| {
                col.child(
                    div()
                        .text_size(px(crate::ui::theme::ft(12.)))
                        .text_color(colors::text_subtle())
                        .child(status),
                )
            })
            .when_some(self.error_msg.as_ref(), |col, err| {
                col.child(
                    div()
                        .text_size(px(crate::ui::theme::ft(12.)))
                        .text_color(colors::red_light())
                        .child(err.clone()),
                )
            })
            .child(
                div()
                    .flex()
                    .gap(px(10.))
                    .child(
                        div()
                            .id("pm-qc-back")
                            .cursor(CursorStyle::PointingHand)
                            .h(px(38.))
                            .px(px(16.))
                            .rounded(radii::pill())
                            .bg(colors::pill_surface())
                            .border_1()
                            .border_color(colors::border_subtle())
                            .flex()
                            .items_center()
                            .text_size(px(crate::ui::theme::ft(12.)))
                            .text_color(colors::text_secondary())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.qc_epoch = this.qc_epoch.wrapping_add(1);
                                this.qc_code = None;
                                this.qc_status = None;
                                this.error_msg = None;
                                this.mode = ProfileViewMode::Profiles;
                                cx.notify();
                            }))
                            .child("Back"),
                    )
                    .when(self.qc_code.is_none() && self.qc_status.is_none(), |r| {
                        r.child(
                            div()
                                .id("pm-qc-retry")
                                .cursor(CursorStyle::PointingHand)
                                .h(px(38.))
                                .px(px(22.))
                                .rounded(radii::pill())
                                .bg(colors::accent())
                                .hover(|s| s.bg(colors::accent_hover()))
                                .flex()
                                .items_center()
                                .text_size(px(crate::ui::theme::ft(12.)))
                                .font_weight(gpui::FontWeight::EXTRA_BOLD)
                                .text_color(colors::on_accent())
                                .on_click(cx.listener(|this, _, _, cx| this.start_quick_connect(cx)))
                                .child("Get a New Code"),
                        )
                    }),
            )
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
        let init = u
            .name
            .chars()
            .next()
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| "U".into());

        div()
            .p(px(28.))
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
                        circle_avatar_img(SharedString::from(format!("pm-pw-{}", u.id)), av)
                            .with_fallback(move || {
                                div()
                                    .size_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(crate::ui::theme::ft(26.)))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(colors::text_primary())
                                    .child(init.clone())
                                    .into_any_element()
                            }),
                    ),
            )
            .child(
                div()
                    .text_size(px(crate::ui::theme::ft(18.)))
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(colors::text_primary())
                    .child(u.name.clone()),
            )
            .when_some(self.error_msg.as_ref(), |col, err| {
                col.child(
                    div()
                        .text_size(px(crate::ui::theme::ft(12.)))
                        .text_color(colors::red_light())
                        .child(err.clone()),
                )
            })
            .when(
                {
                    let r_norm = normalize_server_url(self.srv_remote_url_input.read(cx).text().trim());
                    let l_norm = normalize_server_url(self.srv_local_url_input.read(cx).text().trim());
                    (!r_norm.is_empty()
                        && r_norm.to_ascii_lowercase().starts_with("http://")
                        && !crate::backend::normalizer::is_probable_local_url(&r_norm))
                        || (!l_norm.is_empty()
                            && l_norm.to_ascii_lowercase().starts_with("http://")
                            && !crate::backend::normalizer::is_probable_local_url(&l_norm))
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
                            .child("Remote URL uses unencrypted HTTP — HTTPS (e.g. Cloudflare Tunnel) is recommended."),
                    )
                },
            )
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
                    .child(div().flex_1().h_full().flex().items_center().child(self.pass_input.clone())),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .id("pm-pw-back")
                            .cursor(CursorStyle::PointingHand)
                            .h(px(38.))
                            .px(px(16.))
                            .rounded(radii::pill())
                            .bg(colors::pill_surface())
                            .border_1()
                            .border_color(colors::border_subtle())
                            .flex()
                            .items_center()
                            .text_size(px(crate::ui::theme::ft(12.)))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(colors::text_secondary())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.mode = ProfileViewMode::Profiles;
                                this.error_msg = None;
                                cx.notify();
                            }))
                            .child("Back"),
                    )
                    .child(
                        div()
                            .id("pm-pw-submit")
                            .cursor(CursorStyle::PointingHand)
                            .h(px(38.))
                            .px(px(24.))
                            .rounded(radii::pill())
                            .bg(colors::accent())
                            .hover(|s| s.bg(colors::accent_hover()))
                            .flex()
                            .items_center()
                            .text_size(px(crate::ui::theme::ft(13.)))
                            .font_weight(gpui::FontWeight::EXTRA_BOLD)
                            .text_color(colors::on_accent())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.submit_password_login(cx);
                            }))
                            .child(if self.is_logging_in { "Signing in..." } else { "Sign In" }),
                    ),
            )
            .into_any_element()
    }

    fn render_manual_login_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .p(px(28.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .when_some(self.error_msg.as_ref(), |col, err| {
                col.child(
                    div()
                        .text_size(px(crate::ui::theme::ft(12.)))
                        .text_color(colors::red_light())
                        .child(err.clone()),
                )
            })
            .when(
                {
                    let r_norm = normalize_server_url(self.srv_remote_url_input.read(cx).text().trim());
                    let l_norm = normalize_server_url(self.srv_local_url_input.read(cx).text().trim());
                    (!r_norm.is_empty()
                        && r_norm.to_ascii_lowercase().starts_with("http://")
                        && !crate::backend::normalizer::is_probable_local_url(&r_norm))
                        || (!l_norm.is_empty()
                            && l_norm.to_ascii_lowercase().starts_with("http://")
                            && !crate::backend::normalizer::is_probable_local_url(&l_norm))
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
                            .child("Remote URL uses unencrypted HTTP — HTTPS (e.g. Cloudflare Tunnel) is recommended."),
                    )
                },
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
                    .child(icon(IconName::User, 14., colors::text_muted()))
                    .child(div().flex_1().h_full().flex().items_center().child(self.manual_user_input.clone())),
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
                    .child(div().flex_1().h_full().flex().items_center().child(self.manual_pass_input.clone())),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(10.))
                    .child(
                        div()
                            .id("pm-man-back")
                            .cursor(CursorStyle::PointingHand)
                            .h(px(38.))
                            .px(px(16.))
                            .rounded(radii::pill())
                            .bg(colors::pill_surface())
                            .border_1()
                            .border_color(colors::border_subtle())
                            .flex()
                            .items_center()
                            .text_size(px(crate::ui::theme::ft(12.)))
                            .text_color(colors::text_secondary())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.error_msg = None;
                                this.manual_pass_input.update(cx, |i, cx| i.clear(cx));
                                this.mode = ProfileViewMode::Profiles;
                                cx.notify();
                            }))
                            .child("Back"),
                    )
                    .child(
                        div()
                            .id("pm-man-go")
                            .cursor(CursorStyle::PointingHand)
                            .h(px(38.))
                            .px(px(22.))
                            .rounded(radii::pill())
                            .bg(colors::accent())
                            .hover(|s| s.bg(colors::accent_hover()))
                            .flex()
                            .items_center()
                            .text_size(px(crate::ui::theme::ft(12.)))
                            .font_weight(gpui::FontWeight::EXTRA_BOLD)
                            .text_color(colors::on_accent())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.submit_manual_login(cx);
                            }))
                            .child(if self.is_logging_in { "Signing in..." } else { "Sign In" }),
                    ),
            )
    }

    fn render_server_form(&self, is_edit: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let srv_id = self.target_server.as_ref().map(|s| s.id.clone());
        let confirming_del = srv_id.as_ref().is_some() && self.delete_confirm_server_id == srv_id;

        div()
            .p(px(28.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .when_some(self.error_msg.as_ref(), |col, err| {
                col.child(
                    div()
                        .text_size(px(crate::ui::theme::ft(12.)))
                        .text_color(colors::red_light())
                        .child(err.clone()),
                )
            })
            .when(
                {
                    let r_norm = normalize_server_url(self.srv_remote_url_input.read(cx).text().trim());
                    let l_norm = normalize_server_url(self.srv_local_url_input.read(cx).text().trim());
                    (!r_norm.is_empty()
                        && r_norm.to_ascii_lowercase().starts_with("http://")
                        && !crate::backend::normalizer::is_probable_local_url(&r_norm))
                        || (!l_norm.is_empty()
                            && l_norm.to_ascii_lowercase().starts_with("http://")
                            && !crate::backend::normalizer::is_probable_local_url(&l_norm))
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
                            .child("Remote URL uses unencrypted HTTP — HTTPS (e.g. Cloudflare Tunnel) is recommended."),
                    )
                },
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .child(
                        div()
                            .font_family(theme::FONT_MONO)
                            .text_size(px(crate::ui::theme::ft(10.)))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(colors::text_muted())
                            .child("SERVER NAME / ALIAS"),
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
                            .child(div().flex_1().h_full().flex().items_center().child(self.srv_name_input.clone())),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .child(
                        div()
                            .font_family(theme::FONT_MONO)
                            .text_size(px(crate::ui::theme::ft(10.)))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(colors::text_muted())
                            .child("LOCAL URL (LAN — PRIORITIZED FIRST)"),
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
                            .child(div().flex_1().h_full().flex().items_center().child(self.srv_local_url_input.clone())),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .child(
                        div()
                            .font_family(theme::FONT_MONO)
                            .text_size(px(crate::ui::theme::ft(10.)))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(colors::text_muted())
                            .child("REMOTE HTTPS URL (FALLBACK OVER INTERNET)"),
                    )
                    .child(
                        div()
                            .h(px(42.))
                            .px(px(14.))
                            .rounded(radii::control())
                            .bg(colors::modal_wizard())
                            .border_1()
                            .border_color(colors::border_subtle())
                            .flex()
                            .items_center()
                            .child(div().flex_1().h_full().flex().items_center().child(self.srv_remote_url_input.clone())),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .when(is_edit, |d| {
                                if confirming_del {
                                    d.child(
                                        div()
                                            .id("pm-confirm-del-srv")
                                            .cursor(CursorStyle::PointingHand)
                                            .h(px(36.))
                                            .px(px(14.))
                                            .rounded(radii::pill())
                                            .bg(colors::red())
                                            .flex()
                                            .items_center()
                                            .text_size(px(crate::ui::theme::ft(12.)))
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(colors::white())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if let Some(s) = this.target_server.clone() {
                                                    this.app_state.update(cx, |st, cx| {
                                                        if st.cache.remove_server(&s.id).is_err() {st.show_toast("Could not remove server",true,cx);return;}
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
                                                            st.saved_accounts_changed(cx);
                                                        }
                                                        cx.notify();
                                                    });
                                                    this.delete_confirm_server_id = None;
                                                    this.target_server = this
                                                        .app_state
                                                        .read(cx)
                                                        .saved_servers
                                                        .first()
                                                        .cloned();
                                                    this.mode = ProfileViewMode::Servers;
                                                    this.ping_all_servers(cx);
                                                    cx.notify();
                                                }
                                            }))
                                            .child("Confirm Remove"),
                                    )
                                } else {
                                    d.child(
                                        div()
                                            .id("pm-del-srv")
                                            .cursor(CursorStyle::PointingHand)
                                            .h(px(36.))
                                            .px(px(14.))
                                            .rounded(radii::pill())
                                            .bg(colors::red_tint())
                                            .border_1()
                                            .border_color(colors::red_border())
                                            .flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .text_size(px(crate::ui::theme::ft(12.)))
                                            .text_color(colors::red_light())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.delete_confirm_server_id =
                                                    this.target_server.as_ref().map(|s| s.id.clone());
                                                cx.notify();
                                            }))
                                            .child(icon(IconName::Trash2, 13., colors::red_light()))
                                            .child("Remove Server"),
                                    )
                                }
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .id("pm-srv-cancel")
                                    .cursor(CursorStyle::PointingHand)
                                    .h(px(38.))
                                    .px(px(16.))
                                    .rounded(radii::pill())
                                    .bg(colors::pill_surface())
                                    .border_1()
                                    .border_color(colors::border_subtle())
                                    .flex()
                                    .items_center()
                                    .text_size(px(crate::ui::theme::ft(12.)))
                                    .text_color(colors::text_secondary())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.error_msg = None;
                                        this.mode = ProfileViewMode::Servers;
                                        cx.notify();
                                    }))
                                    .child("Cancel"),
                            )
                            .child(
                                div()
                                    .id("pm-srv-save")
                                    .cursor(CursorStyle::PointingHand)
                                    .h(px(38.))
                                    .px(px(22.))
                                    .rounded(radii::pill())
                                    .bg(colors::accent())
                                    .hover(|s| s.bg(colors::accent_hover()))
                                    .flex()
                                    .items_center()
                                    .text_size(px(crate::ui::theme::ft(12.)))
                                    .font_weight(gpui::FontWeight::EXTRA_BOLD)
                                    .text_color(colors::on_accent())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.save_new_or_edited_server(is_edit, cx);
                                    }))
                                    .child(if self.is_logging_in { "Testing..." } else { "Save Server" }),
                            ),
                    ),
            )
    }
}
