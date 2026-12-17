use gpui::{
    Animation, AnimationExt, App, AppContext, Bounds, Context, CursorStyle, Element, ElementId,
    Entity, GlobalElementId, InspectorElementId, IntoElement, LayoutId, MouseButton, Pixels,
    SharedString, Style, Subscription, Window, div, linear_color_stop, linear_gradient,
    prelude::*, px,
};
use crate::ui::widgets::ellipsis_text::ellipsis;
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::backend::{
    app_updater::{self, AppUpdateApplyResult, AppUpdateInfo, GITHUB_RELEASES_URL},
    models::{
        ColorSchemeMode, CustomThemeSpec, FontScaleMode, HERO_HEIGHT_PCT_DEFAULT,
        HERO_HEIGHT_PCT_MAX, HERO_HEIGHT_PCT_MIN, HomeSectionKind, InterfaceFontMode,
        JellyfinServer, JellyfinSession, PlaybackEngineMode, UiScaleMode, built_in_theme_presets,
        format_hex_rgb, parse_hex_rgb,
    },
    mpv_runner::{
        self, DetectedSystemPlayer, InbuiltLibMpvStatus, MpvInstallSource, MpvLocalStatus,
        MpvReleaseInfo,
    },
    normalizer::{is_probable_local_url, normalize_server_url},
};
use crate::ui::app_state::{CrustyFinState, SettingsTab, ViewCategory, classify_library};
use crate::ui::icons::{IconName, app_logo, icon};
use crate::ui::theme::{self, DisplayMetrics, colors, hover_pill_layer, lerp_hsla, radii};
use crate::ui::transitions;
use crate::ui::widgets::text_input::{TextInput, TextInputEvent};

const AUDIO_LANGS: &[(&str, &str)] = &[
    ("original", "Original (Native)"),
    ("eng", "English"),
    ("jpn", "Japanese"),
    ("fre", "French"),
    ("spa", "Spanish"),
    ("ger", "German"),
    ("kor", "Korean"),
    ("chi", "Chinese"),
    ("hin", "Hindi"),
    ("mal", "Malayalam"),
    ("tam", "Tamil"),
    ("rus", "Russian"),
];

const SUB_LANGS: &[(&str, &str)] = &[
    ("eng", "English"),
    ("jpn", "Japanese"),
    ("fre", "French"),
    ("spa", "Spanish"),
    ("ger", "German"),
    ("kor", "Korean"),
    ("chi", "Chinese"),
    ("ara", "Arabic"),
    ("rus", "Russian"),
];

#[derive(Debug, Clone)]
enum SettingsPingState {
    Checking,
    Online { ms: u64, is_local: bool },
    Offline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ThemeSlider {
    Contrast,
    GlassOpacity,
    HomeHeroHeight,
    DetailsHeroHeight,
}

const CURATED_ACCENT_SWATCHES: &[(&str, u32)] = &[
    ("White", 0xFFFFFF),
    ("Indigo", 0x6E7BF2),
    ("Ocean", 0x38BDF8),
    ("Emerald", 0x34D399),
    ("Ember", 0xFB923C),
    ("Obsidian", 0xA855F7),
    ("Rose", 0xF43F5E),
    ("Gold", 0xFBBF24),
];

const CURATED_TINT_SWATCHES: &[(&str, u32)] = &[
    ("Neutral", 0x17171A),
    ("Slate", 0x131B26),
    ("Forest", 0x121D18),
    ("Amber", 0x1E1713),
    ("Plum", 0x1A1523),
    ("Wine", 0x1D1418),
];

pub struct SettingsModal {
    app_state: Entity<CrustyFinState>,
    tab: SettingsTab,
    saved_flash: bool,
    conn_local_url: Entity<TextInput>,
    conn_remote_url: Entity<TextInput>,
    conn_user: Entity<TextInput>,
    conn_pass: Entity<TextInput>,
    is_connecting: bool,
    connect_error: Option<String>,
    ping_states: HashMap<String, SettingsPingState>,
    mpv_status: MpvLocalStatus,
    mpv_latest: Option<MpvReleaseInfo>,
    mpv_checking: bool,
    mpv_installing: bool,
    mpv_msg: Option<(String, bool)>,
    libmpv_status: InbuiltLibMpvStatus,
    libmpv_latest: Option<MpvReleaseInfo>,
    libmpv_checking: bool,
    libmpv_installing: bool,
    libmpv_msg: Option<(String, bool)>,
    system_players: Vec<DetectedSystemPlayer>,
    custom_player_input: Entity<TextInput>,
    app_update: Option<AppUpdateInfo>,
    app_checking: bool,
    app_installing: bool,
    app_msg: Option<(String, bool)>,
    dragging_slider: Option<ThemeSlider>,
    contrast_slider_bounds: Rc<Cell<Bounds<Pixels>>>,
    glass_slider_bounds: Rc<Cell<Bounds<Pixels>>>,
    home_hero_slider_bounds: Rc<Cell<Bounds<Pixels>>>,
    details_hero_slider_bounds: Rc<Cell<Bounds<Pixels>>>,
    theme_creator_open: bool,
    editing_custom_theme_id: Option<String>,
    custom_theme_name_input: Entity<TextInput>,
    custom_theme_accent_input: Entity<TextInput>,
    custom_theme_tint_input: Entity<TextInput>,
    custom_accent_rgb: u32,
    custom_tint_rgb: u32,
    _subs: Vec<Subscription>,
}

impl SettingsModal {
    pub fn new(app_state: Entity<CrustyFinState>, tab: SettingsTab, cx: &mut Context<Self>) -> Self {
        let conn_local_url = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder("http://192.168.1.100:8096 (Local LAN — tried first)")
                .monospace(true)
        });
        let conn_remote_url = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder("https://jellyfin.example.com (Remote HTTPS — fallback)")
                .monospace(true)
        });
        let conn_user = cx.new(|cx| TextInput::new(cx).with_placeholder("Username"));
        let conn_pass = cx.new(|cx| TextInput::new(cx).with_placeholder("Password").password(true));

        let sub_local = cx.subscribe(&conn_local_url, |this, _, ev: &TextInputEvent, cx| {
            if matches!(ev, TextInputEvent::Submit(_)) {
                this.connect_server(cx);
            }
        });
        let sub_remote = cx.subscribe(&conn_remote_url, |this, _, ev: &TextInputEvent, cx| {
            if matches!(ev, TextInputEvent::Submit(_)) {
                this.connect_server(cx);
            }
        });
        let sub_user = cx.subscribe(&conn_user, |this, _, ev: &TextInputEvent, cx| {
            if matches!(ev, TextInputEvent::Submit(_)) {
                this.connect_server(cx);
            }
        });
        let sub_pass = cx.subscribe(&conn_pass, |this, _, ev: &TextInputEvent, cx| {
            if matches!(ev, TextInputEvent::Submit(_)) {
                this.connect_server(cx);
            }
        });

        let custom_saved = app_state
            .read(cx)
            .mpv_settings
            .custom_player_path
            .clone();
        let custom_player_input = cx.new(|cx| {
            let mut inp = TextInput::new(cx)
                .with_placeholder("Path to custom player binary (e.g. C:\\Program Files\\VideoLAN\\VLC\\vlc.exe)")
                .monospace(true);
            if !custom_saved.is_empty() {
                inp = inp.with_initial_value(custom_saved);
            }
            inp
        });
        let sub_custom_player = cx.subscribe(&custom_player_input, |this, _, ev: &TextInputEvent, cx| {
            if matches!(ev, TextInputEvent::Submit(_)) {
                this.save_custom_player_path(cx);
            }
        });

        let custom_accent_rgb: u32 = 0x38BDF8;
        let custom_tint_rgb: u32 = 0x131B26;
        let custom_theme_name_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder("Theme name (e.g. Midnight Sky)")
                .with_initial_value("Custom Theme")
        });
        let custom_theme_accent_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder("#38BDF8")
                .with_initial_value(format_hex_rgb(custom_accent_rgb))
                .monospace(true)
        });
        let custom_theme_tint_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder("#131B26")
                .with_initial_value(format_hex_rgb(custom_tint_rgb))
                .monospace(true)
        });
        let sub_theme_name = cx.subscribe(&custom_theme_name_input, |this, _, ev: &TextInputEvent, cx| {
            if matches!(ev, TextInputEvent::Submit(_)) {
                this.save_custom_theme_from_creator(cx);
            }
        });
        let sub_theme_accent = cx.subscribe(&custom_theme_accent_input, |this, _, ev: &TextInputEvent, cx| {
            match ev {
                TextInputEvent::Change(txt) => {
                    if let Some(rgb) = parse_hex_rgb(txt) {
                        this.custom_accent_rgb = rgb;
                        cx.notify();
                    }
                }
                TextInputEvent::Submit(_) => {
                    this.save_custom_theme_from_creator(cx);
                }
            }
        });
        let sub_theme_tint = cx.subscribe(&custom_theme_tint_input, |this, _, ev: &TextInputEvent, cx| {
            match ev {
                TextInputEvent::Change(txt) => {
                    if let Some(rgb) = parse_hex_rgb(txt) {
                        this.custom_tint_rgb = rgb;
                        cx.notify();
                    }
                }
                TextInputEvent::Submit(_) => {
                    this.save_custom_theme_from_creator(cx);
                }
            }
        });

        let mpv_status = mpv_runner::detect_mpv_status();
        let libmpv_status = mpv_runner::detect_libmpv_status();
        let system_players = mpv_runner::detect_system_players();
        let mut this = Self {
            app_state,
            tab,
            saved_flash: false,
            conn_local_url,
            conn_remote_url,
            conn_user,
            conn_pass,
            is_connecting: false,
            connect_error: None,
            ping_states: HashMap::new(),
            mpv_status,
            mpv_latest: None,
            mpv_checking: false,
            mpv_installing: false,
            mpv_msg: None,
            libmpv_status,
            libmpv_latest: None,
            libmpv_checking: false,
            libmpv_installing: false,
            libmpv_msg: None,
            system_players,
            custom_player_input,
            app_update: None,
            app_checking: false,
            app_installing: false,
            app_msg: None,
            dragging_slider: None,
            contrast_slider_bounds: Rc::new(Cell::new(Bounds::default())),
            glass_slider_bounds: Rc::new(Cell::new(Bounds::default())),
            home_hero_slider_bounds: Rc::new(Cell::new(Bounds::default())),
            details_hero_slider_bounds: Rc::new(Cell::new(Bounds::default())),
            theme_creator_open: false,
            editing_custom_theme_id: None,
            custom_theme_name_input,
            custom_theme_accent_input,
            custom_theme_tint_input,
            custom_accent_rgb,
            custom_tint_rgb,
            _subs: vec![
                sub_local,
                sub_remote,
                sub_user,
                sub_pass,
                sub_custom_player,
                sub_theme_name,
                sub_theme_accent,
                sub_theme_tint,
            ],
        };
        if tab == SettingsTab::Servers {
            this.ping_all_servers(cx);
        } else if tab == SettingsTab::Engine {
            this.refresh_engine_and_app_checks(cx);
        }
        this
    }

    fn ping_all_servers(&mut self, cx: &mut Context<Self>) {
        let servers = self.app_state.read(cx).saved_servers.clone();
        let jf = self.app_state.read(cx).jellyfin.clone();
        for srv in servers {
            let Ok(expected) = self.app_state.read(cx).cache.jellyfin_id(&srv) else {
                continue;
            };
            let sid = srv.id.clone();
            let (local_ep, remote_ep) = srv.normalized_endpoints();
            self.ping_states
                .insert(sid.clone(), SettingsPingState::Checking);
            let jf_c = jf.clone();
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
                            this.ping_states.insert(
                                sid,
                                SettingsPingState::Online {
                                    ms: ep.ping_ms,
                                    is_local: ep.is_local,
                                },
                            );
                            this.app_state.update(cx, |st, _| {
                                let _ = st.cache.update_server_ping(
                                    &ep.url,
                                    ep.ping_ms,
                                    &ep.info.version,
                                );
                                st.persist_from_cache();
                            });
                        }
                        Err(_) => {
                            this.ping_states.insert(sid, SettingsPingState::Offline);
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    fn switch_to_server(&mut self, srv: JellyfinServer, cx: &mut Context<Self>) {
        if self.is_connecting {
            return;
        }
        let saved_profile = self.app_state.read(cx).preferred_profile_for_server(&srv);
        if let Some(mut sess) = saved_profile {
            (sess.local_url, sess.remote_url) = srv.normalized_endpoints();
            self.app_state
                .update(cx, |s, cx| s.activate_session(sess, cx));
        } else {
            self.app_state.update(cx, |s, cx| {
                s.open_profile_switcher(false, Some(srv.url.clone()), cx);
            });
        }
    }

    fn flash_saved(&mut self, cx: &mut Context<Self>) {
        self.saved_flash = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let _ = this.update(cx, |this, cx| {
                this.saved_flash = false;
                cx.notify();
            });
        })
        .detach();
    }

    fn connect_server(&mut self, cx: &mut Context<Self>) {
        if self.is_connecting {
            return;
        }
        let raw_local = self.conn_local_url.read(cx).text().trim().to_string();
        let raw_remote = self.conn_remote_url.read(cx).text().trim().to_string();
        let user = self.conn_user.read(cx).text().trim().to_string();
        let pass = self.conn_pass.read(cx).text().to_string();
        self.conn_pass.update(cx, |i, cx| i.clear(cx));
        if user.is_empty() {
            self.connect_error = Some("Enter username and at least one server URL".into());
            cx.notify();
            return;
        }
        let (local_ep, remote_ep) =
            match crate::backend::normalizer::validate_dual_endpoints(&raw_local, &raw_remote) {
                Ok(eps) => eps,
                Err(msg) => {
                    self.connect_error = Some(msg);
                    cx.notify();
                    return;
                }
            };

        let jf = self.app_state.read(cx).jellyfin.clone();
        let cache = self.app_state.read(cx).cache.clone();
        let generation = self.app_state.read(cx).content_generation;
        self.is_connecting = true;
        self.connect_error = None;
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
                let mut auth = jf.authenticate(&ep.url, &user, &pass).await?;
                auth.bind_server(&ep.info.id)?;
                anyhow::Ok(JellyfinSession {
                    server_url: ep.url,
                    user_id: auth.user.id,
                    username: auth.user.name,
                    token: auth.access_token,
                    server_name: Some(ep.info.server_name),
                    server_id: auth.server_id.or(Some(ep.info.id)),
                    primary_image_tag: auth.user.primary_image_tag,
                    local_url: local_ep,
                    remote_url: remote_ep,
                })
            })
            .await;

            let _ = this.update(cx, |this, cx| {
                this.is_connecting = false;
                if this.app_state.read(cx).content_generation != generation {
                    return;
                }
                match res {
                    Ok(sess) => {
                        this.app_state
                            .update(cx, |s, cx| s.activate_session(sess, cx));
                    }
                    Err(e) => {
                        this.connect_error = Some(crate::backend::jellyfin::user_facing_error(&e));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn refresh_engine_and_app_checks(&mut self, cx: &mut Context<Self>) {
        self.mpv_status = mpv_runner::detect_mpv_status();
        self.libmpv_status = mpv_runner::detect_libmpv_status();
        self.system_players = mpv_runner::detect_system_players();
        if self.mpv_latest.is_none() && !self.mpv_checking {
            self.check_mpv_update(cx);
        }
        if self.libmpv_latest.is_none() && !self.libmpv_checking {
            self.check_libmpv_update(cx);
        }
        if self.app_update.is_none() && !self.app_checking {
            self.check_app_update(cx);
        }
        cx.notify();
    }

    fn rescan_system_players(&mut self, cx: &mut Context<Self>) {
        self.system_players = mpv_runner::detect_system_players();
        cx.notify();
    }

    fn save_custom_player_path(&mut self, cx: &mut Context<Self>) {
        let raw = self.custom_player_input.read(cx).text().trim().to_string();
        let cleaned = raw.trim_matches('"').trim_matches('\'').to_string();
        if cleaned.is_empty() {
            self.app_state.update(cx, |s, cx| {
                s.show_toast("Enter an executable path before saving custom player", true, cx);
            });
            return;
        }
        if !std::path::Path::new(&cleaned).is_file() {
            self.app_state.update(cx, |s, cx| {
                s.show_toast(
                    format!("Custom player executable not found: {}", cleaned),
                    true,
                    cx,
                );
            });
            return;
        }
        self.app_state.update(cx, |s, cx| {
            s.mpv_settings.custom_player_path = cleaned;
            s.mpv_settings.external_player_id = "custom".to_string();
            if let Err(err) = s.cache.set_mpv_settings(&s.mpv_settings) {
                s.show_toast(format!("Failed saving custom player setting: {err:#}"), true, cx);
                return;
            }
            cx.notify();
        });
        self.flash_saved(cx);
    }

    /// Where libmpv comes from the system's packages (Linux), say so instead of checking for or
    /// downloading a release, which doesn't exist there. Returns whether it did.
    fn show_libmpv_package_hint(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(hint) = mpv_runner::libmpv_package_hint() else {
            return false;
        };
        self.libmpv_status = mpv_runner::detect_libmpv_status();
        self.libmpv_msg = Some(if self.libmpv_status.available {
            (
                "Uses your system's libmpv. Your package manager keeps it up to date.".into(),
                false,
            )
        } else {
            (hint.into(), true)
        });
        cx.notify();
        true
    }

    fn check_libmpv_update(&mut self, cx: &mut Context<Self>) {
        if self.libmpv_checking || self.show_libmpv_package_hint(cx) {
            return;
        }
        self.libmpv_status = mpv_runner::detect_libmpv_status();
        self.libmpv_checking = true;
        self.libmpv_msg = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let res = crate::tokio_rt::run_tokio(async move {
                mpv_runner::check_latest_libmpv_release().await
            })
            .await;

            let _ = this.update(cx, |this, cx| {
                this.libmpv_checking = false;
                this.libmpv_status = mpv_runner::detect_libmpv_status();
                match res {
                    Ok(rel) => {
                        let msg = if !this.libmpv_status.available {
                            format!("Ready to install inbuilt libmpv {}", rel.tag_name)
                        } else if this
                            .libmpv_status
                            .version
                            .as_deref()
                            .map(|v| crate::backend::app_updater::is_newer_semver(&rel.tag_name, v))
                            .unwrap_or(false)
                        {
                            format!("Inbuilt engine update available: {}", rel.tag_name)
                        } else {
                            format!("Inbuilt libmpv ready ({})", rel.tag_name)
                        };
                        this.libmpv_latest = Some(rel);
                        this.libmpv_msg = Some((msg, false));
                    }
                    Err(e) => {
                        this.libmpv_msg = Some((crate::backend::jellyfin::user_facing_error(&e), true));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn install_or_update_libmpv(&mut self, cx: &mut Context<Self>) {
        if self.libmpv_installing || self.show_libmpv_package_hint(cx) {
            return;
        }
        self.libmpv_installing = true;
        self.libmpv_msg = Some(("Downloading & installing inbuilt libmpv engine...".into(), false));
        let cached = self.libmpv_latest.clone();
        cx.notify();

        cx.spawn(async move |this, cx| {
            let res = crate::tokio_rt::run_tokio(async move {
                let rel = match cached {
                    Some(r) => r,
                    None => mpv_runner::check_latest_libmpv_release().await?,
                };
                let status = mpv_runner::install_or_update_libmpv(&rel).await?;
                anyhow::Ok((rel, status))
            })
            .await;

            let _ = this.update(cx, |this, cx| {
                this.libmpv_installing = false;
                match res {
                    Ok((rel, status)) => {
                        this.libmpv_status = status;
                        this.libmpv_latest = Some(rel.clone());
                        this.libmpv_msg = Some((
                            format!("Inbuilt libmpv {} installed cleanly", rel.tag_name),
                            false,
                        ));
                        this.flash_saved(cx);
                    }
                    Err(e) => {
                        this.libmpv_status = mpv_runner::detect_libmpv_status();
                        this.libmpv_msg = Some((crate::backend::jellyfin::user_facing_error(&e), true));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn check_mpv_update(&mut self, cx: &mut Context<Self>) {
        if self.mpv_checking {
            return;
        }
        self.mpv_status = mpv_runner::detect_mpv_status();
        self.mpv_checking = true;
        self.mpv_msg = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let res = crate::tokio_rt::run_tokio(async move {
                mpv_runner::check_latest_mpv_release().await
            })
            .await;

            let _ = this.update(cx, |this, cx| {
                this.mpv_checking = false;
                this.mpv_status = mpv_runner::detect_mpv_status();
                match res {
                    Ok(rel) => {
                        let has_upd = mpv_runner::mpv_update_available(&this.mpv_status, &rel);
                        let msg = if this.mpv_status.path.is_none() {
                            format!("Ready to install MPV {}", rel.tag_name)
                        } else if has_upd {
                            format!("Update available: MPV {}", rel.tag_name)
                        } else {
                            format!("MPV is up to date ({})", rel.tag_name)
                        };
                        this.mpv_latest = Some(rel);
                        this.mpv_msg = Some((msg, false));
                    }
                    Err(e) => {
                        this.mpv_msg = Some((crate::backend::jellyfin::user_facing_error(&e), true));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn install_or_update_mpv(&mut self, cx: &mut Context<Self>) {
        if self.mpv_installing {
            return;
        }
        self.mpv_installing = true;
        self.mpv_msg = Some(("Downloading & installing official MPV...".into(), false));
        let cached_release = self.mpv_latest.clone();
        cx.notify();

        cx.spawn(async move |this, cx| {
            let res = crate::tokio_rt::run_tokio(async move {
                let rel = match cached_release {
                    Some(r) => r,
                    None => mpv_runner::check_latest_mpv_release().await?,
                };
                let status = mpv_runner::install_or_update_mpv(&rel).await?;
                anyhow::Ok((rel, status))
            })
            .await;

            let _ = this.update(cx, |this, cx| {
                this.mpv_installing = false;
                match res {
                    Ok((rel, status)) => {
                        this.mpv_status = status;
                        this.mpv_latest = Some(rel.clone());
                        this.mpv_msg = Some((
                            format!("Installed MPV {} cleanly", rel.tag_name),
                            false,
                        ));
                        this.flash_saved(cx);
                    }
                    Err(e) => {
                        this.mpv_status = mpv_runner::detect_mpv_status();
                        this.mpv_msg = Some((crate::backend::jellyfin::user_facing_error(&e), true));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn check_app_update(&mut self, cx: &mut Context<Self>) {
        if self.app_checking {
            return;
        }
        self.app_checking = true;
        self.app_msg = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let res = crate::tokio_rt::run_tokio(async move {
                app_updater::check_for_app_update().await
            })
            .await;

            let _ = this.update(cx, |this, cx| {
                this.app_checking = false;
                match res {
                    Ok(info) => {
                        this.app_update = Some(info);
                    }
                    Err(e) => {
                        this.app_msg = Some((crate::backend::jellyfin::user_facing_error(&e), true));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn install_app_update(&mut self, cx: &mut Context<Self>) {
        if self.app_installing {
            return;
        }
        let Some(info) = self.app_update.clone() else {
            self.check_app_update(cx);
            return;
        };
        const CONFIRM_PROMPT: &str = "Click Install Update again to download, replace app & restart CrustyFin";
        if self.app_msg.as_ref().map(|(m, _)| m.as_str()) != Some(CONFIRM_PROMPT) {
            self.app_msg = Some((CONFIRM_PROMPT.into(), false));
            cx.notify();
            return;
        }
        self.app_installing = true;
        self.app_msg = Some(("Downloading release update from GitHub...".into(), false));
        cx.notify();

        cx.spawn(async move |this, cx| {
            let res = crate::tokio_rt::run_tokio(async move {
                app_updater::download_and_install_app_update(&info).await
            })
            .await;

            let mut should_quit = false;
            let _ = this.update(cx, |this, cx| {
                this.app_installing = false;
                match res {
                    Ok(AppUpdateApplyResult::Restarting) => {
                        this.app_msg = Some(("Update installed — restarting CrustyFin...".into(), false));
                        should_quit = true;
                    }
                    Ok(AppUpdateApplyResult::Revealed(path)) => {
                        this.app_msg = Some((
                            format!("Downloaded update to {} (close & launch new build)", path.display()),
                            false,
                        ));
                    }
                    Err(e) => {
                        this.app_msg = Some((crate::backend::jellyfin::user_facing_error(&e), true));
                    }
                }
                cx.notify();
            });
            if should_quit {
                let _ = cx.update(|cx| cx.quit());
            }
        })
        .detach();
    }

    fn update_slider_from_x(&mut self, slider: ThemeSlider, mouse_x: Pixels, cx: &mut Context<Self>) {
        let (bounds, min_pct, max_pct) = match slider {
            ThemeSlider::Contrast => (self.contrast_slider_bounds.get(), 50.0_f32, 125.0_f32),
            ThemeSlider::GlassOpacity => (self.glass_slider_bounds.get(), 35.0_f32, 100.0_f32),
            ThemeSlider::HomeHeroHeight => (
                self.home_hero_slider_bounds.get(),
                HERO_HEIGHT_PCT_MIN as f32,
                HERO_HEIGHT_PCT_MAX as f32,
            ),
            ThemeSlider::DetailsHeroHeight => (
                self.details_hero_slider_bounds.get(),
                HERO_HEIGHT_PCT_MIN as f32,
                HERO_HEIGHT_PCT_MAX as f32,
            ),
        };
        let w: f32 = bounds.size.width.into();
        if w <= 4.0 {
            return;
        }
        let left: f32 = bounds.origin.x.into();
        let mx: f32 = mouse_x.into();
        let frac = ((mx - left) / w).clamp(0.0, 1.0);
        let next_val = (min_pct + frac * (max_pct - min_pct)).round() as u8;
        let current = match slider {
            ThemeSlider::Contrast => self.app_state.read(cx).theme_prefs.contrast_pct,
            ThemeSlider::GlassOpacity => self.app_state.read(cx).theme_prefs.glass_opacity_pct,
            ThemeSlider::HomeHeroHeight => {
                self.app_state.read(cx).home_prefs.normalized().home_hero_height_pct
            }
            ThemeSlider::DetailsHeroHeight => {
                self.app_state.read(cx).home_prefs.normalized().details_hero_height_pct
            }
        };
        if next_val != current {
            self.app_state.update(cx, |s, cx| match slider {
                ThemeSlider::Contrast => s.set_theme_contrast(next_val, cx),
                ThemeSlider::GlassOpacity => s.set_theme_glass_opacity(next_val, cx),
                ThemeSlider::HomeHeroHeight => s.set_home_hero_height_pct(next_val, cx),
                ThemeSlider::DetailsHeroHeight => s.set_details_hero_height_pct(next_val, cx),
            });
        }
    }

    fn open_theme_creator(
        &mut self,
        name: String,
        accent_rgb: u32,
        tint_rgb: u32,
        editing_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.theme_creator_open = true;
        self.editing_custom_theme_id = editing_id;
        self.custom_accent_rgb = accent_rgb;
        self.custom_tint_rgb = tint_rgb;
        self.custom_theme_name_input
            .update(cx, |inp, cx| inp.set_text(name, cx));
        self.custom_theme_accent_input
            .update(cx, |inp, cx| inp.set_text(format_hex_rgb(accent_rgb), cx));
        self.custom_theme_tint_input
            .update(cx, |inp, cx| inp.set_text(format_hex_rgb(tint_rgb), cx));
        self.custom_theme_name_input.read(cx).focus(window);
        cx.notify();
    }

    fn save_custom_theme_from_creator(&mut self, cx: &mut Context<Self>) {
        let raw_name = self.custom_theme_name_input.read(cx).text().trim().to_string();
        let name = if raw_name.is_empty() {
            "Custom Theme".to_string()
        } else {
            raw_name
        };
        let accent_rgb = parse_hex_rgb(self.custom_theme_accent_input.read(cx).text())
            .unwrap_or(self.custom_accent_rgb);
        let tint_rgb = parse_hex_rgb(self.custom_theme_tint_input.read(cx).text())
            .unwrap_or(self.custom_tint_rgb);
        self.custom_accent_rgb = accent_rgb;
        self.custom_tint_rgb = tint_rgb;

        let id = self.editing_custom_theme_id.take().unwrap_or_else(|| {
            let ms = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(1);
            format!("custom-{}", ms)
        });
        let spec = CustomThemeSpec {
            id,
            name,
            accent_rgb,
            tint_rgb,
            tint_strength: 38,
        };
        self.app_state.update(cx, |s, cx| {
            s.save_custom_theme(spec, true, cx);
        });
        self.theme_creator_open = false;
        self.flash_saved(cx);
        cx.notify();
    }

    #[allow(clippy::too_many_arguments)]
    fn render_hero_height_slider_row(
        &self,
        id_prefix: &'static str,
        title: &'static str,
        subtitle: &'static str,
        pct: u8,
        slider_kind: ThemeSlider,
        bounds_slot: Rc<Cell<Bounds<Pixels>>>,
        metrics: &DisplayMetrics,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (lo, hi) = (HERO_HEIGHT_PCT_MIN, HERO_HEIGHT_PCT_MAX);
        let frac = (pct.clamp(lo, hi) - lo) as f32 / (hi - lo) as f32;
        let reset_id = SharedString::from(format!("{id_prefix}-reset"));
        let slider_id = SharedString::from(format!("{id_prefix}-slider"));
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(metrics.s(14.)))
            .child(
                div()
                    .flex_1()
                    .min_w(px(metrics.s(220.)))
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(metrics.s(8.)))
                            .child(
                                div()
                                    .text_size(px(metrics.t(13.)))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(colors::text_primary())
                                    .child(title),
                            )
                            .when(pct != HERO_HEIGHT_PCT_DEFAULT, |r| {
                                r.child(
                                    div()
                                        .id(reset_id)
                                        .cursor(CursorStyle::PointingHand)
                                        .size(px(metrics.s(20.)))
                                        .rounded(radii::pill())
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .hover(|s| s.bg(colors::pill_hover()))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.app_state.update(cx, |s, cx| match slider_kind {
                                                ThemeSlider::HomeHeroHeight => {
                                                    s.set_home_hero_height_pct(HERO_HEIGHT_PCT_DEFAULT, cx)
                                                }
                                                ThemeSlider::DetailsHeroHeight => {
                                                    s.set_details_hero_height_pct(HERO_HEIGHT_PCT_DEFAULT, cx)
                                                }
                                                _ => {}
                                            });
                                            this.flash_saved(cx);
                                        }))
                                        .child(icon(IconName::RotateCcw, metrics.s(11.), colors::text_muted())),
                                )
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(metrics.t(11.)))
                            .text_color(colors::text_subtle())
                            .child(subtitle),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(metrics.s(10.)))
                    .child(
                        div()
                            .w(px(metrics.s(46.)))
                            .py(px(metrics.s(4.)))
                            .rounded(px(metrics.s(6.)))
                            .bg(colors::surface())
                            .border_1()
                            .border_color(colors::border_subtle())
                            .flex()
                            .items_center()
                            .justify_center()
                            .font_family(theme::FONT_MONO)
                            .text_size(px(metrics.t(11.)))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(colors::text_primary())
                            .child(format!("{}%", pct)),
                    )
                    .child(
                        div()
                            .id(slider_id)
                            .cursor(CursorStyle::PointingHand)
                            .relative()
                            .w(px(metrics.s(156.)))
                            .h(px(metrics.s(26.)))
                            .flex()
                            .items_center()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.dragging_slider = Some(slider_kind);
                                    this.update_slider_from_x(slider_kind, ev.position.x, cx);
                                }),
                            )
                            .child(SliderBoundsTracker { slot: bounds_slot })
                            .child(
                                div()
                                    .w_full()
                                    .h(px(metrics.s(5.)))
                                    .rounded(radii::pill())
                                    .bg(colors::pill_surface())
                                    .border_1()
                                    .border_color(colors::border_faint())
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .h_full()
                                            .w(gpui::relative(frac))
                                            .bg(colors::accent()),
                                    ),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .flex()
                                    .items_center()
                                    .child(div().w(gpui::relative(frac)).h(px(1.)))
                                    .child(
                                        div()
                                            .ml(px(-metrics.s(14.) * frac))
                                            .size(px(metrics.s(14.)))
                                            .rounded(radii::pill())
                                            .bg(colors::surface())
                                            .border_2()
                                            .border_color(colors::accent())
                                            .shadow_sm(),
                                    ),
                            ),
                    ),
            )
    }

    fn render_appearance_section(
        &self,
        ui_scale: f32,
        metrics: &DisplayMetrics,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let state = self.app_state.read(cx);
        let prefs = state.theme_prefs.clone();
        let sys_light = state.system_is_light;
        let effective_light = theme::is_light_mode();

        struct ThemeCardItem {
            id: String,
            name: String,
            tag: Option<&'static str>,
            light_a: gpui::Hsla,
            light_b: gpui::Hsla,
            dark_a: gpui::Hsla,
            dark_b: gpui::Hsla,
            clone_accent: u32,
            clone_tint: u32,
            is_custom: bool,
        }

        let mut cards: Vec<ThemeCardItem> = built_in_theme_presets()
            .iter()
            .map(|p| ThemeCardItem {
                id: p.id.to_string(),
                name: p.name.to_string(),
                tag: None,
                light_a: gpui::rgb(0xFFFFFF).into(),
                light_b: gpui::rgb(if p.is_monochrome_default {
                    0xD4D7DF
                } else {
                    p.swatch_light_rgb
                })
                .into(),
                dark_a: gpui::rgb(if p.is_monochrome_default {
                    0x30323C
                } else {
                    p.dark_accent_rgb
                })
                .into(),
                dark_b: gpui::rgb(if p.is_monochrome_default {
                    0x101014
                } else {
                    p.dark_surface_rgb
                })
                .into(),
                clone_accent: if p.is_monochrome_default {
                    0xFFFFFF
                } else {
                    p.dark_accent_rgb
                },
                clone_tint: p.dark_surface_rgb,
                is_custom: false,
            })
            .collect();

        for custom in &prefs.custom_themes {
            let acc: gpui::Hsla = gpui::rgb(custom.accent_rgb).into();
            cards.push(ThemeCardItem {
                id: custom.id.clone(),
                name: custom.name.clone(),
                tag: Some("Custom"),
                light_a: gpui::rgb(0xFFFFFF).into(),
                light_b: colors::with_alpha(acc, 0.72),
                dark_a: acc,
                dark_b: gpui::rgb(custom.tint_rgb).into(),
                clone_accent: custom.accent_rgb,
                clone_tint: custom.tint_rgb,
                is_custom: true,
            });
        }

        let contrast_frac = ((prefs.contrast_pct as f32 - 50.0) / 75.0).clamp(0.0, 1.0);
        let glass_frac = ((prefs.glass_opacity_pct as f32 - 35.0) / 65.0).clamp(0.0, 1.0);
        let creator_accent: gpui::Hsla = gpui::rgb(self.custom_accent_rgb).into();
        let creator_tint: gpui::Hsla = gpui::rgb(self.custom_tint_rgb).into();
        let creator_open = self.theme_creator_open;
        let create_btn_t = transitions::is_hover_animated("st-theme-create-btn");

        div()
            .flex()
            .flex_col()
            .gap(px(metrics.s(18.)))
            // A. Color Scheme (System / Light / Dark visual wireframe cards)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(metrics.s(10.)))
                    .child(
                        div()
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
                                            .text_size(px(metrics.t(12.)))
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(colors::text_muted())
                                            .child("COLOR SCHEME"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(metrics.t(11.)))
                                            .text_color(colors::text_subtle())
                                            .child("Follow your OS appearance automatically or lock Light / Dark mode"),
                                    ),
                            )
                            .when(prefs.color_scheme == ColorSchemeMode::System, |r| {
                                r.child(
                                    div()
                                        .px(px(metrics.s(8.)))
                                        .py(px(metrics.s(3.)))
                                        .rounded(radii::pill())
                                        .bg(colors::pill_surface())
                                        .border_1()
                                        .border_color(colors::border_subtle())
                                        .font_family(theme::FONT_MONO)
                                        .text_size(px(metrics.t(10.)))
                                        .text_color(colors::text_secondary())
                                        .child(if sys_light {
                                            "OS: LIGHT"
                                        } else {
                                            "OS: DARK"
                                        }),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(metrics.s(10.)))
                            .children(ColorSchemeMode::all().into_iter().map(|mode| {
                                let active = prefs.color_scheme == mode;
                                let scheme_key = match mode {
                                    ColorSchemeMode::System => "system",
                                    ColorSchemeMode::Light => "light",
                                    ColorSchemeMode::Dark => "dark",
                                };
                                let dot_col = colors::accent();
                                let light_acc: gpui::Hsla = if dot_col.l > 0.85 {
                                    gpui::rgb(0x111215).into()
                                } else {
                                    dot_col
                                };
                                let dark_acc: gpui::Hsla = if dot_col.l < 0.18 {
                                    gpui::rgb(0xFFFFFF).into()
                                } else {
                                    dot_col
                                };
                                let crusty_mini = |light: bool| {
                                    let bg_col = gpui::rgb(if light { 0xF4F4F6 } else { 0x0D0D0F });
                                    let hero_top = gpui::rgb(if light { 0xE2E5ED } else { 0x1D1E26 });
                                    let pill_bg = gpui::rgb(if light { 0xFFFFFF } else { 0x1A1B22 });
                                    let pill_bd = gpui::rgb(if light { 0xD6DAE4 } else { 0x2C2E3A });
                                    let bar_hi = gpui::rgb(if light { 0x1A1C22 } else { 0xECEEF4 });
                                    let bar_lo = gpui::rgb(if light { 0x9CA3B2 } else { 0x525666 });
                                    let card_bg = gpui::rgb(if light { 0xE5E7EF } else { 0x181920 });
                                    let acc = if light { light_acc } else { dark_acc };

                                    div()
                                        .size_full()
                                        .bg(bg_col)
                                        .flex()
                                        .flex_col()
                                        .justify_between()
                                        .child(
                                            // Hero backdrop band + overlaid top pill nav & hero meta
                                            div()
                                                .flex_1()
                                                .bg(linear_gradient(
                                                    180.0,
                                                    linear_color_stop(hero_top, 0.0),
                                                    linear_color_stop(bg_col, 1.0),
                                                ))
                                                .p(px(metrics.s(5.)))
                                                .flex()
                                                .flex_col()
                                                .justify_between()
                                                // Top nav bar row
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .gap(px(metrics.s(3.)))
                                                                .child(div().w(px(metrics.s(14.))).h(px(metrics.s(6.))).rounded(radii::pill()).bg(acc))
                                                                .child(div().w(px(metrics.s(12.))).h(px(metrics.s(6.))).rounded(radii::pill()).bg(pill_bg).border_1().border_color(pill_bd))
                                                                .child(div().w(px(metrics.s(12.))).h(px(metrics.s(6.))).rounded(radii::pill()).bg(pill_bg).border_1().border_color(pill_bd)),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .gap(px(metrics.s(2.5)))
                                                                .child(div().w(px(metrics.s(14.))).h(px(metrics.s(6.))).rounded(radii::pill()).bg(pill_bg).border_1().border_color(pill_bd))
                                                                .child(div().size(px(metrics.s(6.))).rounded(radii::pill()).bg(pill_bg).border_1().border_color(pill_bd)),
                                                        ),
                                                )
                                                // Hero title + Play CTA + carousel dots
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_end()
                                                        .justify_between()
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .flex_col()
                                                                .gap(px(metrics.s(3.)))
                                                                .child(div().h(px(metrics.s(4.5))).w(px(metrics.s(38.))).rounded(radii::pill()).bg(bar_hi))
                                                                .child(div().h(px(metrics.s(2.5))).w(px(metrics.s(52.))).rounded(radii::pill()).bg(bar_lo))
                                                                .child(
                                                                    div()
                                                                        .flex()
                                                                        .items_center()
                                                                        .gap(px(metrics.s(3.)))
                                                                        .child(div().w(px(metrics.s(16.))).h(px(metrics.s(6.))).rounded(radii::pill()).bg(acc))
                                                                        .child(div().w(px(metrics.s(14.))).h(px(metrics.s(6.))).rounded(radii::pill()).bg(pill_bg).border_1().border_color(pill_bd)),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .gap(px(metrics.s(2.)))
                                                                .child(div().w(px(metrics.s(8.))).h(px(metrics.s(2.5))).rounded(radii::pill()).bg(acc))
                                                                .child(div().size(px(metrics.s(2.5))).rounded(radii::pill()).bg(bar_lo)),
                                                        ),
                                                ),
                                        )
                                        // Bottom poster cards shelf
                                        .child(
                                            div()
                                                .px(px(metrics.s(5.)))
                                                .pb(px(metrics.s(4.)))
                                                .flex()
                                                .items_center()
                                                .gap(px(metrics.s(4.)))
                                                .child(div().flex_1().h(px(metrics.s(13.))).rounded(px(metrics.s(3.))).bg(card_bg).border_1().border_color(pill_bd))
                                                .child(div().flex_1().h(px(metrics.s(13.))).rounded(px(metrics.s(3.))).bg(card_bg).border_1().border_color(pill_bd))
                                                .child(div().flex_1().h(px(metrics.s(13.))).rounded(px(metrics.s(3.))).bg(card_bg).border_1().border_color(pill_bd))
                                                .child(div().flex_1().h(px(metrics.s(13.))).rounded(px(metrics.s(3.))).bg(card_bg).border_1().border_color(pill_bd)),
                                        )
                                };

                                div()
                                    .id(SharedString::from(format!("st-scheme-{}", scheme_key)))
                                    .flex_1()
                                    .cursor(CursorStyle::PointingHand)
                                    .p(px(metrics.s(10.)))
                                    .rounded(radii::control())
                                    .bg(if active {
                                        colors::accent_tint()
                                    } else {
                                        colors::modal_wizard()
                                    })
                                    .border_2()
                                    .border_color(if active {
                                        colors::accent()
                                    } else {
                                        colors::border_subtle()
                                    })
                                    .hover(|s| {
                                        s.border_color(if active {
                                            colors::accent()
                                        } else {
                                            colors::border_strong()
                                        })
                                    })
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap(px(metrics.s(8.)))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.app_state.update(cx, |s, cx| {
                                            s.set_theme_color_scheme(mode, cx);
                                        });
                                        this.flash_saved(cx);
                                    }))
                                    .child(
                                        div()
                                            .w_full()
                                            .h(px(metrics.s(72.)))
                                            .rounded(px(metrics.s(8.)))
                                            .border_1()
                                            .border_color(colors::border_subtle())
                                            .overflow_hidden()
                                            .map(|frame| match mode {
                                                ColorSchemeMode::Light => frame.child(crusty_mini(true)),
                                                ColorSchemeMode::Dark => frame.child(crusty_mini(false)),
                                                ColorSchemeMode::System => frame.child(
                                                    div()
                                                        .size_full()
                                                        .flex()
                                                        .child(
                                                            div()
                                                                .w(gpui::relative(0.5))
                                                                .h_full()
                                                                .overflow_hidden()
                                                                .child(
                                                                    div()
                                                                        .w(gpui::relative(2.0))
                                                                        .h_full()
                                                                        .child(crusty_mini(true)),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .w(gpui::relative(0.5))
                                                                .h_full()
                                                                .overflow_hidden()
                                                                .flex()
                                                                .justify_end()
                                                                .child(
                                                                    div()
                                                                        .w(gpui::relative(2.0))
                                                                        .h_full()
                                                                        .flex_shrink_0()
                                                                        .child(crusty_mini(false)),
                                                                ),
                                                        ),
                                                ),
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(metrics.t(12.)))
                                            .font_weight(if active {
                                                gpui::FontWeight::BOLD
                                            } else {
                                                gpui::FontWeight::SEMIBOLD
                                            })
                                            .text_color(if active {
                                                colors::text_primary()
                                            } else {
                                                colors::text_secondary()
                                            })
                                            .child(mode.label()),
                                    )
                            })),
                    ),
            )
            // B. Themes (Preset cards + Custom theme creator)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(metrics.s(10.)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(metrics.s(10.)))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(px(metrics.t(12.)))
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(colors::text_muted())
                                            .child("THEMES"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(metrics.t(11.)))
                                            .text_color(colors::text_subtle())
                                            .child("Click any theme to preview light & dark palettes instantly"),
                                    ),
                            )
                            .child(
                                div()
                                    .id("st-theme-create-btn")
                                    .relative()
                                    .cursor(CursorStyle::PointingHand)
                                    .px(px(metrics.s(12.)))
                                    .py(px(metrics.s(5.)))
                                    .flex()
                                    .items_center()
                                    .gap(px(metrics.s(6.)))
                                    .text_size(px(metrics.t(11.)))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(if creator_open {
                                        colors::text_primary()
                                    } else {
                                        lerp_hsla(colors::text_secondary(), colors::text_primary(), create_btn_t)
                                    })
                                    .on_hover(|hovered, window, cx| {
                                        transitions::set_target(
                                            "st-theme-create-btn",
                                            if *hovered { 1.0 } else { 0.0 },
                                            170,
                                            window,
                                            cx,
                                        );
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        if this.theme_creator_open {
                                            this.theme_creator_open = false;
                                            cx.notify();
                                        } else {
                                            this.open_theme_creator(
                                                "Custom Theme".to_string(),
                                                this.custom_accent_rgb,
                                                this.custom_tint_rgb,
                                                None,
                                                window,
                                                cx,
                                            );
                                        }
                                    }))
                                    .child(hover_pill_layer(
                                        create_btn_t,
                                        1.5 * ui_scale,
                                        radii::pill(),
                                        if creator_open {
                                            colors::accent_tint()
                                        } else {
                                            lerp_hsla(colors::pill_surface(), colors::pill_hover(), create_btn_t)
                                        },
                                        if creator_open {
                                            colors::accent_border()
                                        } else {
                                            lerp_hsla(colors::border_subtle(), colors::border_strong(), create_btn_t)
                                        },
                                        colors::hover_glow(),
                                        0.20,
                                    ))
                                    .child(icon(
                                        if creator_open { IconName::X } else { IconName::Plus },
                                        metrics.s(12.),
                                        colors::text_secondary(),
                                    ))
                                    .child(if creator_open { "Close creator" } else { "Create theme" }),
                            ),
                    )
                    // Collapsible Custom Theme Creator
                    .when(creator_open, |col| {
                        col.child(
                            div()
                                .p(px(metrics.s(14.)))
                                .rounded(radii::control())
                                .bg(colors::modal_wizard())
                                .border_1()
                                .border_color(colors::accent_border())
                                .flex()
                                .flex_col()
                                .gap(px(metrics.s(12.)))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(metrics.s(12.)))
                                        .child(
                                            div()
                                                .flex_1()
                                                .flex()
                                                .flex_col()
                                                .gap(px(metrics.s(4.)))
                                                .child(
                                                    div()
                                                        .font_family(theme::FONT_MONO)
                                                        .text_size(px(metrics.t(10.)))
                                                        .font_weight(gpui::FontWeight::BOLD)
                                                        .text_color(colors::text_muted())
                                                        .child("CUSTOM THEME NAME"),
                                                )
                                                .child(
                                                    div()
                                                        .h(px(metrics.s(36.)))
                                                        .px(px(metrics.s(12.)))
                                                        .rounded(radii::control())
                                                        .bg(colors::surface())
                                                        .border_1()
                                                        .border_color(colors::border_medium())
                                                        .flex()
                                                        .items_center()
                                                        .child(div().flex_1().h_full().flex().items_center().child(self.custom_theme_name_input.clone())),
                                                ),
                                        )
                                        // Live light/dark orb preview
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(metrics.s(8.)))
                                                .pt(px(metrics.s(14.)))
                                                .child(
                                                    div()
                                                        .size(px(metrics.s(32.)))
                                                        .rounded(radii::pill())
                                                        .border_1()
                                                        .border_color(colors::border_subtle())
                                                        .bg(linear_gradient(
                                                            135.0,
                                                            linear_color_stop(gpui::rgb(0xFFFFFF), 0.0),
                                                            linear_color_stop(colors::with_alpha(creator_accent, 0.72), 1.0),
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .size(px(metrics.s(32.)))
                                                        .rounded(radii::pill())
                                                        .border_1()
                                                        .border_color(colors::border_subtle())
                                                        .bg(linear_gradient(
                                                            135.0,
                                                            linear_color_stop(creator_accent, 0.0),
                                                            linear_color_stop(creator_tint, 1.0),
                                                        )),
                                                ),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .gap(px(metrics.s(14.)))
                                        // Accent picker
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w(px(metrics.s(220.)))
                                                .flex()
                                                .flex_col()
                                                .gap(px(metrics.s(6.)))
                                                .child(
                                                    div()
                                                        .font_family(theme::FONT_MONO)
                                                        .text_size(px(metrics.t(10.)))
                                                        .font_weight(gpui::FontWeight::BOLD)
                                                        .text_color(colors::text_muted())
                                                        .child("ACCENT COLOR"),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_wrap()
                                                        .items_center()
                                                        .gap(px(metrics.s(6.)))
                                                        .children(CURATED_ACCENT_SWATCHES.iter().enumerate().map(|(i, (_lbl, hex))| {
                                                            let hex_val = *hex;
                                                            let selected = self.custom_accent_rgb == hex_val;
                                                            div()
                                                                .id(SharedString::from(format!("st-cacc-{}", i)))
                                                                .cursor(CursorStyle::PointingHand)
                                                                .size(px(metrics.s(22.)))
                                                                .rounded(radii::pill())
                                                                .bg(gpui::rgb(hex_val))
                                                                .border_2()
                                                                .border_color(if selected {
                                                                    colors::text_primary()
                                                                } else {
                                                                    colors::border_medium()
                                                                })
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    this.custom_accent_rgb = hex_val;
                                                                    this.custom_theme_accent_input
                                                                        .update(cx, |inp, cx| inp.set_text(format_hex_rgb(hex_val), cx));
                                                                    cx.notify();
                                                                }))
                                                        }))
                                                        .child(
                                                            div()
                                                                .w(px(metrics.s(86.)))
                                                                .h(px(metrics.s(28.)))
                                                                .px(px(metrics.s(8.)))
                                                                .rounded(radii::control())
                                                                .bg(colors::surface())
                                                                .border_1()
                                                                .border_color(colors::border_subtle())
                                                                .flex()
                                                                .items_center()
                                                                .child(div().flex_1().h_full().flex().items_center().child(self.custom_theme_accent_input.clone())),
                                                        ),
                                                ),
                                        )
                                        // Surface tint picker
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w(px(metrics.s(220.)))
                                                .flex()
                                                .flex_col()
                                                .gap(px(metrics.s(6.)))
                                                .child(
                                                    div()
                                                        .font_family(theme::FONT_MONO)
                                                        .text_size(px(metrics.t(10.)))
                                                        .font_weight(gpui::FontWeight::BOLD)
                                                        .text_color(colors::text_muted())
                                                        .child("SURFACE TINT"),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_wrap()
                                                        .items_center()
                                                        .gap(px(metrics.s(6.)))
                                                        .children(CURATED_TINT_SWATCHES.iter().enumerate().map(|(i, (_lbl, hex))| {
                                                            let hex_val = *hex;
                                                            let selected = self.custom_tint_rgb == hex_val;
                                                            div()
                                                                .id(SharedString::from(format!("st-ctint-{}", i)))
                                                                .cursor(CursorStyle::PointingHand)
                                                                .size(px(metrics.s(22.)))
                                                                .rounded(radii::pill())
                                                                .bg(gpui::rgb(hex_val))
                                                                .border_2()
                                                                .border_color(if selected {
                                                                    colors::accent()
                                                                } else {
                                                                    colors::border_medium()
                                                                })
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    this.custom_tint_rgb = hex_val;
                                                                    this.custom_theme_tint_input
                                                                        .update(cx, |inp, cx| inp.set_text(format_hex_rgb(hex_val), cx));
                                                                    cx.notify();
                                                                }))
                                                        }))
                                                        .child(
                                                            div()
                                                                .w(px(metrics.s(86.)))
                                                                .h(px(metrics.s(28.)))
                                                                .px(px(metrics.s(8.)))
                                                                .rounded(radii::control())
                                                                .bg(colors::surface())
                                                                .border_1()
                                                                .border_color(colors::border_subtle())
                                                                .flex()
                                                                .items_center()
                                                                .child(div().flex_1().h_full().flex().items_center().child(self.custom_theme_tint_input.clone())),
                                                        ),
                                                ),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_end()
                                        .gap(px(metrics.s(8.)))
                                        .child(
                                            div()
                                                .id("st-ctheme-cancel")
                                                .cursor(CursorStyle::PointingHand)
                                                .px(px(metrics.s(12.)))
                                                .py(px(metrics.s(6.)))
                                                .rounded(radii::pill())
                                                .bg(colors::pill_surface())
                                                .border_1()
                                                .border_color(colors::border_subtle())
                                                .hover(|s| s.bg(colors::pill_hover()))
                                                .text_size(px(metrics.t(11.)))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(colors::text_secondary())
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.theme_creator_open = false;
                                                    cx.notify();
                                                }))
                                                .child("Cancel"),
                                        )
                                        .child(
                                            div()
                                                .id("st-ctheme-save")
                                                .cursor(CursorStyle::PointingHand)
                                                .px(px(metrics.s(14.)))
                                                .py(px(metrics.s(6.)))
                                                .rounded(radii::pill())
                                                .bg(colors::accent())
                                                .hover(|s| s.bg(colors::accent_hover()))
                                                .text_size(px(metrics.t(11.)))
                                                .font_weight(gpui::FontWeight::BOLD)
                                                .text_color(colors::on_accent())
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.save_custom_theme_from_creator(cx);
                                                }))
                                                .child("Save & Apply"),
                                        ),
                                ),
                        )
                    })
                    // 2-Column Theme Cards Grid
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(metrics.s(10.)))
                            .children(cards.chunks(2).enumerate().map(|(row_idx, pair)| {
                                div()
                                    .flex()
                                    .gap(px(metrics.s(10.)))
                                    .children(pair.iter().enumerate().map(|(col_idx, card)| {
                                        let card_idx = row_idx * 2 + col_idx;
                                        let active = prefs.theme_id == card.id;
                                        let cid_click = card.id.clone();
                                        let cid_del = card.id.clone();
                                        let clone_name = format!("{} Custom", card.name);
                                        let clone_acc = card.clone_accent;
                                        let clone_tint = card.clone_tint;
                                        let is_custom = card.is_custom;

                                        div()
                                            .id(SharedString::from(format!("st-theme-card-{}", card_idx)))
                                            .flex_1()
                                            .min_w_0()
                                            .cursor(CursorStyle::PointingHand)
                                            .p(px(metrics.s(14.)))
                                            .rounded(radii::control())
                                            .bg(if active {
                                                colors::accent_tint()
                                            } else {
                                                colors::modal_wizard()
                                            })
                                            .border_1()
                                            .border_color(if active {
                                                colors::accent()
                                            } else {
                                                colors::border_subtle()
                                            })
                                            .hover(|s| {
                                                s.border_color(if active {
                                                    colors::accent()
                                                } else {
                                                    colors::border_strong()
                                                })
                                            })
                                            .flex()
                                            .flex_col()
                                            .gap(px(metrics.s(12.)))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.app_state.update(cx, |s, cx| {
                                                    s.set_theme_preset(cid_click.clone(), cx);
                                                });
                                                this.flash_saved(cx);
                                            }))
                                            // Light & Dark dual swatch orbs
                                            .child(
                                                div()
                                                    .w_full()
                                                    .py(px(metrics.s(4.)))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .gap(px(metrics.s(12.)))
                                                    .child(
                                                        div()
                                                            .p(px(2.))
                                                            .rounded(radii::pill())
                                                            .border_2()
                                                            .border_color(if active && effective_light {
                                                                colors::accent()
                                                            } else {
                                                                colors::border_faint()
                                                            })
                                                            .child(
                                                                div()
                                                                    .size(px(metrics.s(36.)))
                                                                    .rounded(radii::pill())
                                                                    .border_1()
                                                                    .border_color(colors::border_faint())
                                                                    .bg(linear_gradient(
                                                                        135.0,
                                                                        linear_color_stop(card.light_a, 0.0),
                                                                        linear_color_stop(card.light_b, 1.0),
                                                                    )),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .p(px(2.))
                                                            .rounded(radii::pill())
                                                            .border_2()
                                                            .border_color(if active && !effective_light {
                                                                colors::accent()
                                                            } else {
                                                                colors::border_faint()
                                                            })
                                                            .child(
                                                                div()
                                                                    .size(px(metrics.s(36.)))
                                                                    .rounded(radii::pill())
                                                                    .border_1()
                                                                    .border_color(colors::border_faint())
                                                                    .bg(linear_gradient(
                                                                        135.0,
                                                                        linear_color_stop(card.dark_a, 0.0),
                                                                        linear_color_stop(card.dark_b, 1.0),
                                                                    )),
                                                            ),
                                                    ),
                                            )
                                            // Footer row: Theme Name + Tag + Copy / Delete
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(metrics.s(6.)))
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(metrics.s(6.)))
                                                            .child(
                                                                div()
                                                                    .text_size(px(metrics.t(12.)))
                                                                    .font_weight(gpui::FontWeight::BOLD)
                                                                    .text_color(colors::text_primary())
                                                                    .truncate()
                                                                    .child(ellipsis(card.name.clone())),
                                                            )
                                                            .when_some(card.tag, |r, tag| {
                                                                r.child(
                                                                    div()
                                                                        .flex_shrink_0()
                                                                        .px(px(metrics.s(6.)))
                                                                        .py(px(metrics.s(1.)))
                                                                        .rounded(radii::pill())
                                                                        .bg(colors::pill_surface())
                                                                        .font_family(theme::FONT_MONO)
                                                                        .text_size(px(metrics.t(9.)))
                                                                        .text_color(colors::text_muted())
                                                                        .child(tag),
                                                                )
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_shrink_0()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(metrics.s(4.)))
                                                            .child(
                                                                div()
                                                                    .id(SharedString::from(format!("st-theme-copy-{}", card_idx)))
                                                                    .cursor(CursorStyle::PointingHand)
                                                                    .size(px(metrics.s(24.)))
                                                                    .rounded(px(metrics.s(6.)))
                                                                    .flex()
                                                                    .items_center()
                                                                    .justify_center()
                                                                    .hover(|s| s.bg(colors::pill_hover()))
                                                                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                                        cx.stop_propagation();
                                                                        this.open_theme_creator(
                                                                            clone_name.clone(),
                                                                            clone_acc,
                                                                            clone_tint,
                                                                            None,
                                                                            window,
                                                                            cx,
                                                                        );
                                                                    }))
                                                                    .child(icon(IconName::Copy, metrics.s(12.), colors::text_muted())),
                                                            )
                                                            .when(is_custom, |act| {
                                                                act.child(
                                                                    div()
                                                                        .id(SharedString::from(format!("st-theme-del-{}", card_idx)))
                                                                        .cursor(CursorStyle::PointingHand)
                                                                        .size(px(metrics.s(24.)))
                                                                        .rounded(px(metrics.s(6.)))
                                                                        .flex()
                                                                        .items_center()
                                                                        .justify_center()
                                                                        .hover(|s| s.bg(colors::red_tint()))
                                                                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                                            cx.stop_propagation();
                                                                            this.app_state.update(cx, |s, cx| {
                                                                                s.delete_custom_theme(&cid_del, cx);
                                                                            });
                                                                            this.flash_saved(cx);
                                                                        }))
                                                                        .child(icon(IconName::Trash2, metrics.s(12.), colors::red_light())),
                                                                )
                                                            }),
                                                    ),
                                            )
                                    }))
                                    .when(pair.len() == 1, |row| row.child(div().flex_1()))
                            })),
                    ),
            )
            // C. Interface (Contrast slider, Glass opacity slider, Inherit details backdrop toggle)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(metrics.s(8.)))
                    .child(
                        div()
                            .text_size(px(metrics.t(12.)))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(colors::text_muted())
                            .child("INTERFACE"),
                    )
                    .child(
                        div()
                            .p(px(metrics.s(16.)))
                            .rounded(radii::control())
                            .bg(colors::modal_wizard())
                            .border_1()
                            .border_color(colors::border_subtle())
                            .flex()
                            .flex_col()
                            .gap(px(metrics.s(14.)))
                            // 1. Contrast Slider
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(metrics.s(14.)))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(metrics.s(220.)))
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(metrics.s(8.)))
                                                    .child(
                                                        div()
                                                            .text_size(px(metrics.t(13.)))
                                                            .font_weight(gpui::FontWeight::BOLD)
                                                            .text_color(colors::text_primary())
                                                            .child("Contrast"),
                                                    )
                                                    .when(prefs.contrast_pct != 100, |r| {
                                                        r.child(
                                                            div()
                                                                .id("st-contrast-reset")
                                                                .cursor(CursorStyle::PointingHand)
                                                                .size(px(metrics.s(20.)))
                                                                .rounded(radii::pill())
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .hover(|s| s.bg(colors::pill_hover()))
                                                                .on_click(cx.listener(|this, _, _, cx| {
                                                                    this.app_state.update(cx, |s, cx| s.set_theme_contrast(100, cx));
                                                                    this.flash_saved(cx);
                                                                }))
                                                                .child(icon(IconName::RotateCcw, metrics.s(11.), colors::text_muted())),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(metrics.t(11.)))
                                                    .text_color(colors::text_subtle())
                                                    .child("Adjust the contrast of surfaces, text, and borders across the interface."),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(metrics.s(10.)))
                                            .child(
                                                div()
                                                    .w(px(metrics.s(46.)))
                                                    .py(px(metrics.s(4.)))
                                                    .rounded(px(metrics.s(6.)))
                                                    .bg(colors::surface())
                                                    .border_1()
                                                    .border_color(colors::border_subtle())
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .font_family(theme::FONT_MONO)
                                                    .text_size(px(metrics.t(11.)))
                                                    .font_weight(gpui::FontWeight::BOLD)
                                                    .text_color(colors::text_primary())
                                                    .child(format!("{}%", prefs.contrast_pct)),
                                            )
                                            .child(
                                                div()
                                                    .id("st-contrast-slider")
                                                    .cursor(CursorStyle::PointingHand)
                                                    .relative()
                                                    .w(px(metrics.s(156.)))
                                                    .h(px(metrics.s(26.)))
                                                    .flex()
                                                    .items_center()
                                                    .on_mouse_down(MouseButton::Left, cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| {
                                                        cx.stop_propagation();
                                                        this.dragging_slider = Some(ThemeSlider::Contrast);
                                                        this.update_slider_from_x(ThemeSlider::Contrast, ev.position.x, cx);
                                                    }))
                                                    .child(SliderBoundsTracker {
                                                        slot: self.contrast_slider_bounds.clone(),
                                                    })
                                                    .child(
                                                        div()
                                                            .w_full()
                                                            .h(px(metrics.s(5.)))
                                                            .rounded(radii::pill())
                                                            .bg(colors::pill_surface())
                                                            .border_1()
                                                            .border_color(colors::border_faint())
                                                            .overflow_hidden()
                                                            .child(
                                                                div()
                                                                    .h_full()
                                                                    .w(gpui::relative(contrast_frac))
                                                                    .bg(colors::accent()),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .absolute()
                                                            .inset_0()
                                                            .flex()
                                                            .items_center()
                                                            .child(div().w(gpui::relative(contrast_frac)).h(px(1.)))
                                                            .child(
                                                                div()
                                                                    .ml(px(-metrics.s(14.) * contrast_frac))
                                                                    .size(px(metrics.s(14.)))
                                                                    .rounded(radii::pill())
                                                                    .bg(colors::surface())
                                                                    .border_2()
                                                                    .border_color(colors::accent())
                                                                    .shadow_sm(),
                                                            ),
                                                    ),
                                            ),
                                    ),
                            )
                            .child(div().h(px(1.)).bg(colors::border_faint()))
                            // 2. Glass Opacity Slider
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(metrics.s(14.)))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(metrics.s(220.)))
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(metrics.s(8.)))
                                                    .child(
                                                        div()
                                                            .text_size(px(metrics.t(13.)))
                                                            .font_weight(gpui::FontWeight::BOLD)
                                                            .text_color(colors::text_primary())
                                                            .child("Glass opacity"),
                                                    )
                                                    .when(prefs.glass_opacity_pct != 85, |r| {
                                                        r.child(
                                                            div()
                                                                .id("st-glass-reset")
                                                                .cursor(CursorStyle::PointingHand)
                                                                .size(px(metrics.s(20.)))
                                                                .rounded(radii::pill())
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .hover(|s| s.bg(colors::pill_hover()))
                                                                .on_click(cx.listener(|this, _, _, cx| {
                                                                    this.app_state.update(cx, |s, cx| s.set_theme_glass_opacity(85, cx));
                                                                    this.flash_saved(cx);
                                                                }))
                                                                .child(icon(IconName::RotateCcw, metrics.s(11.), colors::text_muted())),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(metrics.t(11.)))
                                                    .text_color(colors::text_subtle())
                                                    .child("Higher values make floating headers, bars, and frosted overlays more solid."),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(metrics.s(10.)))
                                            .child(
                                                div()
                                                    .w(px(metrics.s(46.)))
                                                    .py(px(metrics.s(4.)))
                                                    .rounded(px(metrics.s(6.)))
                                                    .bg(colors::surface())
                                                    .border_1()
                                                    .border_color(colors::border_subtle())
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .font_family(theme::FONT_MONO)
                                                    .text_size(px(metrics.t(11.)))
                                                    .font_weight(gpui::FontWeight::BOLD)
                                                    .text_color(colors::text_primary())
                                                    .child(format!("{}%", prefs.glass_opacity_pct)),
                                            )
                                            .child(
                                                div()
                                                    .id("st-glass-slider")
                                                    .cursor(CursorStyle::PointingHand)
                                                    .relative()
                                                    .w(px(metrics.s(156.)))
                                                    .h(px(metrics.s(26.)))
                                                    .flex()
                                                    .items_center()
                                                    .on_mouse_down(MouseButton::Left, cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| {
                                                        cx.stop_propagation();
                                                        this.dragging_slider = Some(ThemeSlider::GlassOpacity);
                                                        this.update_slider_from_x(ThemeSlider::GlassOpacity, ev.position.x, cx);
                                                    }))
                                                    .child(SliderBoundsTracker {
                                                        slot: self.glass_slider_bounds.clone(),
                                                    })
                                                    .child(
                                                        div()
                                                            .w_full()
                                                            .h(px(metrics.s(5.)))
                                                            .rounded(radii::pill())
                                                            .bg(colors::pill_surface())
                                                            .border_1()
                                                            .border_color(colors::border_faint())
                                                            .overflow_hidden()
                                                            .child(
                                                                div()
                                                                    .h_full()
                                                                    .w(gpui::relative(glass_frac))
                                                                    .bg(colors::accent()),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .absolute()
                                                            .inset_0()
                                                            .flex()
                                                            .items_center()
                                                            .child(div().w(gpui::relative(glass_frac)).h(px(1.)))
                                                            .child(
                                                                div()
                                                                    .ml(px(-metrics.s(14.) * glass_frac))
                                                                    .size(px(metrics.s(14.)))
                                                                    .rounded(radii::pill())
                                                                    .bg(colors::surface())
                                                                    .border_2()
                                                                    .border_color(colors::accent())
                                                                    .shadow_sm(),
                                                            ),
                                                    ),
                                            ),
                                    ),
                            )
                            .child(div().h(px(1.)).bg(colors::border_faint()))
                            // 3. Inherit Details Backdrop Toggle
                            .child(
                                div()
                                    .id("st-inherit-backdrop-toggle")
                                    .cursor(CursorStyle::PointingHand)
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(metrics.s(14.)))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let next = !this.app_state.read(cx).theme_prefs.inherit_details_backdrop;
                                        this.app_state.update(cx, |s, cx| {
                                            s.set_inherit_details_backdrop(next, cx);
                                        });
                                        this.flash_saved(cx);
                                    }))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.))
                                            .child(
                                                div()
                                                    .text_size(px(metrics.t(13.)))
                                                    .font_weight(gpui::FontWeight::BOLD)
                                                    .text_color(colors::text_primary())
                                                    .child("Inherit details page background from title backdrop"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(metrics.t(11.)))
                                                    .text_color(colors::text_subtle())
                                                    .child("Tint movie, series & album pages using colors sampled from each title's backdrop or album cover."),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .w(px(metrics.s(42.)))
                                            .h(px(metrics.s(24.)))
                                            .p(px(metrics.s(2.)))
                                            .rounded(radii::pill())
                                            .bg(if prefs.inherit_details_backdrop {
                                                colors::accent()
                                            } else {
                                                colors::pill_surface()
                                            })
                                            .border_1()
                                            .border_color(if prefs.inherit_details_backdrop {
                                                colors::accent()
                                            } else {
                                                colors::border_medium()
                                            })
                                            .flex()
                                            .items_center()
                                            .when(prefs.inherit_details_backdrop, |r| r.justify_end())
                                            .child(
                                                div()
                                                    .size(px(metrics.s(18.)))
                                                    .rounded(radii::pill())
                                                    .bg(if prefs.inherit_details_backdrop {
                                                        colors::on_accent()
                                                    } else {
                                                        colors::text_muted()
                                                    }),
                                            ),
                                    ),
                            ),
                    ),
            )
            // D. Typography (Interface font)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(metrics.s(8.)))
                    .child(
                        div()
                            .text_size(px(metrics.t(12.)))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(colors::text_muted())
                            .child("TYPOGRAPHY"),
                    )
                    .child(
                        div()
                            .p(px(metrics.s(16.)))
                            .rounded(radii::control())
                            .bg(colors::modal_wizard())
                            .border_1()
                            .border_color(colors::border_subtle())
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(metrics.s(12.)))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(px(metrics.t(13.)))
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(colors::text_primary())
                                            .child("Interface font"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(metrics.t(11.)))
                                            .text_color(colors::text_subtle())
                                            .child("Used across navigation, cards, and panels (technical metadata remains monospace)."),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(metrics.s(8.)))
                                    .children(InterfaceFontMode::all().into_iter().map(|font_mode| {
                                        let active = prefs.interface_font == font_mode;
                                        let fk = match font_mode {
                                            InterfaceFontMode::Outfit => "outfit",
                                            InterfaceFontMode::SystemSans => "system",
                                            InterfaceFontMode::JetBrainsMono => "mono",
                                        };
                                        option_pill(
                                            SharedString::from(format!("st-ifont-{}", fk)),
                                            font_mode.label(),
                                            active,
                                            ui_scale,
                                            cx.listener(move |this, _, _, cx| {
                                                this.app_state.update(cx, |s, cx| {
                                                    s.set_interface_font(font_mode, cx);
                                                });
                                                this.flash_saved(cx);
                                            }),
                                        )
                                    })),
                            ),
                    ),
            )
    }

    fn render_top_bar_collections_section(
        &self,
        ui_scale: f32,
        metrics: &DisplayMetrics,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let state = self.app_state.read(cx);
        let nav_views = state.ordered_nav_views();
        let total = nav_views.len();
        let has_customization = !state.home_prefs.hidden_nav_views.is_empty()
            || !state.home_prefs.nav_view_order.is_empty();
        let rst_t = transitions::is_hover_animated("st-nav-reset");

        div()
            .flex()
            .flex_col()
            .gap(px(metrics.s(10.)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(metrics.s(12.)))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(metrics.s(2.)))
                            .child(
                                div()
                                    .text_size(px(metrics.t(12.)))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(colors::text_muted())
                                    .child("TOP BAR COLLECTIONS"),
                            )
                            .child(
                                div()
                                    .text_size(px(metrics.t(11.)))
                                    .text_color(colors::text_subtle())
                                    .child("Choose which server collections appear as tabs in the top bar (Home stays pinned)"),
                            ),
                    )
                    .when(has_customization, |r| {
                        r.child(
                            div()
                                .id("st-nav-reset")
                                .relative()
                                .cursor(CursorStyle::PointingHand)
                                .px(px(metrics.s(11.)))
                                .py(px(metrics.s(5.)))
                                .flex()
                                .items_center()
                                .gap(px(metrics.s(5.)))
                                .text_size(px(metrics.t(11.)))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(lerp_hsla(
                                    colors::text_secondary(),
                                    colors::text_primary(),
                                    rst_t,
                                ))
                                .on_hover(|hovered, window, cx| {
                                    transitions::set_target(
                                        "st-nav-reset",
                                        if *hovered { 1.0 } else { 0.0 },
                                        170,
                                        window,
                                        cx,
                                    );
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.app_state.update(cx, |s, cx| {
                                        s.reset_nav_views(cx);
                                    });
                                    this.flash_saved(cx);
                                }))
                                .child(hover_pill_layer(
                                    rst_t,
                                    1.5 * ui_scale,
                                    radii::pill(),
                                    lerp_hsla(
                                        colors::pill_surface(),
                                        colors::pill_hover(),
                                        rst_t,
                                    ),
                                    lerp_hsla(
                                        colors::border_subtle(),
                                        colors::border_strong(),
                                        rst_t,
                                    ),
                                    colors::hover_glow(),
                                    0.20,
                                ))
                                .child(icon(
                                    IconName::RotateCw,
                                    metrics.s(11.),
                                    lerp_hsla(
                                        colors::text_muted(),
                                        colors::text_primary(),
                                        rst_t,
                                    ),
                                ))
                                .child("Show All"),
                        )
                    }),
            )
            .map(|col| {
                if nav_views.is_empty() {
                    return col.child(
                        div()
                            .p(px(metrics.s(14.)))
                            .rounded(radii::control())
                            .bg(colors::modal_wizard())
                            .border_1()
                            .border_color(colors::border_faint())
                            .text_size(px(metrics.t(12.)))
                            .text_color(colors::text_muted())
                            .child("No server collections loaded yet. Connect to a Jellyfin server to manage tabs."),
                    );
                }

                col.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(metrics.s(8.)))
                        .children(nav_views.into_iter().enumerate().map(|(idx, (view, enabled))| {
                            let vid = view.id.clone();
                            let vid_up = view.id.clone();
                            let vid_dn = view.id.clone();
                            let vid_tog = view.id.clone();
                            let can_up = idx > 0;
                            let can_down = idx + 1 < total;
                            let ic = match classify_library(&view) {
                                ViewCategory::Movies => IconName::Film,
                                ViewCategory::TvShows => IconName::Tv,
                                ViewCategory::YouTube => IconName::Video,
                                ViewCategory::Music => IconName::Music,
                                ViewCategory::Playlists => IconName::Layers,
                                ViewCategory::LiveTv => IconName::Radio,
                                _ => IconName::FolderTree,
                            };
                            let kind_label = view
                                .collection_type
                                .as_deref()
                                .filter(|s| !s.trim().is_empty())
                                .unwrap_or("custom")
                                .to_string();

                            let up_key = format!("st-nav-up-{}", idx);
                            let up_key_h = up_key.clone();
                            let up_t = if can_up {
                                transitions::is_hover_animated(&up_key)
                            } else {
                                0.0
                            };
                            let dn_key = format!("st-nav-dn-{}", idx);
                            let dn_key_h = dn_key.clone();
                            let dn_t = if can_down {
                                transitions::is_hover_animated(&dn_key)
                            } else {
                                0.0
                            };
                            let tog_key = format!("st-nav-tog-{}", idx);
                            let tog_key_h = tog_key.clone();
                            let tog_t = transitions::is_hover_animated(&tog_key);

                            div()
                                .id(SharedString::from(format!("st-nav-row-{}", vid)))
                                .px(px(metrics.s(14.)))
                                .py(px(metrics.s(10.)))
                                .rounded(radii::control())
                                .bg(if enabled {
                                    colors::ink_alpha(0.05)
                                } else {
                                    colors::modal_wizard()
                                })
                                .border_1()
                                .border_color(if enabled {
                                    colors::border_medium()
                                } else {
                                    colors::border_faint()
                                })
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(metrics.s(12.)))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .items_center()
                                        .gap(px(metrics.s(10.)))
                                        .child(icon(
                                            ic,
                                            metrics.s(15.),
                                            if enabled {
                                                colors::text_primary()
                                            } else {
                                                colors::text_muted()
                                            },
                                        ))
                                        .child(
                                            div()
                                                .text_size(px(metrics.t(13.)))
                                                .font_weight(gpui::FontWeight::BOLD)
                                                .text_color(if enabled {
                                                    colors::text_primary()
                                                } else {
                                                    colors::text_muted()
                                                })
                                                .truncate()
                                                .child(ellipsis(view.name)),
                                        )
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .px(px(metrics.s(7.)))
                                                .py(px(metrics.s(1.5)))
                                                .rounded(radii::pill())
                                                .bg(colors::pill_surface())
                                                .font_family(theme::FONT_MONO)
                                                .text_size(px(metrics.t(10.)))
                                                .text_color(colors::text_subtle())
                                                .child(kind_label),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .gap(px(metrics.s(6.)))
                                        .child(
                                            div()
                                                .id(SharedString::from(up_key))
                                                .relative()
                                                .size(px(metrics.s(28.)))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .font_family(theme::FONT_MONO)
                                                .text_size(px(metrics.t(12.)))
                                                .text_color(if can_up {
                                                    colors::text_primary()
                                                } else {
                                                    colors::text_subtle()
                                                })
                                                .when(can_up, |d| {
                                                    d.cursor(CursorStyle::PointingHand)
                                                        .on_hover(move |hovered, window, cx| {
                                                            transitions::set_target(
                                                                &up_key_h,
                                                                if *hovered { 1.0 } else { 0.0 },
                                                                165,
                                                                window,
                                                                cx,
                                                            );
                                                        })
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            let id = vid_up.clone();
                                                            this.app_state.update(cx, |s, cx| {
                                                                s.move_nav_view(&id, -1, cx);
                                                            });
                                                            this.flash_saved(cx);
                                                        }))
                                                })
                                                .child(hover_pill_layer(
                                                    up_t,
                                                    1.2 * ui_scale,
                                                    px(metrics.s(8.)),
                                                    lerp_hsla(
                                                        colors::pill_surface(),
                                                        colors::pill_hover(),
                                                        up_t,
                                                    ),
                                                    lerp_hsla(
                                                        colors::border_subtle(),
                                                        colors::border_strong(),
                                                        up_t,
                                                    ),
                                                    colors::hover_glow(),
                                                    0.20,
                                                ))
                                                .child("↑"),
                                        )
                                        .child(
                                            div()
                                                .id(SharedString::from(dn_key))
                                                .relative()
                                                .size(px(metrics.s(28.)))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .font_family(theme::FONT_MONO)
                                                .text_size(px(metrics.t(12.)))
                                                .text_color(if can_down {
                                                    colors::text_primary()
                                                } else {
                                                    colors::text_subtle()
                                                })
                                                .when(can_down, |d| {
                                                    d.cursor(CursorStyle::PointingHand)
                                                        .on_hover(move |hovered, window, cx| {
                                                            transitions::set_target(
                                                                &dn_key_h,
                                                                if *hovered { 1.0 } else { 0.0 },
                                                                165,
                                                                window,
                                                                cx,
                                                            );
                                                        })
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            let id = vid_dn.clone();
                                                            this.app_state.update(cx, |s, cx| {
                                                                s.move_nav_view(&id, 1, cx);
                                                            });
                                                            this.flash_saved(cx);
                                                        }))
                                                })
                                                .child(hover_pill_layer(
                                                    dn_t,
                                                    1.2 * ui_scale,
                                                    px(metrics.s(8.)),
                                                    lerp_hsla(
                                                        colors::pill_surface(),
                                                        colors::pill_hover(),
                                                        dn_t,
                                                    ),
                                                    lerp_hsla(
                                                        colors::border_subtle(),
                                                        colors::border_strong(),
                                                        dn_t,
                                                    ),
                                                    colors::hover_glow(),
                                                    0.20,
                                                ))
                                                .child("↓"),
                                        )
                                        .child(
                                            div()
                                                .id(SharedString::from(tog_key))
                                                .relative()
                                                .cursor(CursorStyle::PointingHand)
                                                .px(px(metrics.s(12.)))
                                                .py(px(metrics.s(5.)))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_size(px(metrics.t(11.)))
                                                .font_weight(gpui::FontWeight::BOLD)
                                                .text_color(if enabled {
                                                    colors::emerald_light()
                                                } else {
                                                    lerp_hsla(
                                                        colors::text_muted(),
                                                        colors::text_primary(),
                                                        tog_t,
                                                    )
                                                })
                                                .on_hover(move |hovered, window, cx| {
                                                    transitions::set_target(
                                                        &tog_key_h,
                                                        if *hovered { 1.0 } else { 0.0 },
                                                        165,
                                                        window,
                                                        cx,
                                                    );
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let id = vid_tog.clone();
                                                    this.app_state.update(cx, |s, cx| {
                                                        s.set_nav_view_visible(&id, !enabled, cx);
                                                    });
                                                    this.flash_saved(cx);
                                                }))
                                                .child(hover_pill_layer(
                                                    tog_t,
                                                    1.5 * ui_scale,
                                                    radii::pill(),
                                                    if enabled {
                                                        lerp_hsla(
                                                            colors::emerald_tint(),
                                                            colors::with_alpha(colors::emerald(), 0.21),
                                                            tog_t,
                                                        )
                                                    } else {
                                                        lerp_hsla(
                                                            colors::pill_surface(),
                                                            colors::pill_hover(),
                                                            tog_t,
                                                        )
                                                    },
                                                    if enabled {
                                                        colors::emerald_border()
                                                    } else {
                                                        lerp_hsla(
                                                            colors::border_subtle(),
                                                            colors::border_strong(),
                                                            tog_t,
                                                        )
                                                    },
                                                    if enabled {
                                                        colors::emerald_light()
                                                    } else {
                                                        colors::hover_glow()
                                                    },
                                                    if enabled { 0.28 } else { 0.18 },
                                                ))
                                                .child(if enabled { "Visible" } else { "Hidden" }),
                                        ),
                                )
                        })),
                )
            })
    }
}

impl Render for SettingsModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let st = self.app_state.read(cx);
        let active_session = st.active_session.clone();
        let saved_servers: Vec<(JellyfinServer, bool)> = st
            .saved_servers
            .iter()
            .map(|s| (s.clone(), st.preferred_profile_for_server(s).is_some()))
            .collect();
        let prefs = st.media_prefs.clone();
        let home_prefs = st.home_prefs.normalized();
        let fed_sync_watched = st.federation_settings.sync_watched;
        let fed_sync_favorites = st.federation_settings.sync_favorites;
        let vp = window.viewport_size();
        let metrics = DisplayMetrics::compute_for(vp.width.into(), vp.height.into(), &home_prefs);
        let ui_scale = metrics.scale;
        let mpv = st.mpv_settings.clone();
        let profile_label = active_session
            .as_ref()
            .map(|s| s.username.clone())
            .unwrap_or_else(|| "Current User".to_string());
        let remote_val = self.conn_remote_url.read(cx).text().trim().to_string();
        let local_val = self.conn_local_url.read(cx).text().trim().to_string();
        let remote_norm = normalize_server_url(&remote_val);
        let local_norm = normalize_server_url(&local_val);
        let remote_plain_http = (!remote_norm.is_empty()
            && remote_norm.to_ascii_lowercase().starts_with("http://")
            && !is_probable_local_url(&remote_norm))
            || (!local_norm.is_empty()
                && local_norm.to_ascii_lowercase().starts_with("http://")
                && !is_probable_local_url(&local_norm));

        super::modal_backdrop("settings-backdrop")
            .items_center()
            .p(px(metrics.s(24.)))
            .on_mouse_move(cx.listener(|this, ev: &gpui::MouseMoveEvent, _, cx| {
                if let Some(slider) = this.dragging_slider {
                    this.update_slider_from_x(slider, ev.position.x, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.dragging_slider.take().is_some() {
                        this.flash_saved(cx);
                        cx.notify();
                    }
                }),
            )
            .child(
                div()
                    .id("settings-panel")
                    .w(px(metrics.s(740.).min((metrics.vw - metrics.s(48.)).max(420.))))
                    .max_w_full()
                    // Fixed (not content-sized) height: a centred, content-sized panel moved the
                    // tab bar every time a tab was switched. The body below scrolls instead.
                    .h(px(metrics.s(800.).min((metrics.vh - metrics.s(48.)).max(400.))))
                    .rounded(radii::modal())
                    .bg(colors::surface())
                    .font_family(theme::interface_font())
                    .border_1()
                    .border_color(colors::border_subtle())
                    .shadow_2xl()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    // Header
                    .child(
                        div()
                            .px(px(metrics.s(24.)))
                            .py(px(metrics.s(18.)))
                            .border_b_1()
                            .border_color(colors::border_faint())
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(metrics.s(12.)))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .flex()
                                    .items_center()
                                    .gap(px(metrics.s(10.)))
                                    .child(icon(IconName::Settings, metrics.s(17.), colors::text_secondary()))
                                    .child(
                                        div()
                                            .font_family(theme::FONT_MONO)
                                            .text_size(px(metrics.t(13.)))
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(colors::text_primary())
                                            .child("SETTINGS & PREFERENCES"),
                                    )
                                    .when(self.saved_flash, |r| {
                                        r.child(
                                            div()
                                                .px(px(metrics.s(9.)))
                                                .py(px(metrics.s(2.)))
                                                .rounded(radii::pill())
                                                .bg(colors::emerald_tint())
                                                .border_1()
                                                .border_color(colors::emerald_border())
                                                .text_size(px(metrics.t(11.)))
                                                .font_weight(gpui::FontWeight::BOLD)
                                                .text_color(colors::emerald_light())
                                                .child("Saved"),
                                        )
                                    }),
                            )
                            .child({
                                let close_t = transitions::is_hover_animated("settings-close");
                                div()
                                    .id("settings-close")
                                    .relative()
                                    .flex_shrink_0()
                                    .cursor(CursorStyle::PointingHand)
                                    .size(px(metrics.s(32.)))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .on_hover(|hovered, window, cx| {
                                        transitions::set_target(
                                            "settings-close",
                                            if *hovered { 1.0 } else { 0.0 },
                                            165,
                                            window,
                                            cx,
                                        );
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.app_state.update(cx, |s, cx| {
                                            s.dismiss_settings_modal(cx);
                                        });
                                    }))
                                    .child(hover_pill_layer(
                                        close_t,
                                        1.5 * ui_scale,
                                        radii::pill(),
                                        lerp_hsla(
                                            colors::pill_surface(),
                                            colors::pill_hover(),
                                            close_t,
                                        ),
                                        lerp_hsla(
                                            gpui::Hsla::transparent_black(),
                                            colors::border_medium(),
                                            close_t,
                                        ),
                                        colors::hover_glow(),
                                        0.22,
                                    ))
                                    .child(icon(
                                        IconName::X,
                                        metrics.s(15.),
                                        lerp_hsla(
                                            colors::text_secondary(),
                                            colors::text_primary(),
                                            close_t,
                                        ),
                                    ))
                            }),
                    )
                    // Tabs bar
                    .child(
                        div()
                            .px(px(metrics.s(24.)))
                            .py(px(metrics.s(12.)))
                            .border_b_1()
                            .border_color(colors::border_faint())
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(metrics.s(8.)))
                            .child(settings_tab_btn("st-t-srv", "Servers & Profiles", IconName::Server, self.tab == SettingsTab::Servers, ui_scale, cx.listener(|this, _, _, cx| {
                                this.tab = SettingsTab::Servers;
                                this.ping_all_servers(cx);
                                cx.notify();
                            })))
                            .child(settings_tab_btn("st-t-home", "Home & Interface", IconName::Home, self.tab == SettingsTab::HomeLayout, ui_scale, cx.listener(|this, _, _, cx| {
                                this.tab = SettingsTab::HomeLayout;
                                cx.notify();
                            })))
                            .child(settings_tab_btn("st-t-pref", "Audio & Subtitles", IconName::Languages, self.tab == SettingsTab::Preferences, ui_scale, cx.listener(|this, _, _, cx| {
                                this.tab = SettingsTab::Preferences;
                                cx.notify();
                            })))
                            .child(settings_tab_btn("st-t-eng", "MPV Engine & Hardware", IconName::Cpu, self.tab == SettingsTab::Engine, ui_scale, cx.listener(|this, _, _, cx| {
                                this.tab = SettingsTab::Engine;
                                this.refresh_engine_and_app_checks(cx);
                            }))),
                    )
                    // Scrollable Body
                    .child(
                        div()
                            .id("settings-scroll-body")
                            .flex_1()
                            .overflow_y_scroll()
                            .p(px(metrics.s(24.)))
                            .flex()
                            .flex_col()
                            .gap(px(metrics.s(20.)))
                            .map(|body| match self.tab {
                                SettingsTab::Servers => body
                                    .when_some(active_session.as_ref(), |col, sess| {
                                        col.child(
                                            div()
                                                .p(px(16.))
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
                                                        .flex_col()
                                                        .gap(px(3.))
                                                        .child(
                                                            div()
                                                                .text_size(px(crate::ui::theme::ft(13.)))
                                                                .font_weight(gpui::FontWeight::BOLD)
                                                                .text_color(colors::text_primary())
                                                                .child(format!(
                                                                    "Active Session: {} @ {}",
                                                                    sess.username,
                                                                    sess.server_name.as_deref().unwrap_or("Jellyfin")
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .font_family(theme::FONT_MONO)
                                                                .text_size(px(crate::ui::theme::ft(11.)))
                                                                .text_color(colors::emerald_light())
                                                                .child(sess.server_url.clone()),
                                                        ),
                                                )
                                                .child({
                                                    let sw_t =
                                                        transitions::is_hover_animated("st-switch-prof");
                                                    div()
                                                        .id("st-switch-prof")
                                                        .relative()
                                                        .cursor(CursorStyle::PointingHand)
                                                        .px(px(14.))
                                                        .py(px(7.))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .text_size(px(crate::ui::theme::ft(12.)))
                                                        .font_weight(gpui::FontWeight::BOLD)
                                                        .text_color(colors::on_accent())
                                                        .on_hover(|hovered, window, cx| {
                                                            transitions::set_target(
                                                                "st-switch-prof",
                                                                if *hovered { 1.0 } else { 0.0 },
                                                                175,
                                                                window,
                                                                cx,
                                                            );
                                                        })
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.app_state.update(cx, |s, cx| {
                                                                s.open_profile_switcher(false, None, cx);
                                                            });
                                                        }))
                                                        .child(hover_pill_layer(
                                                            sw_t,
                                                            1.5 * ui_scale,
                                                            radii::pill(),
                                                            lerp_hsla(
                                                                colors::accent(),
                                                                colors::accent_hover(),
                                                                sw_t,
                                                            ),
                                                            colors::accent(),
                                                            colors::hover_glow(),
                                                            0.34,
                                                        ))
                                                        .child("Switch Profile")
                                                }),
                                        )
                                    })
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(8.))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .child(
                                                        div()
                                                            .text_size(px(crate::ui::theme::ft(12.)))
                                                            .font_weight(gpui::FontWeight::BOLD)
                                                            .text_color(colors::text_muted())
                                                            .child("SAVED SERVERS"),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(8.))
                                                            .child({
                                                                let ping_t = transitions::is_hover_animated("st-refresh-pings");
                                                                div()
                                                                    .id("st-refresh-pings")
                                                                    .relative()
                                                                    .cursor(CursorStyle::PointingHand)
                                                                    .px(px(10.))
                                                                    .py(px(4.))
                                                                    .flex()
                                                                    .items_center()
                                                                    .justify_center()
                                                                    .text_size(px(crate::ui::theme::ft(11.)))
                                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                                    .text_color(lerp_hsla(
                                                                        colors::text_secondary(),
                                                                        colors::text_primary(),
                                                                        ping_t,
                                                                    ))
                                                                    .on_hover(|hovered, window, cx| {
                                                                        transitions::set_target(
                                                                            "st-refresh-pings",
                                                                            if *hovered { 1.0 } else { 0.0 },
                                                                            170,
                                                                            window,
                                                                            cx,
                                                                        );
                                                                    })
                                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                                        this.ping_all_servers(cx);
                                                                    }))
                                                                    .child(hover_pill_layer(
                                                                        ping_t,
                                                                        1.5 * ui_scale,
                                                                        radii::pill(),
                                                                        lerp_hsla(
                                                                            colors::pill_surface(),
                                                                            colors::pill_hover(),
                                                                            ping_t,
                                                                        ),
                                                                        lerp_hsla(
                                                                            colors::border_subtle(),
                                                                            colors::border_strong(),
                                                                            ping_t,
                                                                        ),
                                                                        colors::hover_glow(),
                                                                        0.20,
                                                                    ))
                                                                    .child("Ping All")
                                                            })
                                                            .child({
                                                                let mng_t = transitions::is_hover_animated("st-manage-srvs");
                                                                div()
                                                                    .id("st-manage-srvs")
                                                                    .relative()
                                                                    .cursor(CursorStyle::PointingHand)
                                                                    .px(px(10.))
                                                                    .py(px(4.))
                                                                    .flex()
                                                                    .items_center()
                                                                    .justify_center()
                                                                    .text_size(px(crate::ui::theme::ft(11.)))
                                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                                    .text_color(colors::text_primary())
                                                                    .on_hover(|hovered, window, cx| {
                                                                        transitions::set_target(
                                                                            "st-manage-srvs",
                                                                            if *hovered { 1.0 } else { 0.0 },
                                                                            170,
                                                                            window,
                                                                            cx,
                                                                        );
                                                                    })
                                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                                        this.app_state.update(cx, |s, cx| {
                                                                            s.open_profile_switcher(true, None, cx);
                                                                        });
                                                                    }))
                                                                    .child(hover_pill_layer(
                                                                        mng_t,
                                                                        1.5 * ui_scale,
                                                                        radii::pill(),
                                                                        lerp_hsla(
                                                                            colors::pill_surface(),
                                                                            colors::pill_hover(),
                                                                            mng_t,
                                                                        ),
                                                                        lerp_hsla(
                                                                            colors::border_subtle(),
                                                                            colors::border_strong(),
                                                                            mng_t,
                                                                        ),
                                                                        colors::hover_glow(),
                                                                        0.22,
                                                                    ))
                                                                    .child("Manage / Add")
                                                            }),
                                                    ),
                                            )
                                            .children(saved_servers.iter().enumerate().map(|(idx, (s, has_saved_prof))| {
                                                let has_saved_prof = *has_saved_prof;
                                                let is_active_srv = active_session
                                                    .as_ref()
                                                    .map(|sess| s.matches_url(&sess.server_url))
                                                    .unwrap_or(false);
                                                let ping_badge = match self.ping_states.get(&s.id) {
                                                    Some(SettingsPingState::Online { ms, is_local }) => Some((
                                                        format!(
                                                            "{}ms • {}",
                                                            ms,
                                                            if *is_local { "Local" } else { "Remote" }
                                                        ),
                                                        colors::emerald_light(),
                                                    )),
                                                    Some(SettingsPingState::Offline) => Some(("Offline".to_string(), colors::red_light())),
                                                    Some(SettingsPingState::Checking) => Some(("...".to_string(), colors::text_muted())),
                                                    None => s.ping_ms.map(|ms| (format!("{}ms", ms), colors::emerald_light())),
                                                };
                                                let (local_ep, remote_ep) = s.normalized_endpoints();
                                                let srv_switch = s.clone();
                                                let srv_prof = s.clone();
                                                let srv_edit = s.clone();

                                                div()
                                                    .id(SharedString::from(format!("st-srv-row-{}", idx)))
                                                    .px(px(14.))
                                                    .py(px(10.))
                                                    .rounded(radii::control())
                                                    .bg(colors::modal_wizard())
                                                    .border_1()
                                                    .border_color(if is_active_srv {
                                                        colors::emerald_border()
                                                    } else {
                                                        colors::border_subtle()
                                                    })
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(12.))
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .flex()
                                                            .flex_col()
                                                            .gap(px(3.))
                                                            .child(
                                                                div()
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(8.))
                                                                    .child(
                                                                        div()
                                                                            .text_size(px(crate::ui::theme::ft(13.)))
                                                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                                                            .text_color(colors::text_primary())
                                                                            .child(s.name.clone()),
                                                                    )
                                                                    .when(is_active_srv, |r| {
                                                                        r.child(
                                                                            div()
                                                                                .px(px(7.))
                                                                                .py(px(1.))
                                                                                .rounded(radii::pill())
                                                                                .bg(colors::emerald_tint())
                                                                                .border_1()
                                                                                .border_color(colors::emerald_border())
                                                                                .font_family(theme::FONT_MONO)
                                                                                .text_size(px(crate::ui::theme::ft(9.)))
                                                                                .font_weight(gpui::FontWeight::BOLD)
                                                                                .text_color(colors::emerald_light())
                                                                                .child("ACTIVE"),
                                                                        )
                                                                    })
                                                                    .when_some(ping_badge, |r, (txt, col)| {
                                                                        r.child(
                                                                            div()
                                                                                .font_family(theme::FONT_MONO)
                                                                                .text_size(px(crate::ui::theme::ft(11.)))
                                                                                .text_color(col)
                                                                                .child(txt),
                                                                        )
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
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(8.))
                                                            .when(!is_active_srv, |r| {
                                                                let sw_key = format!("st-srv-switch-{}", idx);
                                                                let sw_key_h = sw_key.clone();
                                                                let sw_t = transitions::is_hover_animated(&sw_key);
                                                                r.child(
                                                                    div()
                                                                        .id(SharedString::from(sw_key))
                                                                        .relative()
                                                                        .cursor(CursorStyle::PointingHand)
                                                                        .px(px(12.))
                                                                        .py(px(5.))
                                                                        .flex()
                                                                        .items_center()
                                                                        .justify_center()
                                                                        .text_size(px(crate::ui::theme::ft(11.)))
                                                                        .font_weight(gpui::FontWeight::BOLD)
                                                                        .text_color(colors::on_accent())
                                                                        .on_hover(move |hovered, window, cx| {
                                                                            transitions::set_target(
                                                                                &sw_key_h,
                                                                                if *hovered { 1.0 } else { 0.0 },
                                                                                170,
                                                                                window,
                                                                                cx,
                                                                            );
                                                                        })
                                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                                            this.switch_to_server(srv_switch.clone(), cx);
                                                                        }))
                                                                        .child(hover_pill_layer(
                                                                            sw_t,
                                                                            1.5 * ui_scale,
                                                                            radii::pill(),
                                                                            lerp_hsla(
                                                                                colors::accent(),
                                                                                colors::accent_hover(),
                                                                                sw_t,
                                                                            ),
                                                                            colors::accent(),
                                                                            colors::hover_glow(),
                                                                            0.30,
                                                                        ))
                                                                        .child(if has_saved_prof { "Switch" } else { "Connect" }),
                                                                )
                                                            })
                                                            .when(is_active_srv && s.has_dual_endpoints(), |r| {
                                                                let au_key = format!("st-srv-auto-{}", idx);
                                                                let au_key_h = au_key.clone();
                                                                let au_t = transitions::is_hover_animated(&au_key);
                                                                r.child(
                                                                    div()
                                                                        .id(SharedString::from(au_key))
                                                                        .relative()
                                                                        .cursor(CursorStyle::PointingHand)
                                                                        .px(px(10.))
                                                                        .py(px(5.))
                                                                        .flex()
                                                                        .items_center()
                                                                        .justify_center()
                                                                        .text_size(px(crate::ui::theme::ft(11.)))
                                                                        .font_weight(gpui::FontWeight::BOLD)
                                                                        .text_color(colors::emerald_light())
                                                                        .on_hover(move |hovered, window, cx| {
                                                                            transitions::set_target(
                                                                                &au_key_h,
                                                                                if *hovered { 1.0 } else { 0.0 },
                                                                                170,
                                                                                window,
                                                                                cx,
                                                                            );
                                                                        })
                                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                                            this.switch_to_server(srv_edit.clone(), cx);
                                                                        }))
                                                                        .child(hover_pill_layer(
                                                                            au_t,
                                                                            1.5 * ui_scale,
                                                                            radii::pill(),
                                                                            lerp_hsla(
                                                                                colors::emerald_tint(),
                                                                                colors::with_alpha(colors::emerald(), 0.21),
                                                                                au_t,
                                                                            ),
                                                                            colors::emerald_border(),
                                                                            colors::emerald_light(),
                                                                            0.28,
                                                                        ))
                                                                        .child("Re-route"),
                                                                )
                                                            })
                                                            .child({
                                                                let pr_key = format!("st-srv-prof-{}", idx);
                                                                let pr_key_h = pr_key.clone();
                                                                let pr_t = transitions::is_hover_animated(&pr_key);
                                                                div()
                                                                    .id(SharedString::from(pr_key))
                                                                    .relative()
                                                                    .cursor(CursorStyle::PointingHand)
                                                                    .px(px(10.))
                                                                    .py(px(5.))
                                                                    .flex()
                                                                    .items_center()
                                                                    .justify_center()
                                                                    .text_size(px(crate::ui::theme::ft(11.)))
                                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                                    .text_color(lerp_hsla(
                                                                        colors::text_secondary(),
                                                                        colors::text_primary(),
                                                                        pr_t,
                                                                    ))
                                                                    .on_hover(move |hovered, window, cx| {
                                                                        transitions::set_target(
                                                                            &pr_key_h,
                                                                            if *hovered { 1.0 } else { 0.0 },
                                                                            170,
                                                                            window,
                                                                            cx,
                                                                        );
                                                                    })
                                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                                        this.app_state.update(cx, |st, cx| {
                                                                            st.open_profile_switcher(false, Some(srv_prof.url.clone()), cx);
                                                                        });
                                                                    }))
                                                                    .child(hover_pill_layer(
                                                                        pr_t,
                                                                        1.5 * ui_scale,
                                                                        radii::pill(),
                                                                        lerp_hsla(
                                                                            colors::pill_surface(),
                                                                            colors::pill_hover(),
                                                                            pr_t,
                                                                        ),
                                                                        lerp_hsla(
                                                                            colors::border_subtle(),
                                                                            colors::border_strong(),
                                                                            pr_t,
                                                                        ),
                                                                        colors::hover_glow(),
                                                                        0.20,
                                                                    ))
                                                                    .child("Profiles")
                                                            }),
                                                    )
                                            })),
                                    )
                                    // Connect new server form
                                    .child(
                                        div()
                                            .p(px(16.))
                                            .rounded(radii::control())
                                            .bg(colors::modal_wizard())
                                            .border_1()
                                            .border_color(colors::border_subtle())
                                            .flex()
                                            .flex_col()
                                            .gap(px(10.))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .child(
                                                        div()
                                                            .text_size(px(crate::ui::theme::ft(13.)))
                                                            .font_weight(gpui::FontWeight::BOLD)
                                                            .text_color(colors::text_primary())
                                                            .child("Quick Connect / Pair Dual-URL Server"),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(crate::ui::theme::ft(11.)))
                                                            .text_color(colors::text_muted())
                                                            .child("Local prioritized • HTTPS fallback"),
                                                    ),
                                            )
                                            .when_some(self.connect_error.as_ref(), |c, err| {
                                                c.child(div().text_size(px(crate::ui::theme::ft(12.))).text_color(colors::red_light()).child(err.clone()))
                                            })
                                            .when(remote_plain_http, |c| {
                                                c.child(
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
                                            })
                                            .child(
                                                div()
                                                    .h(px(40.))
                                                    .px(px(12.))
                                                    .rounded(radii::control())
                                                    .bg(colors::surface())
                    .font_family(theme::interface_font())
                                                    .border_1()
                                                    .border_color(colors::border_medium())
                                                    .flex()
                                                    .items_center()
                                                    .child(div().flex_1().h_full().flex().items_center().child(self.conn_local_url.clone())),
                                            )
                                            .child(
                                                div()
                                                    .h(px(40.))
                                                    .px(px(12.))
                                                    .rounded(radii::control())
                                                    .bg(colors::surface())
                    .font_family(theme::interface_font())
                                                    .border_1()
                                                    .border_color(colors::border_subtle())
                                                    .flex()
                                                    .items_center()
                                                    .child(div().flex_1().h_full().flex().items_center().child(self.conn_remote_url.clone())),
                                            )
                                            .child(
                                                div()
                                                    .grid()
                                                    .grid_cols(2)
                                                    .gap(px(10.))
                                                    .child(
                                                        div()
                                                            .h(px(40.))
                                                            .px(px(12.))
                                                            .rounded(radii::control())
                                                            .bg(colors::surface())
                    .font_family(theme::interface_font())
                                                            .border_1()
                                                            .border_color(colors::border_medium())
                                                            .flex()
                                                            .items_center()
                                                            .child(div().flex_1().h_full().flex().items_center().child(self.conn_user.clone())),
                                                    )
                                                    .child(
                                                        div()
                                                            .h(px(40.))
                                                            .px(px(12.))
                                                            .rounded(radii::control())
                                                            .bg(colors::surface())
                    .font_family(theme::interface_font())
                                                            .border_1()
                                                            .border_color(colors::border_medium())
                                                            .flex()
                                                            .items_center()
                                                            .child(div().flex_1().h_full().flex().items_center().child(self.conn_pass.clone())),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .justify_end()
                                                    .child({
                                                        let conn_t = transitions::is_hover_animated("st-connect-btn");
                                                        div()
                                                            .id("st-connect-btn")
                                                            .relative()
                                                            .cursor(CursorStyle::PointingHand)
                                                            .px(px(18.))
                                                            .py(px(8.))
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .text_size(px(crate::ui::theme::ft(12.)))
                                                            .font_weight(gpui::FontWeight::EXTRA_BOLD)
                                                            .text_color(colors::on_accent())
                                                            .on_hover(|hovered, window, cx| {
                                                                transitions::set_target(
                                                                    "st-connect-btn",
                                                                    if *hovered { 1.0 } else { 0.0 },
                                                                    175,
                                                                    window,
                                                                    cx,
                                                                );
                                                            })
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.connect_server(cx);
                                                            }))
                                                            .child(hover_pill_layer(
                                                                conn_t,
                                                                1.8 * ui_scale,
                                                                radii::pill(),
                                                                lerp_hsla(
                                                                    colors::accent(),
                                                                    colors::accent_hover(),
                                                                    conn_t,
                                                                ),
                                                                colors::accent(),
                                                                colors::hover_glow(),
                                                                0.34,
                                                            ))
                                                            .child(if self.is_connecting { "Connecting..." } else { "Connect & Switch" })
                                                    }),
                                            ),
                                    ),
                                SettingsTab::Preferences => body
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(10.))
                                            .child(
                                                div()
                                                    .text_size(px(crate::ui::theme::ft(12.)))
                                                    .font_weight(gpui::FontWeight::BOLD)
                                                    .text_color(colors::text_muted())
                                                    .child("PREFERRED AUDIO LANGUAGE"),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_wrap()
                                                    .gap(px(8.))
                                                    .children(AUDIO_LANGS.iter().map(|(code, label)| {
                                                        let active = prefs.preferred_audio_language == *code;
                                                        let c_str = (*code).to_string();
                                                        option_pill(
                                                            SharedString::from(format!("st-aud-{}", code)),
                                                            label,
                                                            active,
                                                            ui_scale,
                                                            cx.listener(move |this, _, _, cx| {
                                                                 this.app_state.update(cx, |s, cx| {
                                                                    s.media_prefs.preferred_audio_language = c_str.clone();
                                                                    s.save_media_prefs();
                                                                    cx.notify();
                                                                });
                                                                this.flash_saved(cx);
                                                            }),
                                                        )
                                                    })),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(10.))
                                            .child(
                                                div()
                                                    .text_size(px(crate::ui::theme::ft(12.)))
                                                    .font_weight(gpui::FontWeight::BOLD)
                                                    .text_color(colors::text_muted())
                                                    .child("DEFAULT SUBTITLE BEHAVIOR"),
                                            )
                                            .child(
                                                div()
                                                    .grid()
                                                    .grid_cols(3)
                                                    .gap(px(10.))
                                                    .child(sub_mode_card("off", "Off", "No subtitles by default", &prefs.default_subtitle_mode, cx))
                                                    .child(sub_mode_card("forced", "Forced Only", "Signs & foreign dialogue", &prefs.default_subtitle_mode, cx))
                                                    .child(sub_mode_card("always", "Always On", "Full subtitles automatically", &prefs.default_subtitle_mode, cx)),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(10.))
                                            .child(
                                                div()
                                                    .text_size(px(crate::ui::theme::ft(12.)))
                                                    .font_weight(gpui::FontWeight::BOLD)
                                                    .text_color(colors::text_muted())
                                                    .child("PREFERRED SUBTITLE LANGUAGE"),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_wrap()
                                                    .gap(px(8.))
                                                    .children(SUB_LANGS.iter().map(|(code, label)| {
                                                        let active = prefs.preferred_subtitle_language == *code;
                                                        let c_str = (*code).to_string();
                                                        option_pill(
                                                            SharedString::from(format!("st-sub-{}", code)),
                                                            label,
                                                            active,
                                                            ui_scale,
                                                            cx.listener(move |this, _, _, cx| {
                                                                this.app_state.update(cx, |s, cx| {
                                                                    s.media_prefs.preferred_subtitle_language = c_str.clone();
                                                                    s.save_media_prefs();
                                                                    cx.notify();
                                                                });
                                                                this.flash_saved(cx);
                                                            }),
                                                        )
                                                    })),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(10.))
                                            .child(
                                                div()
                                                    .text_size(px(crate::ui::theme::ft(12.)))
                                                    .font_weight(gpui::FontWeight::BOLD)
                                                    .text_color(colors::text_muted())
                                                    .child("INTROS"),
                                            )
                                            .child(
                                                div()
                                                    .grid()
                                                    .grid_cols(2)
                                                    .gap(px(10.))
                                                    .child(intro_mode_card(false, "Ask to Skip", "Show a Skip Intro button", prefs.auto_skip_intros, cx))
                                                    .child(intro_mode_card(true, "Skip Automatically", "Jump straight past intros", prefs.auto_skip_intros, cx)),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(crate::ui::theme::ft(11.)))
                                                    .text_color(colors::text_muted())
                                                    .child("Uses the intro timestamps your server provides, for example from the Intro Skipper plugin. Applies to the built-in player. When you skip an intro yourself, CrustyFin asks whether to skip that show's intros automatically."),
                                            )
                                            .when(!prefs.series_intro_choices.is_empty(), |col| {
                                                let mut shows: Vec<_> = prefs
                                                    .series_intro_choices
                                                    .iter()
                                                    .map(|(id, c)| (id.clone(), c.clone()))
                                                    .collect();
                                                shows.sort_by_key(|(_, c)| c.series_name.to_lowercase());
                                                col.child(
                                                    div()
                                                        .mt(px(6.))
                                                        .text_size(px(crate::ui::theme::ft(12.)))
                                                        .font_weight(gpui::FontWeight::BOLD)
                                                        .text_color(colors::text_muted())
                                                        .child("SHOWS WITH THEIR OWN SETTING"),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_col()
                                                        .gap(px(6.))
                                                        .children(shows.into_iter().map(|(series_id, choice)| {
                                                            series_intro_row(series_id, choice, ui_scale, cx).into_any_element()
                                                        })),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(10.))
                                            .child(
                                                div()
                                                    .text_size(px(crate::ui::theme::ft(12.)))
                                                    .font_weight(gpui::FontWeight::BOLD)
                                                    .text_color(colors::text_muted())
                                                    .child("NEXT EPISODE"),
                                            )
                                            .child(
                                                div()
                                                    .grid()
                                                    .grid_cols(2)
                                                    .gap(px(10.))
                                                    .child(next_episode_card(true, "Play Automatically", "Count down during the credits, then play it", prefs.auto_play_next, cx))
                                                    .child(next_episode_card(false, "Stop After Episode", "Offer the next episode without playing it", prefs.auto_play_next, cx)),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(crate::ui::theme::ft(11.)))
                                                    .text_color(colors::text_muted())
                                                    .child("Applies to the built-in player. Up next appears when the credits start (if your server has their timestamps) or near the end. Press N or the next button to skip ahead any time."),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(10.))
                                            .child(
                                                div()
                                                    .text_size(px(crate::ui::theme::ft(12.)))
                                                    .font_weight(gpui::FontWeight::BOLD)
                                                    .text_color(colors::text_muted())
                                                    .child("UNIFIED LIBRARY: WATCHED STATE"),
                                            )
                                            .child(
                                                div()
                                                    .grid()
                                                    .grid_cols(2)
                                                    .gap(px(10.))
                                                    .child(sync_card(SyncChoice::Watched, true, "Sync Across Servers", "Marking a title watched marks it on every server that has it", fed_sync_watched, cx))
                                                    .child(sync_card(SyncChoice::Watched, false, "Each Server Separately", "Only the server you watched on is updated", fed_sync_watched, cx)),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(crate::ui::theme::ft(11.)))
                                                    .text_color(colors::text_muted())
                                                    .child("Resume positions always stay with the copy you played. Separate copies on the same server share watched and favorite changes."),
                                            )
                                            .child(div()
                                                .text_size(px(crate::ui::theme::ft(12.)))
                                                .font_weight(gpui::FontWeight::BOLD)
                                                .text_color(colors::text_muted())
                                                .child("UNIFIED LIBRARY · FAVORITES"))
                                            .child(div().grid().grid_cols(2).gap(px(10.))
                                                .child(sync_card(SyncChoice::Favorites, true, "Sync Across Servers", "Change favorites on every linked server that has this title", fed_sync_favorites, cx))
                                                .child(sync_card(SyncChoice::Favorites, false, "Each Server Separately", "Change favorites on the selected version’s server", fed_sync_favorites, cx))),
                                        ),
                                SettingsTab::HomeLayout => {
                                    let sec_count = home_prefs.sections.len();
                                    let cur_scale = home_prefs.ui_scale;
                                    let scale_pct = (ui_scale * 100.0).round() as i32;
                                    body
                                        // 1. Per-User Homepage Sections & Drag-and-Drop Reordering
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap(px(metrics.s(10.)))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .flex_col()
                                                                .gap(px(metrics.s(2.)))
                                                                .child(
                                                                    div()
                                                                        .text_size(px(metrics.t(12.)))
                                                                        .font_weight(gpui::FontWeight::BOLD)
                                                                        .text_color(colors::text_muted())
                                                                        .child(format!(
                                                                            "HOMEPAGE LAYOUT — {}",
                                                                            profile_label.to_uppercase()
                                                                        )),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .text_size(px(metrics.t(11.)))
                                                                        .text_color(colors::text_subtle())
                                                                        .child("Drag cards to reorder or toggle visibility"),
                                                                ),
                                                        )
                                                        .child({
                                                            let rst_t =
                                                                transitions::is_hover_animated("st-home-reset");
                                                            div()
                                                                .id("st-home-reset")
                                                                .relative()
                                                                .cursor(CursorStyle::PointingHand)
                                                                .px(px(metrics.s(11.)))
                                                                .py(px(metrics.s(5.)))
                                                                .flex()
                                                                .items_center()
                                                                .gap(px(metrics.s(5.)))
                                                                .text_size(px(metrics.t(11.)))
                                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                                .text_color(lerp_hsla(
                                                                    colors::text_secondary(),
                                                                    colors::text_primary(),
                                                                    rst_t,
                                                                ))
                                                                .on_hover(|hovered, window, cx| {
                                                                    transitions::set_target(
                                                                        "st-home-reset",
                                                                        if *hovered { 1.0 } else { 0.0 },
                                                                        170,
                                                                        window,
                                                                        cx,
                                                                    );
                                                                })
                                                                .on_click(cx.listener(|this, _, _, cx| {
                                                                    this.app_state.update(cx, |s, cx| {
                                                                        s.reset_home_prefs(cx);
                                                                    });
                                                                    this.flash_saved(cx);
                                                                }))
                                                                .child(hover_pill_layer(
                                                                    rst_t,
                                                                    1.5 * ui_scale,
                                                                    radii::pill(),
                                                                    lerp_hsla(
                                                                        colors::pill_surface(),
                                                                        colors::pill_hover(),
                                                                        rst_t,
                                                                    ),
                                                                    lerp_hsla(
                                                                        colors::border_subtle(),
                                                                        colors::border_strong(),
                                                                        rst_t,
                                                                    ),
                                                                    colors::hover_glow(),
                                                                    0.20,
                                                                ))
                                                                .child(icon(
                                                                    IconName::RotateCw,
                                                                    metrics.s(11.),
                                                                    lerp_hsla(
                                                                        colors::text_muted(),
                                                                        colors::text_primary(),
                                                                        rst_t,
                                                                    ),
                                                                ))
                                                                .child("Reset Default")
                                                        }),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_col()
                                                        .gap(px(metrics.s(8.)))
                                                        .children(home_prefs.sections.iter().enumerate().map(|(idx, sec)| {
                                                            let kind = sec.kind;
                                                            let enabled = sec.enabled;
                                                            let can_up = idx > 0;
                                                            let can_down = idx + 1 < sec_count;
                                                            let id_key = match kind {
                                                                HomeSectionKind::HeroSpotlight => "hero",
                                                                HomeSectionKind::ContinueWatching => "cw",
                                                                HomeSectionKind::RecentlyAddedMovies => "rec-mov",
                                                                HomeSectionKind::RecentlyAddedShows => "rec-shw",
                                                                HomeSectionKind::RecentlyAddedAll => "rec-all",
                                                                HomeSectionKind::NextUpEpisodes => "nextup",
                                                            };
                                                            let grip_dot = || {
                                                                div()
                                                                    .size(px(metrics.s(3.)))
                                                                    .rounded(radii::pill())
                                                                    .bg(colors::text_subtle())
                                                            };

                                                            div()
                                                                .id(SharedString::from(format!("st-hsec-{}", id_key)))
                                                                .cursor(CursorStyle::OpenHand)
                                                                .px(px(metrics.s(14.)))
                                                                .py(px(metrics.s(11.)))
                                                                .rounded(radii::control())
                                                                .bg(if enabled {
                                                                    colors::ink_alpha(0.05)
                                                                } else {
                                                                    colors::modal_wizard()
                                                                })
                                                                .border_1()
                                                                .border_color(if enabled {
                                                                    colors::border_medium()
                                                                } else {
                                                                    colors::border_faint()
                                                                })
                                                                .hover(|s| s.border_color(colors::border_strong()))
                                                                .on_drag(
                                                                    DraggedHomeSection { index: idx, kind },
                                                                    move |dragged, _pos, _window, cx| {
                                                                        cx.new(|_| DragHomeSectionGhost {
                                                                            index: dragged.index,
                                                                            kind: dragged.kind,
                                                                            scale: ui_scale,
                                                                        })
                                                                    },
                                                                )
                                                                .drag_over::<DraggedHomeSection>(|style, _, _, _| {
                                                                    style
                                                                        .bg(colors::emerald_tint())
                                                                        .border_color(colors::emerald_light())
                                                                })
                                                                .on_drop::<DraggedHomeSection>(cx.listener(
                                                                    move |this, dragged: &DraggedHomeSection, _, cx| {
                                                                        this.app_state.update(cx, |s, cx| {
                                                                            s.move_home_section_to(dragged.index, idx, cx);
                                                                        });
                                                                        this.flash_saved(cx);
                                                                    },
                                                                ))
                                                                .flex()
                                                                .items_center()
                                                                .justify_between()
                                                                .gap(px(metrics.s(12.)))
                                                                .child(
                                                                    div()
                                                                        .flex_1()
                                                                        .min_w_0()
                                                                        .flex()
                                                                        .items_center()
                                                                        .gap(px(metrics.s(11.)))
                                                                        // 2x3 drag handle grip dots
                                                                        .child(
                                                                            div()
                                                                                .flex_shrink_0()
                                                                                .flex()
                                                                                .flex_col()
                                                                                .gap(px(metrics.s(2.5)))
                                                                                .child(
                                                                                    div()
                                                                                        .flex()
                                                                                        .gap(px(metrics.s(2.5)))
                                                                                        .child(grip_dot())
                                                                                        .child(grip_dot()),
                                                                                )
                                                                                .child(
                                                                                    div()
                                                                                        .flex()
                                                                                        .gap(px(metrics.s(2.5)))
                                                                                        .child(grip_dot())
                                                                                        .child(grip_dot()),
                                                                                )
                                                                                .child(
                                                                                    div()
                                                                                        .flex()
                                                                                        .gap(px(metrics.s(2.5)))
                                                                                        .child(grip_dot())
                                                                                        .child(grip_dot()),
                                                                                ),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .flex_shrink_0()
                                                                                .size(px(metrics.s(26.)))
                                                                                .rounded(radii::pill())
                                                                                .bg(colors::pill_surface())
                                                                                .flex()
                                                                                .items_center()
                                                                                .justify_center()
                                                                                .font_family(theme::FONT_MONO)
                                                                                .text_size(px(metrics.t(11.)))
                                                                                .font_weight(gpui::FontWeight::BOLD)
                                                                                .text_color(colors::text_muted())
                                                                                .child(format!("{}", idx + 1)),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .flex_1()
                                                                                .min_w_0()
                                                                                .flex()
                                                                                .flex_col()
                                                                                .gap(px(metrics.s(2.)))
                                                                                .child(
                                                                                    div()
                                                                                        .text_size(px(metrics.t(13.)))
                                                                                        .font_weight(gpui::FontWeight::BOLD)
                                                                                        .text_color(if enabled {
                                                                                            colors::text_primary()
                                                                                        } else {
                                                                                            colors::text_muted()
                                                                                        })
                                                                                        .child(kind.label()),
                                                                                )
                                                                                .child(
                                                                                    div()
                                                                                        .text_size(px(metrics.t(11.)))
                                                                                        .text_color(colors::text_subtle())
                                                                                        .child(kind.description()),
                                                                                ),
                                                                        ),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .flex_shrink_0()
                                                                        .flex()
                                                                        .items_center()
                                                                        .gap(px(metrics.s(6.)))
                                                                        .child({
                                                                            let up_key = format!("st-hsec-up-{}", id_key);
                                                                            let up_key_h = up_key.clone();
                                                                            let up_t = if can_up {
                                                                                transitions::is_hover_animated(&up_key)
                                                                            } else {
                                                                                0.0
                                                                            };
                                                                            div()
                                                                                .id(SharedString::from(up_key))
                                                                                .relative()
                                                                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                                                                .size(px(metrics.s(28.)))
                                                                                .flex()
                                                                                .items_center()
                                                                                .justify_center()
                                                                                .font_family(theme::FONT_MONO)
                                                                                .text_size(px(metrics.t(12.)))
                                                                                .text_color(if can_up {
                                                                                    colors::text_primary()
                                                                                } else {
                                                                                    colors::text_subtle()
                                                                                })
                                                                                .when(can_up, |d| {
                                                                                    d.cursor(CursorStyle::PointingHand)
                                                                                        .on_hover(move |hovered, window, cx| {
                                                                                            transitions::set_target(
                                                                                                &up_key_h,
                                                                                                if *hovered { 1.0 } else { 0.0 },
                                                                                                165,
                                                                                                window,
                                                                                                cx,
                                                                                            );
                                                                                        })
                                                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                                                            this.app_state.update(cx, |s, cx| {
                                                                                                s.move_home_section(idx, -1, cx);
                                                                                            });
                                                                                            this.flash_saved(cx);
                                                                                        }))
                                                                                })
                                                                                .child(hover_pill_layer(
                                                                                    up_t,
                                                                                    1.2 * ui_scale,
                                                                                    px(metrics.s(8.)),
                                                                                    lerp_hsla(
                                                                                        colors::pill_surface(),
                                                                                        colors::pill_hover(),
                                                                                        up_t,
                                                                                    ),
                                                                                    lerp_hsla(
                                                                                        colors::border_subtle(),
                                                                                        colors::border_strong(),
                                                                                        up_t,
                                                                                    ),
                                                                                    colors::hover_glow(),
                                                                                    0.20,
                                                                                ))
                                                                                .child("↑")
                                                                        })
                                                                        .child({
                                                                            let dn_key = format!("st-hsec-dn-{}", id_key);
                                                                            let dn_key_h = dn_key.clone();
                                                                            let dn_t = if can_down {
                                                                                transitions::is_hover_animated(&dn_key)
                                                                            } else {
                                                                                0.0
                                                                            };
                                                                            div()
                                                                                .id(SharedString::from(dn_key))
                                                                                .relative()
                                                                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                                                                .size(px(metrics.s(28.)))
                                                                                .flex()
                                                                                .items_center()
                                                                                .justify_center()
                                                                                .font_family(theme::FONT_MONO)
                                                                                .text_size(px(metrics.t(12.)))
                                                                                .text_color(if can_down {
                                                                                    colors::text_primary()
                                                                                } else {
                                                                                    colors::text_subtle()
                                                                                })
                                                                                .when(can_down, |d| {
                                                                                    d.cursor(CursorStyle::PointingHand)
                                                                                        .on_hover(move |hovered, window, cx| {
                                                                                            transitions::set_target(
                                                                                                &dn_key_h,
                                                                                                if *hovered { 1.0 } else { 0.0 },
                                                                                                165,
                                                                                                window,
                                                                                                cx,
                                                                                            );
                                                                                        })
                                                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                                                            this.app_state.update(cx, |s, cx| {
                                                                                                s.move_home_section(idx, 1, cx);
                                                                                            });
                                                                                            this.flash_saved(cx);
                                                                                        }))
                                                                                })
                                                                                .child(hover_pill_layer(
                                                                                    dn_t,
                                                                                    1.2 * ui_scale,
                                                                                    px(metrics.s(8.)),
                                                                                    lerp_hsla(
                                                                                        colors::pill_surface(),
                                                                                        colors::pill_hover(),
                                                                                        dn_t,
                                                                                    ),
                                                                                    lerp_hsla(
                                                                                        colors::border_subtle(),
                                                                                        colors::border_strong(),
                                                                                        dn_t,
                                                                                    ),
                                                                                    colors::hover_glow(),
                                                                                    0.20,
                                                                                ))
                                                                                .child("↓")
                                                                        })
                                                                        .child({
                                                                            let tog_key = format!("st-hsec-tog-{}", id_key);
                                                                            let tog_key_h = tog_key.clone();
                                                                            let tog_t = transitions::is_hover_animated(&tog_key);
                                                                            div()
                                                                                .id(SharedString::from(tog_key))
                                                                                .relative()
                                                                                .cursor(CursorStyle::PointingHand)
                                                                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                                                                .px(px(metrics.s(12.)))
                                                                                .py(px(metrics.s(5.)))
                                                                                .flex()
                                                                                .items_center()
                                                                                .justify_center()
                                                                                .text_size(px(metrics.t(11.)))
                                                                                .font_weight(gpui::FontWeight::BOLD)
                                                                                .text_color(if enabled {
                                                                                    colors::emerald_light()
                                                                                } else {
                                                                                    lerp_hsla(colors::text_muted(), colors::text_primary(), tog_t)
                                                                                })
                                                                                .on_hover(move |hovered, window, cx| {
                                                                                    transitions::set_target(
                                                                                        &tog_key_h,
                                                                                        if *hovered { 1.0 } else { 0.0 },
                                                                                        165,
                                                                                        window,
                                                                                        cx,
                                                                                    );
                                                                                })
                                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                                    this.app_state.update(cx, |s, cx| {
                                                                                        s.set_home_section_enabled(kind, !enabled, cx);
                                                                                    });
                                                                                    this.flash_saved(cx);
                                                                                }))
                                                                                .child(hover_pill_layer(
                                                                                    tog_t,
                                                                                    1.5 * ui_scale,
                                                                                    radii::pill(),
                                                                                    if enabled {
                                                                                        lerp_hsla(
                                                                                            colors::emerald_tint(),
                                                                                            colors::with_alpha(colors::emerald(), 0.21),
                                                                                            tog_t,
                                                                                        )
                                                                                    } else {
                                                                                        lerp_hsla(
                                                                                            colors::pill_surface(),
                                                                                            colors::pill_hover(),
                                                                                            tog_t,
                                                                                        )
                                                                                    },
                                                                                    if enabled {
                                                                                        colors::emerald_border()
                                                                                    } else {
                                                                                        lerp_hsla(
                                                                                            colors::border_subtle(),
                                                                                            colors::border_strong(),
                                                                                            tog_t,
                                                                                        )
                                                                                    },
                                                                                    if enabled {
                                                                                        colors::emerald_light()
                                                                                    } else {
                                                                                        colors::hover_glow()
                                                                                    },
                                                                                    if enabled { 0.28 } else { 0.18 },
                                                                                ))
                                                                                .child(if enabled { "Visible" } else { "Hidden" })
                                                                        }),
                                                                )
                                                        })),
                                                ),
                                        )
                                        // 2. Display Resolution Scaling
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap(px(metrics.s(10.)))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .child(
                                                            div()
                                                                .text_size(px(metrics.t(12.)))
                                                                .font_weight(gpui::FontWeight::BOLD)
                                                                .text_color(colors::text_muted())
                                                                .child("DISPLAY RESOLUTION SCALING"),
                                                        )
                                                        .child(
                                                            div()
                                                                .font_family(theme::FONT_MONO)
                                                                .text_size(px(metrics.t(11.)))
                                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                                .text_color(colors::emerald_light())
                                                                .child(format!("Active: {}%", scale_pct)),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_wrap()
                                                        .gap(px(metrics.s(8.)))
                                                        .children(UiScaleMode::all().iter().copied().map(|mode| {
                                                            let active = cur_scale == mode;
                                                            let id_s = match mode {
                                                                UiScaleMode::Auto => "st-scale-auto",
                                                                UiScaleMode::Compact => "st-scale-compact",
                                                                UiScaleMode::Standard => "st-scale-std",
                                                                UiScaleMode::Large => "st-scale-large",
                                                                UiScaleMode::ExtraLarge => "st-scale-xl",
                                                            };
                                                            option_pill(
                                                                id_s.into(),
                                                                mode.label(),
                                                                active,
                                                                ui_scale,
                                                                cx.listener(move |this, _, _, cx| {
                                                                    this.app_state.update(cx, |s, cx| {
                                                                        s.set_ui_scale(mode, cx);
                                                                    });
                                                                    this.flash_saved(cx);
                                                                }),
                                                            )
                                                        })),
                                                ),
                                        )
                                        // 2b. Independent Font Size Scaling
                                        .child({
                                            let cur_font = home_prefs.font_scale;
                                            let font_pct = (cur_font.factor() * 100.0).round() as i32;
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap(px(metrics.s(10.)))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .child(
                                                            div()
                                                                .text_size(px(metrics.t(12.)))
                                                                .font_weight(gpui::FontWeight::BOLD)
                                                                .text_color(colors::text_muted())
                                                                .child("FONT SIZE SCALING"),
                                                        )
                                                        .child(
                                                            div()
                                                                .font_family(theme::FONT_MONO)
                                                                .text_size(px(metrics.t(11.)))
                                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                                .text_color(colors::emerald_light())
                                                                .child(format!("Text: {}%", font_pct)),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(metrics.t(11.)))
                                                        .text_color(colors::text_subtle())
                                                        .child("Scale reading & label sizes independently without enlarging cards, nav bars, or grid columns."),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_wrap()
                                                        .gap(px(metrics.s(8.)))
                                                        .children(FontScaleMode::all().iter().copied().map(|mode| {
                                                            let active = cur_font == mode;
                                                            let id_s = match mode {
                                                                FontScaleMode::Default => "st-fscale-default",
                                                                FontScaleMode::Medium => "st-fscale-medium",
                                                                FontScaleMode::Large => "st-fscale-large",
                                                                FontScaleMode::ExtraLarge => "st-fscale-xl",
                                                            };
                                                            option_pill(
                                                                id_s.into(),
                                                                mode.label(),
                                                                active,
                                                                ui_scale,
                                                                cx.listener(move |this, _, _, cx| {
                                                                    this.app_state.update(cx, |s, cx| {
                                                                        s.set_font_scale(mode, cx);
                                                                    });
                                                                    this.flash_saved(cx);
                                                                }),
                                                            )
                                                        })),
                                                )
                                        })
                                        // Hero & Details Backdrop Height Sliders
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap(px(metrics.s(10.)))
                                                .child(
                                                    div()
                                                        .text_size(px(metrics.t(12.)))
                                                        .font_weight(gpui::FontWeight::BOLD)
                                                        .text_color(colors::text_muted())
                                                        .child("HERO & BACKDROP HEIGHT"),
                                                )
                                                .child(
                                                    div()
                                                        .p(px(metrics.s(14.)))
                                                        .rounded(radii::control())
                                                        .bg(colors::modal_wizard())
                                                        .border_1()
                                                        .border_color(colors::border_subtle())
                                                        .flex()
                                                        .flex_col()
                                                        .gap(px(metrics.s(12.)))
                                                        .child(self.render_hero_height_slider_row(
                                                            "st-home-hero",
                                                            "Home hero height",
                                                            "Adjust the height of the Spotlight hero banner on Home.",
                                                            home_prefs.home_hero_height_pct,
                                                            ThemeSlider::HomeHeroHeight,
                                                            self.home_hero_slider_bounds.clone(),
                                                            &metrics,
                                                            cx,
                                                        ))
                                                        .child(div().h(px(1.)).bg(colors::border_faint()))
                                                        .child(self.render_hero_height_slider_row(
                                                            "st-details-hero",
                                                            "Details backdrop height",
                                                            "Independently scale the header backdrop on Movie, Series, and Episode pages.",
                                                            home_prefs.details_hero_height_pct,
                                                            ThemeSlider::DetailsHeroHeight,
                                                            self.details_hero_slider_bounds.clone(),
                                                            &metrics,
                                                            cx,
                                                        )),
                                                ),
                                        )
                                        // 3. Top Bar Collections
                                        .child(self.render_top_bar_collections_section(ui_scale, &metrics, cx))
                                        // 4. Appearance & Color Scheming
                                        .child(self.render_appearance_section(ui_scale, &metrics, cx))
                                }
                                SettingsTab::Engine => {
                                    let mpv_status = self.mpv_status.clone();
                                    let mpv_latest = self.mpv_latest.clone();
                                    let mpv_has_update = mpv_latest
                                        .as_ref()
                                        .map(|r| mpv_runner::mpv_update_available(&mpv_status, r))
                                        .unwrap_or(false);
                                    let mpv_is_installed = mpv_status.path.is_some();
                                    let mpv_checking = self.mpv_checking;
                                    let mpv_installing = self.mpv_installing;
                                    let mpv_msg = self.mpv_msg.clone();
                                    let mpv_managed_dir = mpv_status.managed_dir.clone();

                                    let app_update = self.app_update.clone();
                                    let app_checking = self.app_checking;
                                    let app_installing = self.app_installing;
                                    let app_msg = self.app_msg.clone();
                                    let release_url = app_update
                                        .as_ref()
                                        .map(|u| u.release_url.clone())
                                        .unwrap_or_else(|| GITHUB_RELEASES_URL.to_string());
                                    let can_install_app = app_update
                                        .as_ref()
                                        .map(|u| u.update_available && u.asset_download_url.is_some())
                                        .unwrap_or(false);
                                    let app_update_tag = app_update
                                        .as_ref()
                                        .and_then(|u| u.latest_tag.clone())
                                        .unwrap_or_default();

                                    let libmpv_status = self.libmpv_status.clone();
                                    let libmpv_latest = self.libmpv_latest.clone();
                                    let libmpv_has_update = libmpv_latest
                                        .as_ref()
                                        .and_then(|r| {
                                            libmpv_status.version.as_deref().map(|v| {
                                                crate::backend::app_updater::is_newer_semver(&r.tag_name, v)
                                            })
                                        })
                                        .unwrap_or(false);
                                    let libmpv_ready = libmpv_status.available;
                                    let libmpv_checking = self.libmpv_checking;
                                    let libmpv_installing = self.libmpv_installing;
                                    let libmpv_msg = self.libmpv_msg.clone();
                                    let system_players = self.system_players.clone();
                                    let is_inbuilt_mode = mpv.playback_mode == PlaybackEngineMode::Inbuilt;

                                    body
                                    // Playback Mode Selector (Inbuilt Inside App vs Installed System Player)
                                    .child(
                                        div()
                                            .p(px(metrics.s(16.)))
                                            .rounded(radii::control())
                                            .bg(colors::modal_wizard())
                                            .border_1()
                                            .border_color(colors::border_subtle())
                                            .flex()
                                            .flex_col()
                                            .gap(px(metrics.s(12.)))
                                            .child(
                                                div()
                                                    .text_size(px(metrics.t(12.)))
                                                    .font_weight(gpui::FontWeight::BOLD)
                                                    .text_color(colors::text_muted())
                                                    .child("PLAYBACK PLAYER MODE"),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_wrap()
                                                    .gap(px(metrics.s(8.)))
                                                    .child(option_pill(
                                                        "st-mode-inbuilt".into(),
                                                        "Inbuilt Player (Inside Window)",
                                                        is_inbuilt_mode,
                                                        ui_scale,
                                                        cx.listener(|this, _, _, cx| {
                                                            this.app_state.update(cx, |s, cx| {
                                                                s.mpv_settings.playback_mode = PlaybackEngineMode::Inbuilt;
                                                                let _ = s.cache.set_mpv_settings(&s.mpv_settings);
                                                                cx.notify();
                                                            });
                                                            this.flash_saved(cx);
                                                        }),
                                                    ))
                                                    .child(option_pill(
                                                        "st-mode-external".into(),
                                                        "System / External Player",
                                                        !is_inbuilt_mode,
                                                        ui_scale,
                                                        cx.listener(|this, _, _, cx| {
                                                            this.system_players = mpv_runner::detect_system_players();
                                                            this.app_state.update(cx, |s, cx| {
                                                                s.mpv_settings.playback_mode = PlaybackEngineMode::External;
                                                                let _ = s.cache.set_mpv_settings(&s.mpv_settings);
                                                                cx.notify();
                                                            });
                                                            this.flash_saved(cx);
                                                        }),
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(metrics.t(11.)))
                                                    .text_color(colors::text_muted())
                                                    .child(if is_inbuilt_mode {
                                                        "Streams video directly inside the CrustyFin window using libmpv with integrated seek, audio, and subtitle controls."
                                                    } else {
                                                        "Launches an external player installed on your machine (MPV, VLC, MPC-HC, PotPlayer, IINA, or a custom binary)."
                                                    }),
                                            )
                                            .when(!is_inbuilt_mode, |card| {
                                                let ext_id = mpv.external_player_id.clone();
                                                let custom_selected = ext_id.eq_ignore_ascii_case("custom");
                                                card.child(
                                                    div()
                                                        .pt(px(metrics.s(4.)))
                                                        .flex()
                                                        .flex_col()
                                                        .gap(px(metrics.s(8.)))
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .justify_between()
                                                                .child(
                                                                    div()
                                                                        .text_size(px(metrics.t(11.)))
                                                                        .font_weight(gpui::FontWeight::BOLD)
                                                                        .text_color(colors::text_muted())
                                                                        .child(format!(
                                                                            "INSTALLED SYSTEM PLAYERS ({} FOUND)",
                                                                            system_players.len()
                                                                        )),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .id("st-sys-rescan")
                                                                        .cursor(CursorStyle::PointingHand)
                                                                        .px(px(metrics.s(9.)))
                                                                        .py(px(metrics.s(3.)))
                                                                        .rounded(radii::pill())
                                                                        .bg(colors::pill_surface())
                                                                        .border_1()
                                                                        .border_color(colors::border_subtle())
                                                                        .text_size(px(metrics.t(10.5)))
                                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                                        .text_color(colors::text_secondary())
                                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                                            this.rescan_system_players(cx);
                                                                        }))
                                                                        .child("Rescan"),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .flex_wrap()
                                                                .gap(px(metrics.s(8.)))
                                                                .child(option_pill(
                                                                    "st-ext-auto".into(),
                                                                    "Auto (Prefer MPV)",
                                                                    ext_id.eq_ignore_ascii_case("auto") || ext_id.is_empty(),
                                                                    ui_scale,
                                                                    cx.listener(|this, _, _, cx| {
                                                                        this.app_state.update(cx, |s, cx| {
                                                                            s.mpv_settings.external_player_id = "auto".into();
                                                                            let _ = s.cache.set_mpv_settings(&s.mpv_settings);
                                                                            cx.notify();
                                                                        });
                                                                        this.flash_saved(cx);
                                                                    }),
                                                                ))
                                                                .children(system_players.into_iter().map(|p| {
                                                                    let active = ext_id.eq_ignore_ascii_case(&p.id);
                                                                    let pid = p.id.clone();
                                                                    let label = p.name;
                                                                    option_pill(
                                                                        SharedString::from(format!("st-ext-{}", pid)),
                                                                        label,
                                                                        active,
                                                                        ui_scale,
                                                                        cx.listener(move |this, _, _, cx| {
                                                                            let id_c = pid.clone();
                                                                            this.app_state.update(cx, |s, cx| {
                                                                                s.mpv_settings.external_player_id = id_c;
                                                                                let _ = s.cache.set_mpv_settings(&s.mpv_settings);
                                                                                cx.notify();
                                                                            });
                                                                            this.flash_saved(cx);
                                                                        }),
                                                                    )
                                                                }))
                                                                .child(option_pill(
                                                                    "st-ext-custom".into(),
                                                                    "Custom Executable",
                                                                    custom_selected,
                                                                    ui_scale,
                                                                    cx.listener(|this, _, _, cx| {
                                                                        this.app_state.update(cx, |s, cx| {
                                                                            s.mpv_settings.external_player_id = "custom".into();
                                                                            let _ = s.cache.set_mpv_settings(&s.mpv_settings);
                                                                            cx.notify();
                                                                        });
                                                                        this.flash_saved(cx);
                                                                    }),
                                                                )),
                                                        )
                                                        .when(custom_selected, |col| {
                                                            col.child(
                                                                div()
                                                                    .pt(px(metrics.s(4.)))
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(metrics.s(8.)))
                                                                    .child(
                                                                        div()
                                                                            .flex_1()
                                                                            .h(px(metrics.s(34.)))
                                                                            .px(px(metrics.s(10.)))
                                                                            .rounded(radii::control())
                                                                            .bg(colors::surface())
                    .font_family(theme::interface_font())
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
                                                                                    .child(self.custom_player_input.clone()),
                                                                            ),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .id("st-ext-custom-save")
                                                                            .cursor(CursorStyle::PointingHand)
                                                                            .px(px(metrics.s(12.)))
                                                                            .py(px(metrics.s(7.)))
                                                                            .rounded(radii::pill())
                                                                            .bg(colors::accent())
                                                                            .hover(|s| s.bg(colors::accent_hover()))
                                                                            .text_size(px(metrics.t(11.)))
                                                                            .font_weight(gpui::FontWeight::BOLD)
                                                                            .text_color(colors::on_accent())
                                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                                this.save_custom_player_path(cx);
                                                                            }))
                                                                            .child("Save Path"),
                                                                    ),
                                                            )
                                                        }),
                                                )
                                            }),
                                    )
                                    // Inbuilt libmpv Engine Installer & Updater (only when Inbuilt mode is active)
                                    .when(is_inbuilt_mode, |body| {
                                        body.child(
                                        div()
                                            .p(px(metrics.s(16.)))
                                            .rounded(radii::control())
                                            .bg(colors::modal_wizard())
                                            .border_1()
                                            .border_color(if libmpv_ready {
                                                colors::border_subtle()
                                            } else {
                                                colors::amber_border()
                                            })
                                            .flex()
                                            .flex_col()
                                            .gap(px(metrics.s(10.)))
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_wrap()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(metrics.s(10.)))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(metrics.s(8.)))
                                                            .child(
                                                                div()
                                                                    .text_size(px(metrics.t(12.)))
                                                                    .font_weight(gpui::FontWeight::BOLD)
                                                                    .text_color(colors::text_muted())
                                                                    .child("INBUILT ENGINE (LIBMPV)"),
                                                            )
                                                            .child(
                                                                div()
                                                                    .px(px(metrics.s(8.)))
                                                                    .py(px(metrics.s(2.)))
                                                                    .rounded(radii::pill())
                                                                    .bg(if libmpv_ready {
                                                                        colors::emerald_tint()
                                                                    } else {
                                                                        colors::amber_tint()
                                                                    })
                                                                    .border_1()
                                                                    .border_color(if libmpv_ready {
                                                                        colors::emerald_border()
                                                                    } else {
                                                                        colors::amber_border()
                                                                    })
                                                                    .text_size(px(metrics.t(10.)))
                                                                    .font_weight(gpui::FontWeight::BOLD)
                                                                    .text_color(if libmpv_ready {
                                                                        colors::emerald_light()
                                                                    } else {
                                                                        colors::amber_light()
                                                                    })
                                                                    .child(if libmpv_ready {
                                                                        libmpv_status.source.label()
                                                                    } else {
                                                                        "Not Installed"
                                                                    }),
                                                            )
                                                            .when_some(libmpv_status.version.clone(), |r, ver| {
                                                                r.child(
                                                                    div()
                                                                        .font_family(theme::FONT_MONO)
                                                                        .text_size(px(metrics.t(11.)))
                                                                        .text_color(colors::text_primary())
                                                                        .child(ver),
                                                                )
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(metrics.s(8.)))
                                                            .child({
                                                                let primary_cta = !libmpv_ready || libmpv_has_update;
                                                                let lib_t = transitions::is_hover_animated("st-libmpv-install");
                                                                let btn_label = if libmpv_installing {
                                                                    "Installing..."
                                                                } else if !libmpv_ready {
                                                                    "Install Inbuilt Engine"
                                                                } else if libmpv_has_update {
                                                                    "Update Inbuilt"
                                                                } else {
                                                                    "Reinstall"
                                                                };
                                                                div()
                                                                    .id("st-libmpv-install")
                                                                    .relative()
                                                                    .cursor(CursorStyle::PointingHand)
                                                                    .px(px(metrics.s(12.)))
                                                                    .py(px(metrics.s(5.)))
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(metrics.s(6.)))
                                                                    .text_size(px(metrics.t(11.)))
                                                                    .font_weight(gpui::FontWeight::BOLD)
                                                                    .text_color(if primary_cta {
                                                                        colors::on_accent()
                                                                    } else {
                                                                        lerp_hsla(
                                                                            colors::text_secondary(),
                                                                            colors::text_primary(),
                                                                            lib_t,
                                                                        )
                                                                    })
                                                                    .on_hover(|hovered, window, cx| {
                                                                        transitions::set_target(
                                                                            "st-libmpv-install",
                                                                            if *hovered { 1.0 } else { 0.0 },
                                                                            170,
                                                                            window,
                                                                            cx,
                                                                        );
                                                                    })
                                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                                        this.install_or_update_libmpv(cx);
                                                                    }))
                                                                    .child(hover_pill_layer(
                                                                        lib_t,
                                                                        1.5 * ui_scale,
                                                                        radii::pill(),
                                                                        if primary_cta {
                                                                            colors::accent()
                                                                        } else {
                                                                            lerp_hsla(colors::pill_surface(), colors::pill_hover(), lib_t)
                                                                        },
                                                                        if primary_cta {
                                                                            colors::accent()
                                                                        } else {
                                                                            lerp_hsla(colors::border_subtle(), colors::border_strong(), lib_t)
                                                                        },
                                                                        colors::hover_glow(),
                                                                        if primary_cta { 0.30 } else { 0.20 },
                                                                    ))
                                                                    .child(icon(
                                                                        IconName::CloudDownload,
                                                                        metrics.s(12.),
                                                                        if primary_cta {
                                                                            colors::on_accent()
                                                                        } else {
                                                                            colors::text_muted()
                                                                        },
                                                                    ))
                                                                    .child(btn_label)
                                                            })
                                                            .child({
                                                                let chk_t = transitions::is_hover_animated("st-libmpv-check");
                                                                div()
                                                                    .id("st-libmpv-check")
                                                                    .relative()
                                                                    .cursor(CursorStyle::PointingHand)
                                                                    .px(px(metrics.s(10.)))
                                                                    .py(px(metrics.s(5.)))
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(metrics.s(5.)))
                                                                    .text_size(px(metrics.t(11.)))
                                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                                    .text_color(lerp_hsla(colors::text_secondary(), colors::text_primary(), chk_t))
                                                                    .on_hover(|hovered, window, cx| {
                                                                        transitions::set_target(
                                                                            "st-libmpv-check",
                                                                            if *hovered { 1.0 } else { 0.0 },
                                                                            170,
                                                                            window,
                                                                            cx,
                                                                        );
                                                                    })
                                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                                        this.check_libmpv_update(cx);
                                                                    }))
                                                                    .child(hover_pill_layer(
                                                                        chk_t,
                                                                        1.5 * ui_scale,
                                                                        radii::pill(),
                                                                        lerp_hsla(colors::pill_surface(), colors::pill_hover(), chk_t),
                                                                        lerp_hsla(colors::border_subtle(), colors::border_strong(), chk_t),
                                                                        colors::hover_glow(),
                                                                        0.20,
                                                                    ))
                                                                    .child(icon(IconName::RefreshCw, metrics.s(11.), colors::text_muted()))
                                                                    .child(if libmpv_checking { "Checking..." } else { "Check" })
                                                            }),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .font_family(theme::FONT_MONO)
                                                    .text_size(px(metrics.t(11.)))
                                                    .text_color(colors::text_muted())
                                                    .truncate()
                                                    .child(ellipsis(ellipsize_middle(
                                                        &match &libmpv_status.path {
                                                            Some(p) => format!("Library: {}", p),
                                                            None if mpv_runner::libmpv_package_hint().is_some() => {
                                                                "Not installed".to_string()
                                                            }
                                                            None => format!(
                                                                "Not installed — installs to {}",
                                                                libmpv_status.managed_dir.display()
                                                            ),
                                                        },
                                                        engine_card_path_chars(&metrics),
                                                    ))),
                                            )
                                            .when_some(libmpv_msg.or_else(|| {
                                                libmpv_latest.as_ref().map(|rel| {
                                                    let sz = rel
                                                        .size_bytes
                                                        .map(|b| format!(" ({:.1} MB)", b as f64 / 1_048_576.0))
                                                        .unwrap_or_default();
                                                    (
                                                        format!("Official build: {} — {}{}", rel.tag_name, rel.asset_name, sz),
                                                        false,
                                                    )
                                                })
                                            }), |c, (msg, is_err)| {
                                                c.child(
                                                    div()
                                                        .text_size(px(metrics.t(11.)))
                                                        .text_color(if is_err { colors::red_light() } else { colors::emerald_light() })
                                                        .child(msg),
                                                )
                                            }),
                                        )
                                    })
                                    // Managed MPV Engine Installer & Updater (only when External mode is active)
                                    .when(!is_inbuilt_mode, |body| {
                                        body.child(
                                        div()
                                            .p(px(metrics.s(16.)))
                                            .rounded(radii::control())
                                            .bg(colors::modal_wizard())
                                            .border_1()
                                            .border_color(if mpv_is_installed {
                                                colors::border_subtle()
                                            } else {
                                                colors::amber_border()
                                            })
                                            .flex()
                                            .flex_col()
                                            .gap(px(metrics.s(10.)))
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_wrap()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(metrics.s(10.)))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(metrics.s(8.)))
                                                            .child(
                                                                div()
                                                                    .text_size(px(metrics.t(12.)))
                                                                    .font_weight(gpui::FontWeight::BOLD)
                                                                    .text_color(colors::text_muted())
                                                                    .child("MPV CLI PLAYER (EXTERNAL)"),
                                                            )
                                                            .child(
                                                                div()
                                                                    .px(px(metrics.s(8.)))
                                                                    .py(px(metrics.s(2.)))
                                                                    .rounded(radii::pill())
                                                                    .bg(match mpv_status.source {
                                                                        MpvInstallSource::Managed
                                                                        | MpvInstallSource::Bundled => {
                                                                            colors::emerald_tint()
                                                                        }
                                                                        MpvInstallSource::System => {
                                                                            colors::pill_surface()
                                                                        }
                                                                        MpvInstallSource::NotFound => {
                                                                            colors::amber_tint()
                                                                        }
                                                                    })
                                                                    .border_1()
                                                                    .border_color(match mpv_status.source {
                                                                        MpvInstallSource::Managed
                                                                        | MpvInstallSource::Bundled => {
                                                                            colors::emerald_border()
                                                                        }
                                                                        MpvInstallSource::System => {
                                                                            colors::border_subtle()
                                                                        }
                                                                        MpvInstallSource::NotFound => {
                                                                            colors::amber_border()
                                                                        }
                                                                    })
                                                                    .text_size(px(metrics.t(10.)))
                                                                    .font_weight(gpui::FontWeight::BOLD)
                                                                    .text_color(match mpv_status.source {
                                                                        MpvInstallSource::Managed
                                                                        | MpvInstallSource::Bundled => {
                                                                            colors::emerald_light()
                                                                        }
                                                                        MpvInstallSource::System => {
                                                                            colors::text_secondary()
                                                                        }
                                                                        MpvInstallSource::NotFound => {
                                                                            colors::amber_light()
                                                                        }
                                                                    })
                                                                    .child(mpv_status.source.label()),
                                                            )
                                                            .when_some(mpv_status.version.clone(), |r, ver| {
                                                                r.child(
                                                                    div()
                                                                        .font_family(theme::FONT_MONO)
                                                                        .text_size(px(metrics.t(11.)))
                                                                        .text_color(colors::text_primary())
                                                                        .child(ver),
                                                                )
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(metrics.s(8.)))
                                                            .child({
                                                                let primary_cta = !mpv_is_installed || mpv_has_update;
                                                                let inst_t = transitions::is_hover_animated("st-mpv-install");
                                                                let btn_label = if mpv_installing {
                                                                    "Installing..."
                                                                } else if !mpv_is_installed {
                                                                    "Install MPV"
                                                                } else if mpv_has_update {
                                                                    "Update MPV"
                                                                } else {
                                                                    "Reinstall Managed"
                                                                };
                                                                div()
                                                                    .id("st-mpv-install")
                                                                    .relative()
                                                                    .cursor(CursorStyle::PointingHand)
                                                                    .px(px(metrics.s(12.)))
                                                                    .py(px(metrics.s(5.)))
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(metrics.s(6.)))
                                                                    .text_size(px(metrics.t(11.)))
                                                                    .font_weight(gpui::FontWeight::BOLD)
                                                                    .text_color(if primary_cta {
                                                                        colors::on_accent()
                                                                    } else {
                                                                        lerp_hsla(
                                                                            colors::text_secondary(),
                                                                            colors::text_primary(),
                                                                            inst_t,
                                                                        )
                                                                    })
                                                                    .on_hover(|hovered, window, cx| {
                                                                        transitions::set_target(
                                                                            "st-mpv-install",
                                                                            if *hovered { 1.0 } else { 0.0 },
                                                                            170,
                                                                            window,
                                                                            cx,
                                                                        );
                                                                    })
                                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                                        this.install_or_update_mpv(cx);
                                                                    }))
                                                                    .child(hover_pill_layer(
                                                                        inst_t,
                                                                        1.5 * ui_scale,
                                                                        radii::pill(),
                                                                        if primary_cta {
                                                                            lerp_hsla(
                                                                                colors::accent(),
                                                                                colors::accent_hover(),
                                                                                inst_t,
                                                                            )
                                                                        } else {
                                                                            lerp_hsla(
                                                                                colors::pill_surface(),
                                                                                colors::pill_hover(),
                                                                                inst_t,
                                                                            )
                                                                        },
                                                                        if primary_cta {
                                                                            colors::accent()
                                                                        } else {
                                                                            lerp_hsla(
                                                                                colors::border_subtle(),
                                                                                colors::border_strong(),
                                                                                inst_t,
                                                                            )
                                                                        },
                                                                        colors::hover_glow(),
                                                                        if primary_cta { 0.30 } else { 0.20 },
                                                                    ))
                                                                    .child(icon(
                                                                        IconName::CloudDownload,
                                                                        metrics.s(12.),
                                                                        if primary_cta {
                                                                            colors::on_accent()
                                                                        } else {
                                                                            lerp_hsla(
                                                                                colors::text_muted(),
                                                                                colors::text_primary(),
                                                                                inst_t,
                                                                            )
                                                                        },
                                                                    ))
                                                                    .child(btn_label)
                                                            })
                                                            .child({
                                                                let chk_t = transitions::is_hover_animated("st-mpv-check");
                                                                div()
                                                                    .id("st-mpv-check")
                                                                    .relative()
                                                                    .cursor(CursorStyle::PointingHand)
                                                                    .px(px(metrics.s(10.)))
                                                                    .py(px(metrics.s(5.)))
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(metrics.s(5.)))
                                                                    .text_size(px(metrics.t(11.)))
                                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                                    .text_color(lerp_hsla(
                                                                        colors::text_secondary(),
                                                                        colors::text_primary(),
                                                                        chk_t,
                                                                    ))
                                                                    .on_hover(|hovered, window, cx| {
                                                                        transitions::set_target(
                                                                            "st-mpv-check",
                                                                            if *hovered { 1.0 } else { 0.0 },
                                                                            170,
                                                                            window,
                                                                            cx,
                                                                        );
                                                                    })
                                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                                        this.check_mpv_update(cx);
                                                                    }))
                                                                    .child(hover_pill_layer(
                                                                        chk_t,
                                                                        1.5 * ui_scale,
                                                                        radii::pill(),
                                                                        lerp_hsla(
                                                                            colors::pill_surface(),
                                                                            colors::pill_hover(),
                                                                            chk_t,
                                                                        ),
                                                                        lerp_hsla(
                                                                            colors::border_subtle(),
                                                                            colors::border_strong(),
                                                                            chk_t,
                                                                        ),
                                                                        colors::hover_glow(),
                                                                        0.20,
                                                                    ))
                                                                    .child(icon(
                                                                        IconName::RefreshCw,
                                                                        metrics.s(11.),
                                                                        lerp_hsla(
                                                                            colors::text_muted(),
                                                                            colors::text_primary(),
                                                                            chk_t,
                                                                        ),
                                                                    ))
                                                                    .child(if mpv_checking { "Checking..." } else { "Check" })
                                                            })
                                                            .child({
                                                                let fld_t = transitions::is_hover_animated("st-mpv-folder");
                                                                let dir_open = mpv_managed_dir.clone();
                                                                div()
                                                                    .id("st-mpv-folder")
                                                                    .relative()
                                                                    .cursor(CursorStyle::PointingHand)
                                                                    .size(px(metrics.s(26.)))
                                                                    .flex()
                                                                    .items_center()
                                                                    .justify_center()
                                                                    .on_hover(|hovered, window, cx| {
                                                                        transitions::set_target(
                                                                            "st-mpv-folder",
                                                                            if *hovered { 1.0 } else { 0.0 },
                                                                            165,
                                                                            window,
                                                                            cx,
                                                                        );
                                                                    })
                                                                    .on_click(move |_, _, _| {
                                                                        let _ = app_updater::open_directory(&dir_open);
                                                                    })
                                                                    .child(hover_pill_layer(
                                                                        fld_t,
                                                                        1.3 * ui_scale,
                                                                        radii::pill(),
                                                                        lerp_hsla(
                                                                            colors::pill_surface(),
                                                                            colors::pill_hover(),
                                                                            fld_t,
                                                                        ),
                                                                        lerp_hsla(
                                                                            colors::border_subtle(),
                                                                            colors::border_strong(),
                                                                            fld_t,
                                                                        ),
                                                                        colors::hover_glow(),
                                                                        0.18,
                                                                    ))
                                                                    .child(icon(
                                                                        IconName::FolderTree,
                                                                        metrics.s(12.),
                                                                        lerp_hsla(
                                                                            colors::text_muted(),
                                                                            colors::text_primary(),
                                                                            fld_t,
                                                                        ),
                                                                    ))
                                                            }),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .font_family(theme::FONT_MONO)
                                                    .text_size(px(metrics.t(11.)))
                                                    .text_color(colors::text_muted())
                                                    .truncate()
                                                    .child(ellipsis(ellipsize_middle(
                                                        &match &mpv_status.path {
                                                            Some(p) => format!("Binary: {}", p),
                                                            None => format!(
                                                                "Not installed — will install to {}",
                                                                mpv_status.managed_dir.display()
                                                            ),
                                                        },
                                                        engine_card_path_chars(&metrics),
                                                    ))),
                                            )
                                            .when_some(mpv_msg.or_else(|| {
                                                mpv_latest.as_ref().map(|rel| {
                                                    let sz = rel
                                                        .size_bytes
                                                        .map(|b| format!(" ({:.1} MB)", b as f64 / 1_048_576.0))
                                                        .unwrap_or_default();
                                                    (
                                                        format!(
                                                            "Latest official build: {} — {}{}",
                                                            rel.tag_name, rel.asset_name, sz
                                                        ),
                                                        false,
                                                    )
                                                })
                                            }), |c, (msg, is_err)| {
                                                c.child(
                                                    div()
                                                        .text_size(px(metrics.t(11.)))
                                                        .text_color(if is_err {
                                                            colors::red_light()
                                                        } else if mpv_has_update {
                                                            colors::amber_light()
                                                        } else {
                                                            colors::emerald_light()
                                                        })
                                                        .child(msg),
                                                )
                                            }),
                                        )
                                    })
                                    // CrustyFin App Updater calling back to GitHub
                                    .child(
                                        div()
                                            .p(px(metrics.s(16.)))
                                            .rounded(radii::control())
                                            .bg(colors::modal_wizard())
                                            .border_1()
                                            .border_color(if can_install_app {
                                                colors::emerald_border()
                                            } else {
                                                colors::border_subtle()
                                            })
                                            .flex()
                                            .flex_col()
                                            .gap(px(metrics.s(10.)))
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_wrap()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(metrics.s(10.)))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(metrics.s(8.)))
                                                            .child(app_logo(metrics.s(22.)))
                                                            .child(
                                                                div()
                                                                    .text_size(px(metrics.t(12.)))
                                                                    .font_weight(gpui::FontWeight::BOLD)
                                                                    .text_color(colors::text_muted())
                                                                    .child("CRUSTYFIN APP UPDATES"),
                                                            )
                                                            .child(
                                                                div()
                                                                    .px(px(metrics.s(8.)))
                                                                    .py(px(metrics.s(2.)))
                                                                    .rounded(radii::pill())
                                                                    .bg(colors::pill_surface())
                                                                    .border_1()
                                                                    .border_color(colors::border_subtle())
                                                                    .font_family(theme::FONT_MONO)
                                                                    .text_size(px(metrics.t(10.)))
                                                                    .font_weight(gpui::FontWeight::BOLD)
                                                                    .text_color(colors::text_primary())
                                                                    .child(concat!("v", env!("CARGO_PKG_VERSION"))),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .flex_wrap()
                                                            .items_center()
                                                            .gap(px(metrics.s(8.)))
                                                            .when(can_install_app, |r| {
                                                                let inst_t = transitions::is_hover_animated("st-app-install");
                                                                let tag = app_update_tag.clone();
                                                                r.child(
                                                                    div()
                                                                        .id("st-app-install")
                                                                        .relative()
                                                                        .cursor(CursorStyle::PointingHand)
                                                                        .px(px(metrics.s(12.)))
                                                                        .py(px(metrics.s(5.)))
                                                                        .flex()
                                                                        .items_center()
                                                                        .gap(px(metrics.s(6.)))
                                                                        .text_size(px(metrics.t(11.)))
                                                                        .font_weight(gpui::FontWeight::BOLD)
                                                                        .text_color(colors::on_accent())
                                                                        .on_hover(|hovered, window, cx| {
                                                                            transitions::set_target(
                                                                                "st-app-install",
                                                                                if *hovered { 1.0 } else { 0.0 },
                                                                                170,
                                                                                window,
                                                                                cx,
                                                                            );
                                                                        })
                                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                                            this.install_app_update(cx);
                                                                        }))
                                                                        .child(hover_pill_layer(
                                                                            inst_t,
                                                                            1.5 * ui_scale,
                                                                            radii::pill(),
                                                                            lerp_hsla(
                                                                                colors::accent(),
                                                                                colors::accent_hover(),
                                                                                inst_t,
                                                                            ),
                                                                            colors::accent(),
                                                                            colors::hover_glow(),
                                                                            0.30,
                                                                        ))
                                                                        .child(icon(IconName::CloudDownload, metrics.s(12.), colors::on_accent()))
                                                                        .child(if app_installing {
                                                                            "Updating...".to_string()
                                                                        } else {
                                                                            format!("Update to {}", tag)
                                                                        }),
                                                                )
                                                            })
                                                            .child({
                                                                let chk_t = transitions::is_hover_animated("st-app-check");
                                                                div()
                                                                    .id("st-app-check")
                                                                    .relative()
                                                                    .cursor(CursorStyle::PointingHand)
                                                                    .px(px(metrics.s(10.)))
                                                                    .py(px(metrics.s(5.)))
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(metrics.s(5.)))
                                                                    .text_size(px(metrics.t(11.)))
                                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                                    .text_color(lerp_hsla(
                                                                        colors::text_secondary(),
                                                                        colors::text_primary(),
                                                                        chk_t,
                                                                    ))
                                                                    .on_hover(|hovered, window, cx| {
                                                                        transitions::set_target(
                                                                            "st-app-check",
                                                                            if *hovered { 1.0 } else { 0.0 },
                                                                            170,
                                                                            window,
                                                                            cx,
                                                                        );
                                                                    })
                                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                                        this.check_app_update(cx);
                                                                    }))
                                                                    .child(hover_pill_layer(
                                                                        chk_t,
                                                                        1.5 * ui_scale,
                                                                        radii::pill(),
                                                                        lerp_hsla(
                                                                            colors::pill_surface(),
                                                                            colors::pill_hover(),
                                                                            chk_t,
                                                                        ),
                                                                        lerp_hsla(
                                                                            colors::border_subtle(),
                                                                            colors::border_strong(),
                                                                            chk_t,
                                                                        ),
                                                                        colors::hover_glow(),
                                                                        0.20,
                                                                    ))
                                                                    .child(icon(
                                                                        IconName::RefreshCw,
                                                                        metrics.s(11.),
                                                                        lerp_hsla(
                                                                            colors::text_muted(),
                                                                            colors::text_primary(),
                                                                            chk_t,
                                                                        ),
                                                                    ))
                                                                    .child(if app_checking {
                                                                        "Checking..."
                                                                    } else {
                                                                        "Check GitHub"
                                                                    })
                                                            })
                                                            .child({
                                                                let lnk_t = transitions::is_hover_animated("st-app-gh-link");
                                                                let url_open = release_url.clone();
                                                                div()
                                                                    .id("st-app-gh-link")
                                                                    .relative()
                                                                    .cursor(CursorStyle::PointingHand)
                                                                    .px(px(metrics.s(10.)))
                                                                    .py(px(metrics.s(5.)))
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(metrics.s(5.)))
                                                                    .text_size(px(metrics.t(11.)))
                                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                                    .text_color(colors::text_primary())
                                                                    .on_hover(|hovered, window, cx| {
                                                                        transitions::set_target(
                                                                            "st-app-gh-link",
                                                                            if *hovered { 1.0 } else { 0.0 },
                                                                            170,
                                                                            window,
                                                                            cx,
                                                                        );
                                                                    })
                                                                    .on_click(move |_, _, _| {
                                                                        let _ = app_updater::open_external_url(&url_open);
                                                                    })
                                                                    .child(hover_pill_layer(
                                                                        lnk_t,
                                                                        1.5 * ui_scale,
                                                                        radii::pill(),
                                                                        lerp_hsla(
                                                                            colors::pill_surface(),
                                                                            colors::pill_hover(),
                                                                            lnk_t,
                                                                        ),
                                                                        lerp_hsla(
                                                                            colors::border_subtle(),
                                                                            colors::border_strong(),
                                                                            lnk_t,
                                                                        ),
                                                                        colors::hover_glow(),
                                                                        0.20,
                                                                    ))
                                                                    .child("GitHub Releases ↗")
                                                            }),
                                                    ),
                                            )
                                            .child({
                                                let (status_txt, status_col) = if let Some((msg, is_err)) = app_msg {
                                                    (
                                                        msg,
                                                        if is_err {
                                                            colors::red_light()
                                                        } else {
                                                            colors::emerald_light()
                                                        },
                                                    )
                                                } else if app_checking {
                                                    (
                                                        "Checking GitHub Releases (github.com/denindavis01/CrustyFin)...".into(),
                                                        colors::text_muted(),
                                                    )
                                                } else if let Some(u) = &app_update {
                                                    if let Some(tag) = &u.latest_tag {
                                                        let date_s = u
                                                            .published_at
                                                            .as_deref()
                                                            .map(|d| format!(" • {}", d))
                                                            .unwrap_or_default();
                                                        let asset_s = match (&u.asset_name, u.asset_size_bytes) {
                                                            (Some(n), Some(b)) => format!(" • {} ({:.1} MB)", n, b as f64 / 1_048_576.0),
                                                            (Some(n), None) => format!(" • {}", n),
                                                            _ => String::new(),
                                                        };
                                                        if u.update_available {
                                                            (
                                                                format!(
                                                                    "New release {} available (current v{}){}{}",
                                                                    tag, u.current_version, date_s, asset_s
                                                                ),
                                                                colors::emerald_light(),
                                                            )
                                                        } else {
                                                            (
                                                                format!(
                                                                    "Up to date — GitHub latest is {}{}",
                                                                    tag, date_s
                                                                ),
                                                                colors::emerald_light(),
                                                            )
                                                        }
                                                    } else {
                                                        (
                                                            "No GitHub releases found yet.".into(),
                                                            colors::text_muted(),
                                                        )
                                                    }
                                                } else {
                                                    (
                                                        format!("Checks {} on GitHub for new releases.", GITHUB_RELEASES_URL),
                                                        colors::text_muted(),
                                                    )
                                                };
                                                div()
                                                    .text_size(px(metrics.t(11.)))
                                                    .text_color(status_col)
                                                    .child(status_txt)
                                            }),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(10.))
                                            .child(
                                                div()
                                                    .text_size(px(crate::ui::theme::ft(12.)))
                                                    .font_weight(gpui::FontWeight::BOLD)
                                                    .text_color(colors::text_muted())
                                                    .child("HARDWARE VIDEO DECODING (--hwdec)"),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_wrap()
                                                    .gap(px(8.))
                                                    .children({
                                                        let caps = crate::backend::models::HwdecCapabilities::detect();
                                                        let active_hwdec = caps.resolve_hwdec(&mpv.hwdec);
                                                        caps.available_options()
                                                            .into_iter()
                                                            .map(|opt| {
                                                                let active = active_hwdec == opt.id;
                                                                let v = opt.id.to_string();
                                                                option_pill(
                                                                    SharedString::from(format!("st-hw-{}", opt.id)),
                                                                    opt.label,
                                                                    active,
                                                                    ui_scale,
                                                                    cx.listener(move |this, _, _, cx| {
                                                                        this.app_state.update(cx, |s, cx| {
                                                                            s.mpv_settings.hwdec = v.clone();
                                                                            let _ = s.cache.set_mpv_settings(&s.mpv_settings);
                                                                            cx.notify();
                                                                        });
                                                                        this.flash_saved(cx);
                                                                    }),
                                                                )
                                                            })
                                                            .collect::<Vec<_>>()
                                                    }),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(10.))
                                            .child(
                                                div()
                                                    .text_size(px(crate::ui::theme::ft(12.)))
                                                    .font_weight(gpui::FontWeight::BOLD)
                                                    .text_color(colors::text_muted())
                                                    .child("DEMUXER RAM CACHE BUFFER"),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .gap(px(8.))
                                                    .children(
                                                        [("512", "512 MB"), ("1024", "1024 MB"), ("2048", "2048 MB (Max)")]
                                                            .into_iter()
                                                            .map(|(val, label)| {
                                                                let active = mpv.cache_size == val;
                                                                let v = val.to_string();
                                                                option_pill(
                                                                    SharedString::from(format!("st-cache-{}", val)),
                                                                    label,
                                                                    active,
                                                                    ui_scale,
                                                                    cx.listener(move |this, _, _, cx| {
                                                                        this.app_state.update(cx, |s, cx| {
                                                                            s.mpv_settings.cache_size = v.clone();
                                                                            let _ = s.cache.set_mpv_settings(&s.mpv_settings);
                                                                            cx.notify();
                                                                        });
                                                                        this.flash_saved(cx);
                                                                    }),
                                                                )
                                                            }),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("st-passthrough-toggle")
                                            .cursor(CursorStyle::PointingHand)
                                            .p(px(16.))
                                            .rounded(radii::control())
                                            .bg(colors::modal_wizard())
                                            .border_1()
                                            .border_color(if mpv.audio_passthrough {
                                                colors::emerald_border()
                                            } else {
                                                colors::border_subtle()
                                            })
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.app_state.update(cx, |s, cx| {
                                                    s.mpv_settings.audio_passthrough = !s.mpv_settings.audio_passthrough;
                                                    let _ = s.cache.set_mpv_settings(&s.mpv_settings);
                                                    cx.notify();
                                                });
                                                this.flash_saved(cx);
                                            }))
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .gap(px(3.))
                                                    .child(
                                                        div()
                                                            .text_size(px(crate::ui::theme::ft(13.)))
                                                            .font_weight(gpui::FontWeight::BOLD)
                                                            .text_color(colors::text_primary())
                                                            .child("HDMI / Optical Bitstream Passthrough"),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(crate::ui::theme::ft(12.)))
                                                            .text_color(colors::text_muted())
                                                            .child("Pass TrueHD, Atmos, DTS-HD MA, EAC3 & AC3 directly to AVR"),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .px(px(12.))
                                                    .py(px(5.))
                                                    .rounded(radii::pill())
                                                    .bg(if mpv.audio_passthrough {
                                                        colors::emerald_tint()
                                                    } else {
                                                        colors::pill_surface()
                                                    })
                                                    .text_size(px(crate::ui::theme::ft(11.)))
                                                    .font_weight(gpui::FontWeight::BOLD)
                                                    .text_color(if mpv.audio_passthrough {
                                                        colors::emerald_light()
                                                    } else {
                                                        colors::text_muted()
                                                    })
                                                    .child(if mpv.audio_passthrough { "ENABLED" } else { "DISABLED" }),
                                            ),
                                    )
                                }
                            }),
                    )
                    .with_animation(
                        "settings-panel-fade",
                        Animation::new(Duration::from_millis(160)).with_easing(gpui::ease_out_quint()),
                        |el, delta| el.opacity(0.15 + delta * 0.85),
                    ),
            )
    }
}

struct SliderBoundsTracker {
    slot: Rc<Cell<Bounds<Pixels>>>,
}

impl IntoElement for SliderBoundsTracker {
    type Element = Self;
    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for SliderBoundsTracker {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let style = Style {
            position: gpui::Position::Absolute,
            inset: gpui::Edges {
                top: px(0.).into(),
                bottom: px(0.).into(),
                left: px(0.).into(),
                right: px(0.).into(),
            },
            ..Default::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
        self.slot.set(bounds);
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        _window: &mut Window,
        _cx: &mut App,
    ) {
    }
}

#[derive(Clone, Debug)]
struct DraggedHomeSection {
    index: usize,
    kind: HomeSectionKind,
}

struct DragHomeSectionGhost {
    index: usize,
    kind: HomeSectionKind,
    scale: f32,
}

impl gpui::Render for DragHomeSectionGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(14. * self.scale))
            .py(px(10. * self.scale))
            .rounded(radii::control())
            .bg(colors::surface())
            .border_2()
            .border_color(colors::emerald_light())
            .shadow_2xl()
            .flex()
            .items_center()
            .gap(px(10. * self.scale))
            .child(
                div()
                    .font_family(theme::FONT_MONO)
                    .text_size(px(theme::ft(11. * self.scale)))
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(colors::emerald_light())
                    .child(format!("#{}", self.index + 1)),
            )
            .child(
                div()
                    .text_size(px(theme::ft(13. * self.scale)))
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(colors::text_primary())
                    .child(self.kind.label()),
            )
    }
}

/// How many 11px JetBrains Mono characters fit on one line inside an engine card. GPUI's
/// `truncate()` can't be relied on there (a nowrap label measured without a width first is never
/// ellipsized), so long paths are shortened up front instead.
fn engine_card_path_chars(metrics: &DisplayMetrics) -> usize {
    let panel_w = metrics.s(740.).min((metrics.vw - metrics.s(48.)).max(420.));
    // Body padding (2 x 24) + card padding (2 x 16) + scrollbar and rounding slack.
    let avail = panel_w - metrics.s(48. + 32. + 24.);
    let advance = metrics.t(11.) * 0.6;
    (avail / advance).floor().max(16.0) as usize
}

/// Shorten `text` to at most `max_chars` characters by replacing its middle with an ellipsis,
/// keeping more of the end (for a path, the file name).
fn ellipsize_middle(text: &str, max_chars: usize) -> String {
    let n = text.chars().count();
    if n <= max_chars || max_chars < 5 {
        return text.to_string();
    }
    let keep = max_chars - 1;
    let tail = keep * 3 / 5;
    let head = keep - tail;
    let head_s: String = text.chars().take(head).collect();
    let tail_s: String = text.chars().skip(n - tail).collect();
    format!("{head_s}…{tail_s}")
}

fn settings_tab_btn(
    id: &'static str,
    label: &'static str,
    ic: IconName,
    active: bool,
    ui_scale: f32,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let tab_t = transitions::is_hover_animated(id);
    div()
        .id(id)
        .relative()
        .cursor(CursorStyle::PointingHand)
        .px(px((14. * ui_scale).round()))
        .py(px((7. * ui_scale).round()))
        .flex()
        .items_center()
        .gap(px((7. * ui_scale).round()))
        .text_size(px(theme::ft(12. * ui_scale)))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(if active {
            colors::on_accent()
        } else {
            lerp_hsla(colors::text_secondary(), colors::text_primary(), tab_t)
        })
        .on_hover(move |hovered, window, cx| {
            transitions::set_target(id, if *hovered { 1.0 } else { 0.0 }, 170, window, cx);
        })
        .on_click(on_click)
        .child(hover_pill_layer(
            tab_t,
            1.5 * ui_scale,
            radii::pill(),
            if active {
                colors::accent()
            } else {
                lerp_hsla(colors::pill_surface(), colors::pill_hover(), tab_t)
            },
            if active {
                colors::accent()
            } else {
                lerp_hsla(colors::border_subtle(), colors::border_medium(), tab_t)
            },
            colors::hover_glow(),
            if active { 0.28 } else { 0.20 },
        ))
        .child(icon(
            ic,
            13. * ui_scale,
            if active {
                colors::on_accent()
            } else {
                lerp_hsla(colors::text_muted(), colors::text_primary(), tab_t)
            },
        ))
        .child(label)
}

fn option_pill(
    id: SharedString,
    label: impl AsRef<str>,
    active: bool,
    ui_scale: f32,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let key_h = id.clone();
    let opt_t = transitions::is_hover_animated(id.as_ref());
    div()
        .id(id)
        .relative()
        .cursor(CursorStyle::PointingHand)
        .px(px((13. * ui_scale).round()))
        .py(px((7. * ui_scale).round()))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(theme::ft(12. * ui_scale)))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(if active {
            colors::on_accent()
        } else {
            lerp_hsla(colors::text_secondary(), colors::text_primary(), opt_t)
        })
        .on_hover(move |hovered, window, cx| {
            transitions::set_target(
                key_h.as_ref(),
                if *hovered { 1.0 } else { 0.0 },
                165,
                window,
                cx,
            );
        })
        .on_click(on_click)
        .child(hover_pill_layer(
            opt_t,
            1.5 * ui_scale,
            radii::pill(),
            if active {
                colors::accent()
            } else {
                lerp_hsla(colors::modal_wizard(), colors::pill_hover(), opt_t)
            },
            if active {
                colors::accent()
            } else {
                lerp_hsla(colors::border_subtle(), colors::border_strong(), opt_t)
            },
            colors::hover_glow(),
            if active { 0.26 } else { 0.20 },
        ))
        .child(label.as_ref().to_string())
}

fn sub_mode_card(
    mode: &'static str,
    title: &'static str,
    desc: &'static str,
    cur_mode: &str,
    cx: &mut Context<SettingsModal>,
) -> impl IntoElement {
    let m = mode.to_string();
    choice_card(
        format!("st-smode-{}", mode),
        title,
        desc,
        cur_mode == mode,
        cx.listener(move |this, _, _, cx| {
            this.app_state.update(cx, |s, cx| {
                s.media_prefs.default_subtitle_mode = m.clone();
                s.save_media_prefs();
                cx.notify();
            });
            this.flash_saved(cx);
        }),
    )
}

fn intro_mode_card(
    auto_skip: bool,
    title: &'static str,
    desc: &'static str,
    cur_auto_skip: bool,
    cx: &mut Context<SettingsModal>,
) -> impl IntoElement {
    choice_card(
        format!("st-intro-{}", if auto_skip { "auto" } else { "ask" }),
        title,
        desc,
        cur_auto_skip == auto_skip,
        cx.listener(move |this, _, _, cx| {
            this.app_state.update(cx, |s, cx| {
                s.media_prefs.auto_skip_intros = auto_skip;
                s.save_media_prefs();
                cx.notify();
            });
            this.flash_saved(cx);
        }),
    )
}

fn next_episode_card(
    auto_play: bool,
    title: &'static str,
    desc: &'static str,
    cur_auto_play: bool,
    cx: &mut Context<SettingsModal>,
) -> impl IntoElement {
    choice_card(
        format!("st-next-ep-{}", if auto_play { "auto" } else { "stop" }),
        title,
        desc,
        cur_auto_play == auto_play,
        cx.listener(move |this, _, _, cx| {
            this.app_state.update(cx, |s, cx| {
                s.media_prefs.auto_play_next = auto_play;
                s.save_media_prefs();
                cx.notify();
            });
            this.flash_saved(cx);
        }),
    )
}

#[derive(Clone, Copy, Debug)]
enum SyncChoice {
    Watched,
    Favorites,
}

fn sync_card(
    choice: SyncChoice,
    sync: bool,
    title: &'static str,
    desc: &'static str,
    cur_sync: bool,
    cx: &mut Context<SettingsModal>,
) -> impl IntoElement {
    choice_card(
        format!("st-fed-sync-{choice:?}-{}", if sync { "on" } else { "off" }),
        title,
        desc,
        cur_sync == sync,
        cx.listener(move |this, _, _, cx| {
            let saved = this.app_state.update(cx, |s, cx| match choice {
                SyncChoice::Watched => {
                    s.set_federation_sync(sync, s.federation_settings.sync_favorites, cx)
                }
                SyncChoice::Favorites => {
                    s.set_federation_sync(s.federation_settings.sync_watched, sync, cx)
                }
            });
            if saved {
                this.flash_saved(cx);
            }
        }),
    )
}

/// One show's remembered intro choice: switch it between skipping and asking, or remove it so the
/// show follows the setting above again.
fn series_intro_row(
    series_id: String,
    choice: crate::backend::models::SeriesIntroChoice,
    ui_scale: f32,
    cx: &mut Context<SettingsModal>,
) -> impl IntoElement {
    let set_choice = |series_id: String, auto_skip: Option<bool>| {
        move |this: &mut SettingsModal, _: &gpui::ClickEvent, _: &mut Window, cx: &mut Context<SettingsModal>| {
            this.app_state.update(cx, |s, cx| {
                match auto_skip {
                    Some(v) => {
                        if let Some(c) = s.media_prefs.series_intro_choices.get_mut(&series_id) {
                            c.auto_skip = v;
                        }
                    }
                    None => {
                        s.media_prefs.series_intro_choices.remove(&series_id);
                    }
                }
                s.save_media_prefs();
                cx.notify();
            });
            this.flash_saved(cx);
        }
    };
    div()
        .px(px(12.))
        .py(px(8.))
        .flex()
        .items_center()
        .gap(px(8.))
        .rounded(radii::control())
        .bg(colors::modal_wizard())
        .border_1()
        .border_color(colors::border_subtle())
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(crate::ui::theme::ft(13.)))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(colors::text_primary())
                .child(ellipsis(choice.series_name.clone())),
        )
        .child(option_pill(
            SharedString::from(format!("st-intro-show-auto-{}", series_id)),
            "Skip automatically",
            choice.auto_skip,
            ui_scale,
            cx.listener(set_choice(series_id.clone(), Some(true))),
        ))
        .child(option_pill(
            SharedString::from(format!("st-intro-show-ask-{}", series_id)),
            "Ask",
            !choice.auto_skip,
            ui_scale,
            cx.listener(set_choice(series_id.clone(), Some(false))),
        ))
        .child(
            div()
                .id(SharedString::from(format!("st-intro-show-rm-{}", series_id)))
                .cursor(CursorStyle::PointingHand)
                .size(px(26.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .justify_center()
                .hover(|s| s.bg(colors::red_tint()))
                .on_click(cx.listener(set_choice(series_id, None)))
                .child(icon(IconName::Trash2, 13., colors::red_light())),
        )
}

/// A selectable card with a title and a one-line description, for a setting with a few named
/// choices.
fn choice_card(
    card_id: String,
    title: &'static str,
    desc: &'static str,
    active: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let card_id_h = card_id.clone();
    let card_t = transitions::is_hover_animated(&card_id);
    div()
        .id(SharedString::from(card_id))
        .relative()
        .cursor(CursorStyle::PointingHand)
        .p(px(12.))
        .flex()
        .flex_col()
        .gap(px(4.))
        .on_hover(move |hovered, window, cx| {
            transitions::set_target(
                &card_id_h,
                if *hovered { 1.0 } else { 0.0 },
                175,
                window,
                cx,
            );
        })
        .on_click(on_click)
        .child(hover_pill_layer(
            card_t,
            2.0,
            radii::control(),
            if active {
                colors::accent_tint()
            } else {
                lerp_hsla(colors::modal_wizard(), colors::pill_surface(), card_t)
            },
            if active {
                colors::accent_border()
            } else {
                lerp_hsla(colors::border_subtle(), colors::border_medium(), card_t)
            },
            colors::hover_glow(),
            if active { 0.24 } else { 0.18 },
        ))
        .child(
            div()
                .text_size(px(crate::ui::theme::ft(13.)))
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(colors::text_primary())
                .child(title),
        )
        .child(
            div()
                .text_size(px(crate::ui::theme::ft(11.)))
                .text_color(colors::text_muted())
                .child(desc),
        )
}

#[cfg(test)]
mod tests {
    use super::ellipsize_middle;

    #[test]
    fn ellipsize_middle_keeps_head_and_file_name() {
        assert_eq!(ellipsize_middle("short", 20), "short");
        let p = "Library: C:/Users/Someone Long/AppData/Local/CrustyFin/bin/libmpv-2.dll";
        let out = ellipsize_middle(p, 40);
        assert_eq!(out.chars().count(), 40);
        assert!(out.starts_with("Library: C:"));
        assert!(out.ends_with("bin/libmpv-2.dll"));
        assert!(out.contains('…'));
        // Multi-byte input never splits a character.
        assert_eq!(ellipsize_middle("ééééééééééé", 6).chars().count(), 6);
    }
}
