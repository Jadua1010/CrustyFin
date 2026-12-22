use crate::ui::widgets::ellipsis_text::ellipsis;
use chrono::Local;
use gpui::{
    AnimationExt, Context, CursorStyle, Entity, IntoElement, SharedString, Window, div, prelude::*,
    px,
};
use std::time::Duration;

use crate::backend::models::{
    ActivityLogEntry, ScheduledTaskInfo, ServerSessionInfo, ServerSystemInfo, ServerVirtualFolder,
};
use crate::ui::app_state::CrustyFinState;
use crate::ui::components::loading_skeleton::status_loading_pill;
use crate::ui::icons::{IconName, icon};
use crate::ui::theme::{self, colors, format_relative_iso, format_ticks_hms, radii};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DashboardTab {
    Sessions,
    Tasks,
    Activity,
    System,
}

pub struct ServerDashboardModal {
    app_state: Entity<CrustyFinState>,
    tab: DashboardTab,
    loading: bool,
    fetching: bool,
    sessions: Vec<ServerSessionInfo>,
    tasks: Vec<ScheduledTaskInfo>,
    logs: Vec<ActivityLogEntry>,
    system_info: Option<ServerSystemInfo>,
    virtual_folders: Vec<ServerVirtualFolder>,
    last_refreshed: String,
    error_msg: Option<String>,
    pending_confirm: Option<String>,
}

impl ServerDashboardModal {
    /// Escape inside this dialog: backs out of what is open within it and returns `true`, or
    /// returns `false` when nothing is, so the dialog itself closes.
    pub fn back_out(&mut self, cx: &mut Context<Self>) -> bool {
        if self.pending_confirm.take().is_some() {
            cx.notify();
            return true;
        }
        false
    }

    pub fn new(app_state: Entity<CrustyFinState>, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            app_state,
            tab: DashboardTab::Sessions,
            loading: true,
            fetching: false,
            sessions: Vec::new(),
            tasks: Vec::new(),
            logs: Vec::new(),
            system_info: None,
            virtual_folders: Vec::new(),
            last_refreshed: Local::now().format("%-I:%M:%S %p").to_string(),
            error_msg: None,
            pending_confirm: None,
        };
        this.refresh_all(cx);

        // 5-second live polling loop while modal is mounted
        cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(5)).await;
                let ok = weak.update(cx, |this, cx| {
                    this.refresh_all(cx);
                });
                if ok.is_err() {
                    break;
                }
            }
        })
        .detach();

        this
    }

    fn refresh_all(&mut self, cx: &mut Context<Self>) {
        if self.fetching {
            return;
        }
        let Some(sess) = self.app_state.read(cx).admin_session(None) else {
            self.loading = false;
            self.error_msg = Some("No active Jellyfin session".to_string());
            cx.notify();
            return;
        };
        self.fetching = true;
        let jf = self.app_state.read(cx).jellyfin.clone();
        let url = sess.server_url;
        let tok = sess.token;

        cx.spawn(async move |this, cx| {
            let out = crate::tokio_rt::run_tokio(async move {
                let s_f = jf.fetch_typed_server_sessions(&url, &tok);
                let t_f = jf.fetch_typed_scheduled_tasks(&url, &tok);
                let a_f = jf.fetch_typed_activity_logs(&url, 30, &tok);
                let i_f = jf.fetch_typed_system_info(&url, &tok);
                let v_f = jf.fetch_typed_virtual_folders(&url, &tok);
                tokio::join!(s_f, t_f, a_f, i_f, v_f)
            })
            .await;

            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                this.fetching = false;
                let (s_r, t_r, a_r, i_r, v_r) = out;
                let mut first_err: Option<String> = None;
                match s_r {
                    Ok(list) => this.sessions = list,
                    Err(e) if first_err.is_none() => {
                        first_err = Some(crate::backend::jellyfin::user_facing_error(&e))
                    }
                    Err(_) => {}
                }
                match t_r {
                    Ok(list) => this.tasks = list,
                    Err(e) if first_err.is_none() => {
                        first_err = Some(crate::backend::jellyfin::user_facing_error(&e))
                    }
                    Err(_) => {}
                }
                match a_r {
                    Ok(list) => this.logs = list,
                    Err(e) if first_err.is_none() => {
                        first_err = Some(crate::backend::jellyfin::user_facing_error(&e))
                    }
                    Err(_) => {}
                }
                match i_r {
                    Ok(info) => this.system_info = Some(info),
                    Err(e) if first_err.is_none() => {
                        first_err = Some(crate::backend::jellyfin::user_facing_error(&e))
                    }
                    Err(_) => {}
                }
                match v_r {
                    Ok(vf) => this.virtual_folders = vf,
                    Err(e) if first_err.is_none() => {
                        first_err = Some(crate::backend::jellyfin::user_facing_error(&e))
                    }
                    Err(_) => {}
                }
                this.last_refreshed = Local::now().format("%-I:%M:%S %p").to_string();
                this.error_msg = first_err;
                cx.notify();
            });
        })
        .detach();
    }

    fn revoke_session(&mut self, device_id: String, cx: &mut Context<Self>) {
        let confirm_key = format!("sess:{}", device_id);
        if self.pending_confirm.as_deref() != Some(confirm_key.as_str()) {
            self.pending_confirm = Some(confirm_key);
            cx.notify();
            return;
        }
        self.pending_confirm = None;
        let Some(sess) = self.app_state.read(cx).admin_session(None) else {
            return;
        };
        let jf = self.app_state.read(cx).jellyfin.clone();
        let url = sess.server_url;
        let tok = sess.token;
        let app_state = self.app_state.clone();
        cx.spawn(async move |this, cx| {
            let dev_c = device_id.clone();
            let res = crate::tokio_rt::run_tokio(async move {
                jf.revoke_device_session(&url, &tok, &dev_c).await
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(()) => {
                        this.sessions
                            .retain(|s| s.device_id.as_deref() != Some(device_id.as_str()));
                        app_state.update(cx, |st, cx| {
                            st.show_toast("Session removed", false, cx);
                        });
                        this.refresh_all(cx);
                    }
                    Err(e) => {
                        app_state.update(cx, |st, cx| {
                            st.show_toast(
                                crate::backend::jellyfin::user_facing_error(&e),
                                true,
                                cx,
                            );
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle_task(&mut self, task: ScheduledTaskInfo, cx: &mut Context<Self>) {
        let confirm_key = format!("task:{}", task.id);
        if self.pending_confirm.as_deref() != Some(confirm_key.as_str()) {
            self.pending_confirm = Some(confirm_key);
            cx.notify();
            return;
        }
        self.pending_confirm = None;
        let Some(sess) = self.app_state.read(cx).admin_session(None) else {
            return;
        };
        let jf = self.app_state.read(cx).jellyfin.clone();
        let tid = task.id.clone();
        let running = task.state.eq_ignore_ascii_case("Running");
        let app_state = self.app_state.clone();
        cx.spawn(async move |this, cx| {
            let res = crate::tokio_rt::run_tokio(async move {
                if running {
                    jf.stop_scheduled_task(&sess.server_url, &tid, &sess.token)
                        .await
                } else {
                    jf.start_scheduled_task(&sess.server_url, &tid, &sess.token)
                        .await
                }
            })
            .await;
            if let Err(e) = res {
                let _ = app_state.update(cx, |st, cx| {
                    st.show_toast(
                        format!(
                            "Task control failed: {}",
                            crate::backend::jellyfin::user_facing_error(&e)
                        ),
                        true,
                        cx,
                    );
                });
            }
            let _ = this.update(cx, |this, cx| this.refresh_all(cx));
        })
        .detach();
    }
}

impl Render for ServerDashboardModal {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let st = self.app_state.read(cx);
        let server_name = self
            .system_info
            .as_ref()
            .map(|i| i.server_name.clone())
            .or_else(|| {
                st.active_session
                    .as_ref()
                    .and_then(|s| s.server_name.clone())
            })
            .unwrap_or_else(|| "Jellyfin Server".into());
        let version = self
            .system_info
            .as_ref()
            .map(|i| i.version.clone())
            .or_else(|| st.server_version.clone())
            .unwrap_or_else(|| "—".into());

        super::modal_backdrop("dash-backdrop")
            .items_center()
            .p(px(24.))
            .child(
                div()
                    .id("dash-panel")
                    .w(px(900.))
                    .max_w_full()
                    .max_h(px(780.))
                    .max_h_full()
                    .rounded(radii::modal())
                    .bg(colors::surface())
                    .border_1()
                    .border_color(colors::border_subtle())
                    .shadow_2xl()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    // Top header
                    .child(
                        div()
                            .px(px(24.))
                            .py(px(18.))
                            .border_b_1()
                            .border_color(colors::border_faint())
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(14.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .flex()
                                    .items_center()
                                    .gap(px(12.))
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .size(px(40.))
                                            .rounded(radii::control())
                                            .bg(colors::emerald_tint())
                                            .border_1()
                                            .border_color(colors::emerald_border())
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(icon(
                                                IconName::Server,
                                                18.,
                                                colors::emerald_light(),
                                            )),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(0.))
                                            .flex()
                                            .flex_col()
                                            .gap(px(3.))
                                            .child(
                                                div()
                                                    .min_w(px(0.))
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(8.))
                                                    .child(
                                                        div()
                                                            .min_w(px(0.))
                                                            .truncate()
                                                            .text_size(px(crate::ui::theme::ft(
                                                                17.,
                                                            )))
                                                            .font_weight(gpui::FontWeight::BLACK)
                                                            .text_color(colors::text_primary())
                                                            .child(ellipsis(server_name)),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_shrink_0()
                                                            .px(px(8.))
                                                            .py(px(1.5))
                                                            .rounded(radii::pill())
                                                            .bg(colors::emerald_tint())
                                                            .border_1()
                                                            .border_color(colors::emerald_border())
                                                            .text_size(px(crate::ui::theme::ft(
                                                                10.,
                                                            )))
                                                            .font_weight(gpui::FontWeight::BOLD)
                                                            .text_color(colors::emerald_light())
                                                            .child("Online"),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_shrink_0()
                                                            .font_family(theme::FONT_MONO)
                                                            .text_size(px(crate::ui::theme::ft(
                                                                11.,
                                                            )))
                                                            .text_color(colors::text_muted())
                                                            .child(format!("v{}", version)),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .font_family(theme::FONT_MONO)
                                                    .text_size(px(crate::ui::theme::ft(11.)))
                                                    .text_color(colors::text_subtle())
                                                    .child(format!(
                                                        "Refreshed at {}",
                                                        self.last_refreshed
                                                    )),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .id("dash-scan-lib")
                                            .cursor(CursorStyle::PointingHand)
                                            .h(px(34.))
                                            .px(px(14.))
                                            .rounded(radii::pill())
                                            .bg(colors::accent())
                                            .hover(|s| s.bg(colors::accent_hover()))
                                            .flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .text_size(px(crate::ui::theme::ft(12.)))
                                            .font_weight(gpui::FontWeight::EXTRA_BOLD)
                                            .text_color(colors::on_accent())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.app_state
                                                    .update(cx, |s, cx| s.trigger_library_scan(cx));
                                            }))
                                            .child(icon(
                                                IconName::RefreshCw,
                                                13.,
                                                colors::on_accent(),
                                            ))
                                            .child("Scan Library"),
                                    )
                                    .child(
                                        div()
                                            .id("dash-refresh")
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
                                            .on_click(
                                                cx.listener(|this, _, _, cx| this.refresh_all(cx)),
                                            )
                                            .child(icon(
                                                IconName::RotateCw,
                                                14.,
                                                colors::text_secondary(),
                                            )),
                                    )
                                    .child(
                                        div()
                                            .id("dash-close")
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
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.app_state.update(cx, |s, cx| {
                                                    s.active_modal = None;
                                                    cx.notify();
                                                });
                                            }))
                                            .child(icon(
                                                IconName::X,
                                                15.,
                                                colors::text_secondary(),
                                            )),
                                    ),
                            ),
                    )
                    // Tabs bar
                    .child(
                        div()
                            .px(px(24.))
                            .py(px(10.))
                            .border_b_1()
                            .border_color(colors::border_faint())
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.))
                            .child(dash_tab(
                                "dt-sess",
                                "Active Sessions",
                                IconName::Activity,
                                self.tab == DashboardTab::Sessions,
                                cx.listener(|this, _, _, cx| {
                                    this.tab = DashboardTab::Sessions;
                                    this.pending_confirm = None;
                                    cx.notify();
                                }),
                            ))
                            .child(dash_tab(
                                "dt-task",
                                "Scheduled Tasks",
                                IconName::Clock,
                                self.tab == DashboardTab::Tasks,
                                cx.listener(|this, _, _, cx| {
                                    this.tab = DashboardTab::Tasks;
                                    this.pending_confirm = None;
                                    cx.notify();
                                }),
                            ))
                            .child(dash_tab(
                                "dt-act",
                                "Activity Log",
                                IconName::Users,
                                self.tab == DashboardTab::Activity,
                                cx.listener(|this, _, _, cx| {
                                    this.tab = DashboardTab::Activity;
                                    this.pending_confirm = None;
                                    cx.notify();
                                }),
                            ))
                            .child(dash_tab(
                                "dt-sys",
                                "System & Storage",
                                IconName::HardDrive,
                                self.tab == DashboardTab::System,
                                cx.listener(|this, _, _, cx| {
                                    this.tab = DashboardTab::System;
                                    this.pending_confirm = None;
                                    cx.notify();
                                }),
                            )),
                    )
                    // Body
                    .child(
                        div()
                            .id("dash-scroll-body")
                            .flex_1()
                            .min_h(px(0.))
                            .overflow_y_scroll()
                            .p(px(24.))
                            .flex()
                            .flex_col()
                            .gap(px(16.))
                            .when_some(self.error_msg.as_ref(), |body, err| {
                                body.child(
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
                            .map(|body| match self.tab {
                                DashboardTab::Sessions => body.child(self.render_sessions(cx)),
                                DashboardTab::Tasks => body.child(self.render_tasks(cx)),
                                DashboardTab::Activity => body.child(self.render_activity()),
                                DashboardTab::System => body.child(self.render_system()),
                            }),
                    )
                    .with_animation(
                        "dash-fade-in",
                        gpui::Animation::new(std::time::Duration::from_millis(160))
                            .with_easing(gpui::ease_out_quint()),
                        |el, delta| el.opacity(0.15 + delta * 0.85),
                    ),
            )
    }
}

impl ServerDashboardModal {
    fn render_sessions(&self, cx: &mut Context<Self>) -> impl IntoElement {
        if self.sessions.is_empty() {
            if self.loading {
                return div()
                    .py(px(48.))
                    .flex()
                    .justify_center()
                    .child(status_loading_pill(
                        "dash-loading-pill",
                        "Fetching active sessions...".into(),
                        1.0,
                    ))
                    .into_any_element();
            }
            return div()
                .py(px(48.))
                .text_center()
                .text_size(px(crate::ui::theme::ft(13.)))
                .text_color(colors::text_muted())
                .child("No active client sessions connected right now.")
                .into_any_element();
        }

        let current_device_id = crate::backend::normalizer::client_device_id("");

        div()
            .grid()
            .grid_cols(2)
            .gap(px(14.))
            .children(self.sessions.iter().enumerate().map(|(idx, sess)| {
                let device = sess.device_name.as_deref().unwrap_or("Unknown Device");
                let client = sess.client.as_deref().unwrap_or("Client");
                let user = sess.user_name.as_deref().unwrap_or("Guest");
                let ip = sess.remote_end_point.as_deref().unwrap_or("—");
                let is_transcoding = sess.transcoding_info.is_some();
                let is_self = sess.device_id.as_deref() == Some(current_device_id.as_str());
                let revoke_dev_id = sess.device_id.clone().filter(|id| !id.trim().is_empty());
                let activity_hint = sess
                    .last_activity_date
                    .as_deref()
                    .and_then(|ts| chrono::DateTime::parse_from_rfc3339(ts).ok())
                    .map(|dt| {
                        let secs = (chrono::Utc::now() - dt.with_timezone(&chrono::Utc))
                            .num_seconds()
                            .max(0);
                        if secs < 60 {
                            "Active now".to_string()
                        } else if secs < 3600 {
                            format!("{}m ago", secs / 60)
                        } else {
                            format!("{}h ago", secs / 3600)
                        }
                    });

                div()
                    .p(px(16.))
                    .rounded(radii::control())
                    .bg(colors::modal_wizard())
                    .border_1()
                    .border_color(if is_self {
                        colors::emerald_border()
                    } else {
                        colors::border_subtle()
                    })
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap(px(10.))
                                    .child(icon(IconName::Laptop, 16., colors::text_secondary()))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .child(
                                                div()
                                                    .text_size(px(crate::ui::theme::ft(13.)))
                                                    .font_weight(gpui::FontWeight::BOLD)
                                                    .text_color(colors::text_primary())
                                                    .truncate()
                                                    .child(ellipsis(format!(
                                                        "{} • {}",
                                                        user, device
                                                    ))),
                                            )
                                            .child(
                                                div()
                                                    .font_family(theme::FONT_MONO)
                                                    .text_size(px(crate::ui::theme::ft(10.)))
                                                    .text_color(colors::text_muted())
                                                    .truncate()
                                                    .child(ellipsis(match activity_hint {
                                                        Some(ago) => {
                                                            format!("{} • {} • {}", client, ip, ago)
                                                        }
                                                        None => format!("{} • {}", client, ip),
                                                    })),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .when(is_self, |r| {
                                        r.child(
                                            div()
                                                .px(px(8.))
                                                .py(px(2.))
                                                .rounded(radii::pill())
                                                .bg(colors::emerald_tint())
                                                .border_1()
                                                .border_color(colors::emerald_border())
                                                .font_family(theme::FONT_MONO)
                                                .text_size(px(crate::ui::theme::ft(9.)))
                                                .font_weight(gpui::FontWeight::BOLD)
                                                .text_color(colors::emerald_light())
                                                .child("THIS DEVICE"),
                                        )
                                    })
                                    .when(sess.now_playing_item.is_some(), |r| {
                                        r.child(
                                            div()
                                                .px(px(8.))
                                                .py(px(2.))
                                                .rounded(radii::pill())
                                                .bg(if is_transcoding {
                                                    colors::amber_tint()
                                                } else {
                                                    colors::emerald_tint()
                                                })
                                                .border_1()
                                                .border_color(if is_transcoding {
                                                    colors::amber_border()
                                                } else {
                                                    colors::emerald_border()
                                                })
                                                .text_size(px(crate::ui::theme::ft(10.)))
                                                .font_weight(gpui::FontWeight::BOLD)
                                                .text_color(if is_transcoding {
                                                    colors::amber_light()
                                                } else {
                                                    colors::emerald_light()
                                                })
                                                .child(if is_transcoding {
                                                    "Transcode"
                                                } else {
                                                    "Direct Play"
                                                }),
                                        )
                                    })
                                    .when(!is_self, |r| {
                                        r.when_some(revoke_dev_id, |r, dev_id| {
                                            let confirming = self.pending_confirm.as_deref()
                                                == Some(format!("sess:{}", dev_id).as_str());
                                            r.child(
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "dash-revoke-sess-{}-{}",
                                                        idx, dev_id
                                                    )))
                                                    .flex_shrink_0()
                                                    .cursor(CursorStyle::PointingHand)
                                                    .px(px(8.))
                                                    .py(px(3.))
                                                    .rounded(radii::pill())
                                                    .bg(colors::red_tint())
                                                    .border_1()
                                                    .border_color(colors::red_border())
                                                    .hover(|s| s.bg(colors::red()))
                                                    .text_size(px(crate::ui::theme::ft(10.)))
                                                    .font_weight(gpui::FontWeight::BOLD)
                                                    .text_color(colors::red_light())
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.revoke_session(dev_id.clone(), cx);
                                                    }))
                                                    .child(if confirming {
                                                        "Confirm?"
                                                    } else {
                                                        "End"
                                                    }),
                                            )
                                        })
                                    }),
                            ),
                    )
                    .when_some(sess.now_playing_item.as_ref(), |col, now| {
                        let pos_ticks = sess
                            .play_state
                            .as_ref()
                            .and_then(|p| p.position_ticks)
                            .unwrap_or(0);
                        let tot_ticks = now
                            .total_duration_seconds
                            .unwrap_or(1)
                            .saturating_mul(10_000_000)
                            .max(1);
                        let pct = ((pos_ticks as f32 / tot_ticks as f32) * 100.0).clamp(0.0, 100.0);

                        col.child(
                            div()
                                .p(px(10.))
                                .rounded(px(8.))
                                .bg(colors::ink_alpha(0.032))
                                .flex()
                                .flex_col()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_size(px(crate::ui::theme::ft(12.)))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(colors::text_primary())
                                                .truncate()
                                                .child(ellipsis(now.title.clone())),
                                        )
                                        .child(
                                            div()
                                                .font_family(theme::FONT_MONO)
                                                .text_size(px(crate::ui::theme::ft(10.)))
                                                .text_color(colors::text_muted())
                                                .child(format!(
                                                    "{} / {}",
                                                    format_ticks_hms(pos_ticks),
                                                    format_ticks_hms(tot_ticks)
                                                )),
                                        ),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .h(px(4.))
                                        .rounded(radii::pill())
                                        .bg(colors::ink_alpha(0.11))
                                        .overflow_hidden()
                                        .child(
                                            div()
                                                .h_full()
                                                .w(gpui::relative(pct / 100.0))
                                                .rounded(radii::pill())
                                                .bg(colors::emerald_light()),
                                        ),
                                ),
                        )
                    })
            }))
            .into_any_element()
    }

    fn render_tasks(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .children(self.tasks.iter().map(|task| {
                let running = task.state.eq_ignore_ascii_case("Running");
                let pct = task.current_progress_percentage.unwrap_or(0.0);
                let t_clone = task.clone();
                let last_run = task
                    .last_execution_result
                    .as_ref()
                    .and_then(|r| r.end_time_utc.as_deref())
                    .map(format_relative_iso)
                    .unwrap_or_else(|| "Never".into());

                div()
                    .p(px(14.))
                    .rounded(radii::control())
                    .bg(colors::modal_wizard())
                    .border_1()
                    .border_color(colors::border_subtle())
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(14.))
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
                                            .text_size(px(crate::ui::theme::ft(13.)))
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(colors::text_primary())
                                            .child(task.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .px(px(7.))
                                            .py(px(1.5))
                                            .rounded(radii::pill())
                                            .bg(if running {
                                                colors::emerald_tint()
                                            } else {
                                                colors::pill_surface()
                                            })
                                            .text_size(px(crate::ui::theme::ft(10.)))
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(if running {
                                                colors::emerald_light()
                                            } else {
                                                colors::text_muted()
                                            })
                                            .child(if running {
                                                format!("Running {:.0}%", pct)
                                            } else {
                                                format!("Idle • Last {}", last_run)
                                            }),
                                    ),
                            )
                            .when_some(task.description.as_ref(), |c, d| {
                                c.child(
                                    div()
                                        .text_size(px(crate::ui::theme::ft(11.)))
                                        .text_color(colors::text_muted())
                                        .truncate()
                                        .child(ellipsis(d.clone())),
                                )
                            }),
                    )
                    .child({
                        let confirming_task = self.pending_confirm.as_deref()
                            == Some(format!("task:{}", task.id).as_str());
                        div()
                            .id(SharedString::from(format!("dtask-{}", task.id)))
                            .flex_shrink_0()
                            .cursor(CursorStyle::PointingHand)
                            .h(px(32.))
                            .px(px(12.))
                            .rounded(radii::pill())
                            .bg(if running || confirming_task {
                                colors::red_tint()
                            } else {
                                colors::pill_surface()
                            })
                            .border_1()
                            .border_color(if running || confirming_task {
                                colors::red_border()
                            } else {
                                colors::border_medium()
                            })
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_size(px(crate::ui::theme::ft(11.)))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(if running || confirming_task {
                                colors::red_light()
                            } else {
                                colors::text_primary()
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_task(t_clone.clone(), cx);
                            }))
                            .child(icon(
                                if running {
                                    IconName::SquareFilled
                                } else {
                                    IconName::PlayFilled
                                },
                                10.,
                                if running || confirming_task {
                                    colors::red_light()
                                } else {
                                    colors::emerald_light()
                                },
                            ))
                            .child(if confirming_task {
                                "Confirm?"
                            } else if running {
                                "Stop"
                            } else {
                                "Run"
                            })
                    })
            }))
    }

    fn render_activity(&self) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .children(self.logs.iter().map(|entry| {
                div()
                    .px(px(14.))
                    .py(px(10.))
                    .rounded(radii::control())
                    .bg(colors::modal_wizard())
                    .border_1()
                    .border_color(colors::border_faint())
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
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(crate::ui::theme::ft(13.)))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(colors::text_primary())
                                    .truncate()
                                    .child(ellipsis(entry.name.clone())),
                            )
                            .when_some(
                                entry.overview.as_ref().or(entry.short_overview.as_ref()),
                                |c, ov| {
                                    c.child(
                                        div()
                                            .text_size(px(crate::ui::theme::ft(11.)))
                                            .text_color(colors::text_muted())
                                            .truncate()
                                            .child(ellipsis(ov.clone())),
                                    )
                                },
                            ),
                    )
                    .child(
                        div()
                            .font_family(theme::FONT_MONO)
                            .text_size(px(crate::ui::theme::ft(11.)))
                            .text_color(colors::text_subtle())
                            .child(format_relative_iso(&entry.date)),
                    )
            }))
    }

    fn render_system(&self) -> impl IntoElement {
        let info = self.system_info.as_ref();
        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(
                div()
                    .grid()
                    .grid_cols(3)
                    .gap(px(12.))
                    .child(stat_card(
                        "SERVER NAME",
                        info.map(|i| i.server_name.as_str()).unwrap_or("—"),
                    ))
                    .child(stat_card(
                        "VERSION",
                        info.map(|i| i.version.as_str()).unwrap_or("—"),
                    ))
                    .child(stat_card(
                        "LOCAL ADDRESS",
                        info.and_then(|i| i.local_address.as_deref()).unwrap_or("—"),
                    )),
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
                            .child("LIBRARY VIRTUAL FOLDERS"),
                    )
                    .child(div().grid().grid_cols(2).gap(px(12.)).children(
                        self.virtual_folders.iter().map(|vf| {
                            div()
                                .p(px(14.))
                                .rounded(radii::control())
                                .bg(colors::modal_wizard())
                                .border_1()
                                .border_color(colors::border_subtle())
                                .flex()
                                .flex_col()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(8.))
                                                .child(icon(
                                                    IconName::FolderTree,
                                                    14.,
                                                    colors::emerald_light(),
                                                ))
                                                .child(
                                                    div()
                                                        .text_size(px(crate::ui::theme::ft(13.)))
                                                        .font_weight(gpui::FontWeight::BOLD)
                                                        .text_color(colors::text_primary())
                                                        .child(vf.name.clone()),
                                                ),
                                        )
                                        .when_some(vf.collection_type.as_ref(), |r, ct| {
                                            r.child(
                                                div()
                                                    .font_family(theme::FONT_MONO)
                                                    .text_size(px(crate::ui::theme::ft(10.)))
                                                    .text_color(colors::text_muted())
                                                    .child(ct.clone()),
                                            )
                                        }),
                                )
                                .children(vf.locations.iter().map(|loc| {
                                    div()
                                        .font_family(theme::FONT_MONO)
                                        .text_size(px(crate::ui::theme::ft(11.)))
                                        .text_color(colors::text_secondary())
                                        .truncate()
                                        .child(ellipsis(loc.clone()))
                                }))
                        }),
                    )),
            )
    }
}

fn dash_tab(
    id: &'static str,
    label: &'static str,
    ic: IconName,
    active: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .cursor(CursorStyle::PointingHand)
        .px(px(13.))
        .py(px(6.))
        .rounded(radii::pill())
        .bg(if active {
            colors::accent()
        } else {
            gpui::rgba(0x00000000).into()
        })
        .hover(|s| {
            if active {
                s
            } else {
                s.bg(colors::pill_surface())
            }
        })
        .flex()
        .items_center()
        .gap(px(7.))
        .text_size(px(crate::ui::theme::ft(12.)))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(if active {
            colors::on_accent()
        } else {
            colors::text_secondary()
        })
        .on_click(on_click)
        .child(icon(
            ic,
            13.,
            if active {
                colors::on_accent()
            } else {
                colors::text_muted()
            },
        ))
        .child(label)
}

fn stat_card(label: &'static str, value: &str) -> impl IntoElement {
    div()
        .p(px(14.))
        .rounded(radii::control())
        .bg(colors::modal_wizard())
        .border_1()
        .border_color(colors::border_subtle())
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(
            div()
                .font_family(theme::FONT_MONO)
                .text_size(px(crate::ui::theme::ft(10.)))
                .text_color(colors::text_muted())
                .child(label),
        )
        .child(
            div()
                .text_size(px(crate::ui::theme::ft(13.)))
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(colors::text_primary())
                .truncate()
                .child(ellipsis(value.to_string())),
        )
}
