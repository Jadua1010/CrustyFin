use crate::i18n::{tr, trf};
use crate::ui::widgets::ellipsis_text::ellipsis;
use gpui::{
    CursorStyle, Entity, Hsla, IntoElement, MouseButton, ScrollHandle, SharedString, div,
    prelude::*, px,
};

use crate::backend::models::MediaItem;
use crate::backend::normalizer::build_user_avatar_url;
use crate::ui::app_state::{ActiveModal, CrustyFinState, ViewCategory, classify_library};
use crate::ui::icons::{IconName, icon};
use crate::ui::theme::{
    self, AmbientPagePalette, DisplayMetrics, colors, hover_pill_layer, lerp_hsla, radii,
    with_alpha,
};
use crate::ui::transitions;
use crate::ui::widgets::cover_image::circle_avatar_img;

/// `nav_scroll` scrolls the view pills; it outlives frames that do not build the nav (under the
/// built-in player), which would otherwise reset the pills to the start.
pub fn render_top_nav(
    state: &CrustyFinState,
    entity: Entity<CrustyFinState>,
    nav_scroll: &ScrollHandle,
    metrics: &DisplayMetrics,
    nav_alpha: f32,
    ambient: Option<&AmbientPagePalette>,
) -> impl IntoElement {
    let in_music_drill =
        state.active_view_category() == ViewCategory::Music && state.music_drill_title.is_some();
    let show_back = state.selected_media_for_details.is_some() || in_music_drill;
    let active_view_id = state.active_view_id.clone();
    let scale = metrics.scale;
    let compact = metrics.vw < 1120.0;
    let pill_h = metrics.nav_pill_h;
    let nav_h = metrics.nav_height;
    // The app-drawn title bar, where there is one, takes the top of the nav.
    let title_bar_h = crate::ui::widgets::window_frame::title_bar_height();
    let pad_x = if compact {
        metrics.s(16.0)
    } else {
        metrics.page_pad_x
    };
    let font_sz = metrics.t(if compact { 12.0 } else { 13.0 });

    let header_bg: Hsla = if let Some(pal) = ambient.filter(|p| p.is_tinted) {
        lerp_hsla(
            with_alpha(pal.nav_scrolled, 0.0),
            pal.nav_scrolled,
            nav_alpha,
        )
    } else {
        let scrolled = colors::nav_scrolled();
        lerp_hsla(with_alpha(scrolled, 0.0), scrolled, nav_alpha)
    };
    let border_col: Hsla = lerp_hsla(
        gpui::rgba(0xFFFFFF00).into(),
        colors::border_faint(),
        nav_alpha,
    );

    // With the Unified Library on, the pill names it and how many of its servers answer.
    let server_name = state
        .federation_label()
        .unwrap_or_else(|| state.active_server_display_label());
    let offline = state.shows_offline();

    let username = state
        .active_session
        .as_ref()
        .map(|s| s.username.clone())
        .unwrap_or_else(|| tr("Profiles").to_string());

    let avatar_url = state.active_session.as_ref().and_then(|s| {
        build_user_avatar_url(&s.server_url, &s.user_id, s.primary_image_tag.as_deref())
    });
    let avatar_initial = username
        .chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "U".to_string());

    div()
        .id("top-nav-bar")
        .relative()
        .occlude()
        .w_full()
        .h(px(nav_h))
        .pt(px(title_bar_h))
        .px(px(pad_x))
        .bg(header_bg)
        .border_b_1()
        .border_color(border_col)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
        .flex()
        .items_center()
        .justify_between()
        .gap(px(metrics.s(12.)))
        .child({
            // Left navigation pills (pad scroll viewport so hover expand + glow aren't clipped)
            let v_pad = ((nav_h - title_bar_h - pill_h - 1.0) * 0.5)
                .floor()
                .max(metrics.s(10.));
            let h_pad = metrics.s(4.);
            div()
                .id("nav-links-scroll")
                .flex_1()
                .min_w_0()
                .ml(px(-h_pad))
                .py(px(v_pad))
                .px(px(h_pad))
                .overflow_x_scroll()
                .track_scroll(nav_scroll)
                .flex()
                .items_center()
                .gap(px(metrics.s(if compact { 5. } else { 8. })))
                .when(show_back, |this| {
                    let st = entity.clone();
                    let back_t = transitions::is_hover_animated("nav-back-btn");
                    this.child(
                        div()
                            .id("nav-back-btn")
                            .relative()
                            .flex_shrink_0()
                            .cursor(CursorStyle::PointingHand)
                            .min_h(px(pill_h))
                            .px(px(metrics.s(if compact { 10. } else { 14. })))
                            .py(px(metrics.s(4.)))
                            .flex()
                            .items_center()
                            .gap(px(metrics.s(6.)))
                            .text_size(px(font_sz))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(colors::text_primary())
                            .on_hover(|hovered, window, cx| {
                                transitions::set_target(
                                    "nav-back-btn",
                                    if *hovered { 1.0 } else { 0.0 },
                                    175,
                                    window,
                                    cx,
                                );
                            })
                            .on_click(move |_, _, cx| {
                                st.update(cx, |s, cx| {
                                    s.navigate_back(cx);
                                });
                            })
                            .child(hover_pill_layer(
                                back_t,
                                1.5 * scale,
                                radii::pill(),
                                lerp_hsla(colors::nav_pill_bg(), colors::pill_hover(), back_t),
                                lerp_hsla(colors::border_medium(), colors::border_strong(), back_t),
                                colors::hover_glow(),
                                0.24,
                            ))
                            .child(icon(
                                IconName::ArrowLeft,
                                metrics.s(14.),
                                colors::text_primary(),
                            ))
                            .child(tr("Back")),
                    )
                })
                .child({
                    let active = !show_back && active_view_id == "home";
                    let st = entity.clone();
                    nav_pill(
                        "nav-home",
                        IconName::Home,
                        tr("Home"),
                        active,
                        pill_h,
                        font_sz,
                        scale,
                        compact,
                        move |cx| {
                            st.update(cx, |s, cx| s.select_nav_view("home", cx));
                        },
                    )
                })
                .child({
                    let st = entity.clone();
                    let active = !show_back && active_view_id == "discover";
                    nav_pill(
                        "nav-discover",
                        IconName::Sparkles,
                        "Discover",
                        active,
                        pill_h,
                        font_sz,
                        scale,
                        compact,
                        move |cx| {
                            st.update(cx, |s, cx| s.select_nav_view("discover", cx));
                        },
                    )
                })
                .children(state.visible_nav_views().into_iter().map(|view| {
                    let vid = view.id.clone();
                    let label = view.name.clone();
                    let pill_id_str = format!("nav-lib-{}", vid);
                    let active = !show_back && active_view_id == vid;
                    let ic = match classify_library(&view) {
                        ViewCategory::Movies => IconName::Film,
                        ViewCategory::TvShows => IconName::Tv,
                        ViewCategory::YouTube => IconName::Video,
                        ViewCategory::Music => IconName::Music,
                        ViewCategory::LiveTv => IconName::Radio,
                        _ => IconName::Layers,
                    };
                    let st = entity.clone();
                    nav_pill(
                        SharedString::from(pill_id_str),
                        ic,
                        label,
                        active,
                        pill_h,
                        font_sz,
                        scale,
                        compact,
                        move |cx| {
                            st.update(cx, |s, cx| s.select_nav_view(vid.clone(), cx));
                        },
                    )
                }))
        })
        .child(
            // Right utility bar
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(metrics.s(if compact { 6. } else { 10. })))
                .when_some(state.active_pip_session.clone(), |row, pip_sess| {
                    let st = entity.clone();
                    let pip_t = transitions::is_hover_animated("nav-pip-restore-btn");
                    row.child(
                        div()
                            .id("nav-pip-restore-btn")
                            .relative()
                            .cursor(CursorStyle::PointingHand)
                            .h(px(pill_h))
                            .px(px(metrics.s(13.)))
                            .flex()
                            .items_center()
                            .gap(px(metrics.s(7.)))
                            .text_size(px(metrics.t(12.)))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(colors::text_primary())
                            .on_hover(|hovered, window, cx| {
                                transitions::set_target(
                                    "nav-pip-restore-btn",
                                    if *hovered { 1.0 } else { 0.0 },
                                    175,
                                    window,
                                    cx,
                                );
                            })
                            .on_click(move |_, _, cx| {
                                st.update(cx, |s, cx| {
                                    s.activate_inbuilt_session(pip_sess.clone(), cx);
                                });
                            })
                            .child(hover_pill_layer(
                                pip_t,
                                1.5 * scale,
                                radii::pill(),
                                lerp_hsla(colors::nav_pill_bg(), colors::pill_hover(), pip_t),
                                lerp_hsla(colors::border_medium(), colors::border_strong(), pip_t),
                                colors::hover_glow(),
                                0.22,
                            ))
                            .child(icon(IconName::Pip, metrics.s(13.), colors::text_primary()))
                            .child(
                                div()
                                    .max_w(px(metrics.s(150.)))
                                    .truncate()
                                    .child(ellipsis(tr("Resume Full Player"))),
                            ),
                    )
                })
                .when(state.active_session.is_some(), |row| {
                    let st = entity.clone();
                    let hover = transitions::is_hover_animated("nav-syncplay-btn");
                    row.child(
                        div()
                            .id("nav-syncplay-btn")
                            .relative()
                            .cursor(CursorStyle::PointingHand)
                            .size(px(pill_h))
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_hover(|hovered, window, cx| {
                                transitions::set_target(
                                    "nav-syncplay-btn",
                                    if *hovered { 1.0 } else { 0.0 },
                                    175,
                                    window,
                                    cx,
                                );
                            })
                            .on_click(move |_, _, cx| {
                                st.update(cx, |s, cx| s.toggle_syncplay_menu(cx));
                            })
                            .child(hover_pill_layer(
                                hover,
                                1.5 * scale,
                                radii::pill(),
                                lerp_hsla(colors::nav_pill_bg(), colors::pill_hover(), hover),
                                lerp_hsla(colors::border_subtle(), colors::border_strong(), hover),
                                colors::hover_glow(),
                                0.24,
                            ))
                            .child(icon(
                                IconName::Users,
                                metrics.s(15.),
                                lerp_hsla(colors::text_secondary(), colors::text_primary(), hover),
                            )),
                    )
                })
                .child({
                    let st = entity.clone();
                    let active = !show_back && active_view_id == "downloads";
                    nav_pill(
                        "nav-downloads",
                        IconName::CloudDownload,
                        tr("Downloads"),
                        active,
                        pill_h,
                        font_sz,
                        scale,
                        compact,
                        move |cx| {
                            st.update(cx, |s, cx| s.select_nav_view("downloads", cx));
                        },
                    )
                })
                .child({
                    let st = entity.clone();
                    let s_hover = transitions::is_hover_animated("nav-search-btn");
                    div()
                        .id("nav-search-btn")
                        .relative()
                        .cursor(CursorStyle::PointingHand)
                        .h(px(pill_h))
                        .px(px(metrics.s(if compact { 10. } else { 14. })))
                        .flex()
                        .items_center()
                        .gap(px(metrics.s(if compact { 6. } else { 8. })))
                        .text_size(px(metrics.t(12.)))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(lerp_hsla(
                            colors::text_secondary(),
                            colors::text_primary(),
                            s_hover,
                        ))
                        .on_hover(|hovered, window, cx| {
                            transitions::set_target(
                                "nav-search-btn",
                                if *hovered { 1.0 } else { 0.0 },
                                175,
                                window,
                                cx,
                            );
                        })
                        .on_click(move |_, _, cx| {
                            st.update(cx, |s, cx| {
                                s.active_modal = Some(ActiveModal::QuickSearch);
                                cx.notify();
                            });
                        })
                        .child(hover_pill_layer(
                            s_hover,
                            1.5 * scale,
                            radii::pill(),
                            lerp_hsla(colors::nav_pill_bg(), colors::pill_hover(), s_hover),
                            lerp_hsla(colors::border_subtle(), colors::border_strong(), s_hover),
                            colors::hover_glow(),
                            0.22,
                        ))
                        .child(icon(
                            IconName::Search,
                            metrics.s(13.),
                            lerp_hsla(colors::text_muted(), colors::text_primary(), s_hover),
                        ))
                        .child(tr("Search"))
                        .when(!compact, |this| {
                            this.child(
                                div()
                                    .px(px(metrics.s(6.)))
                                    .py(px(metrics.s(1.5)))
                                    .rounded(px(metrics.s(5.)))
                                    .bg(colors::ink_alpha(0.06))
                                    .border_1()
                                    .border_color(colors::border_subtle())
                                    .font_family(theme::FONT_MONO)
                                    .text_size(px(metrics.t(10.)))
                                    .text_color(colors::text_muted())
                                    .child(if cfg!(target_os = "macos") {
                                        "⌘K"
                                    } else {
                                        "Ctrl+K"
                                    }),
                            )
                        })
                })
                .child({
                    let st = entity.clone();
                    let srv_hover = transitions::is_hover_animated("nav-server-btn");
                    div()
                        .id("nav-server-btn")
                        .relative()
                        .cursor(CursorStyle::PointingHand)
                        .h(px(pill_h))
                        .px(px(metrics.s(if compact { 10. } else { 13. })))
                        .flex()
                        .items_center()
                        .gap(px(metrics.s(if compact { 5. } else { 7. })))
                        .text_size(px(metrics.t(12.)))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(lerp_hsla(
                            colors::text_secondary(),
                            colors::text_primary(),
                            srv_hover,
                        ))
                        .on_hover(|hovered, window, cx| {
                            transitions::set_target(
                                "nav-server-btn",
                                if *hovered { 1.0 } else { 0.0 },
                                175,
                                window,
                                cx,
                            );
                        })
                        .on_click(move |_, _, cx| {
                            st.update(cx, |s, cx| s.open_profile_switcher(None, cx));
                        })
                        .child(hover_pill_layer(
                            srv_hover,
                            1.5 * scale,
                            radii::pill(),
                            lerp_hsla(colors::nav_pill_bg(), colors::pill_hover(), srv_hover),
                            lerp_hsla(colors::border_subtle(), colors::border_strong(), srv_hover),
                            colors::hover_glow(),
                            0.22,
                        ))
                        .child(icon(
                            IconName::Server,
                            metrics.s(13.),
                            lerp_hsla(colors::text_muted(), colors::text_primary(), srv_hover),
                        ))
                        .child(
                            div()
                                .max_w(px(metrics.s(if compact { 88. } else { 210. })))
                                .truncate()
                                .child(ellipsis(server_name)),
                        )
                        .when(offline, |b| {
                            b.child(
                                div()
                                    .id("nav-offline-badge")
                                    .px(px(metrics.s(7.)))
                                    .py(px(metrics.s(1.5)))
                                    .rounded(radii::pill())
                                    .bg(colors::amber_tint())
                                    .border_1()
                                    .border_color(colors::amber_border())
                                    .text_size(px(metrics.t(10.)))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(colors::amber_light())
                                    .child(tr("Offline")),
                            )
                        })
                })
                .child({
                    let st = entity.clone();
                    let p_hover = transitions::is_hover_animated("nav-profile-btn");
                    div()
                        .id("nav-profile-btn")
                        .relative()
                        .cursor(CursorStyle::PointingHand)
                        .h(px(pill_h))
                        .pl(px(metrics.s(5.)))
                        .pr(px(metrics.s(if compact { 9. } else { 13. })))
                        .flex()
                        .items_center()
                        .gap(px(metrics.s(if compact { 6. } else { 8. })))
                        .text_size(px(metrics.t(12.)))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(colors::text_primary())
                        .on_hover(|hovered, window, cx| {
                            transitions::set_target(
                                "nav-profile-btn",
                                if *hovered { 1.0 } else { 0.0 },
                                175,
                                window,
                                cx,
                            );
                        })
                        .on_click(move |_, _, cx| {
                            st.update(cx, |s, cx| {
                                s.open_profile_switcher(None, cx);
                            });
                        })
                        .child(hover_pill_layer(
                            p_hover,
                            1.5 * scale,
                            radii::pill(),
                            lerp_hsla(colors::nav_pill_bg(), colors::pill_hover(), p_hover),
                            lerp_hsla(colors::border_subtle(), colors::border_strong(), p_hover),
                            colors::hover_glow(),
                            0.22,
                        ))
                        .child(
                            div()
                                .relative()
                                .size(px(metrics.s(24.)))
                                .rounded(radii::pill())
                                .bg(colors::ink_alpha(0.09))
                                .border_1()
                                .border_color(colors::border_medium())
                                .overflow_hidden()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(metrics.t(11.)))
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(colors::text_primary())
                                .map(|el| {
                                    if let Some(url) = avatar_url.clone() {
                                        let init = avatar_initial.clone();
                                        el.child(
                                            circle_avatar_img("nav-user-avatar", url)
                                                .with_fallback(move || {
                                                    div()
                                                        .size_full()
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .child(init.clone())
                                                        .into_any_element()
                                                }),
                                        )
                                    } else {
                                        el.child(avatar_initial)
                                    }
                                }),
                        )
                        .child(
                            div()
                                .max_w(px(metrics.s(if compact { 70. } else { 110. })))
                                .truncate()
                                .child(ellipsis(username)),
                        )
                })
                .child({
                    let st = entity.clone();
                    let st_hover = transitions::is_hover_animated("nav-settings-btn");
                    div()
                        .id("nav-settings-btn")
                        .relative()
                        .cursor(CursorStyle::PointingHand)
                        .size(px(pill_h))
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_hover(|hovered, window, cx| {
                            transitions::set_target(
                                "nav-settings-btn",
                                if *hovered { 1.0 } else { 0.0 },
                                175,
                                window,
                                cx,
                            );
                        })
                        .on_click(move |_, _, cx| {
                            st.update(cx, |s, cx| {
                                s.active_modal = Some(ActiveModal::Settings(
                                    crate::ui::app_state::SettingsTab::HomeLayout,
                                ));
                                cx.notify();
                            });
                        })
                        .child(hover_pill_layer(
                            st_hover,
                            1.5 * scale,
                            radii::pill(),
                            lerp_hsla(colors::nav_pill_bg(), colors::pill_hover(), st_hover),
                            lerp_hsla(colors::border_subtle(), colors::border_strong(), st_hover),
                            colors::hover_glow(),
                            0.24,
                        ))
                        .child(icon(
                            IconName::Settings,
                            metrics.s(15.),
                            lerp_hsla(colors::text_secondary(), colors::text_primary(), st_hover),
                        ))
                }),
        )
        .when(state.syncplay_menu_open, |nav| {
            nav.child(render_syncplay_menu(
                entity,
                state.syncplay_group.clone(),
                state
                    .syncplay_groups
                    .iter()
                    .filter(|group| {
                        state
                            .syncplay_group
                            .as_ref()
                            .is_none_or(|active| active.group_id != group.group_id)
                    })
                    .cloned()
                    .collect(),
                syncplay_party_item(state),
                state.syncplay_groups_loading,
                nav_h,
                pad_x,
                metrics,
            ))
        })
}

fn render_syncplay_menu(
    entity: Entity<CrustyFinState>,
    current_group: Option<crate::backend::jellyfin::SyncPlayGroupInfo>,
    groups: Vec<crate::backend::jellyfin::SyncPlayGroupInfo>,
    party_item: Option<MediaItem>,
    loading: bool,
    nav_h: f32,
    pad_x: f32,
    metrics: &DisplayMetrics,
) -> impl IntoElement {
    let has_current_group = current_group.is_some();
    div()
        .id("nav-syncplay-menu")
        .absolute()
        .top(px(nav_h))
        .right(px(pad_x))
        .w(px(metrics.s(310.)))
        .flex()
        .flex_col()
        .gap(px(metrics.s(10.)))
        .p(px(metrics.s(14.)))
        .rounded(radii::control())
        .bg(colors::surface())
        .border_1()
        .border_color(colors::border_medium())
        .shadow_lg()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(metrics.s(8.)))
                .child(icon(
                    IconName::Users,
                    metrics.s(16.),
                    colors::text_primary(),
                ))
                .child(
                    div()
                        .text_size(px(metrics.t(13.)))
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(colors::text_primary())
                        .child(tr("Watch together")),
                ),
        )
        .when(current_group.is_none(), |panel| {
            panel.when_some(party_item.clone(), |panel, item| {
                let state = entity.clone();
                let title = item.title.clone();
                panel.child(
                    div()
                        .id("nav-syncplay-create")
                        .cursor(CursorStyle::PointingHand)
                        .px(px(metrics.s(10.)))
                        .py(px(metrics.s(8.)))
                        .rounded(radii::control())
                        .bg(colors::pill_surface())
                        .flex()
                        .items_center()
                        .gap(px(metrics.s(7.)))
                        .text_size(px(metrics.t(11.)))
                        .text_color(colors::text_primary())
                        .on_click(move |_, _, cx| {
                            state.update(cx, |state, cx| {
                                state.create_syncplay_group_for_item(item.clone(), cx);
                            });
                        })
                        .child(icon(IconName::Play, metrics.s(13.), colors::text_primary()))
                        .child(ellipsis(trf("Start party with {}", &[&title]))),
                )
            })
        })
        .when_some(current_group, |panel, group| {
            let state = entity.clone();
            panel
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(metrics.s(3.)))
                        .child(
                            div()
                                .text_size(px(metrics.t(12.)))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(colors::text_primary())
                                .child(group.group_name),
                        )
                        .child(
                            div()
                                .text_size(px(metrics.t(11.)))
                                .text_color(colors::text_secondary())
                                .child(trf(
                                    "{} participants",
                                    &[&group.participants.len().to_string()],
                                )),
                        ),
                )
                .child(
                    div()
                        .id("nav-syncplay-leave")
                        .cursor(CursorStyle::PointingHand)
                        .px(px(metrics.s(10.)))
                        .py(px(metrics.s(7.)))
                        .rounded(radii::control())
                        .bg(colors::pill_surface())
                        .text_size(px(metrics.t(11.)))
                        .text_color(colors::text_primary())
                        .on_click(move |_, _, cx| {
                            state.update(cx, |state, cx| state.leave_syncplay_group(cx));
                        })
                        .child(tr("Leave group")),
                )
        })
        .when(loading, |panel| {
            panel.child(
                div()
                    .text_size(px(metrics.t(11.)))
                    .text_color(colors::text_secondary())
                    .child(tr("Loading groups...")),
            )
        })
        .when(!loading && groups.is_empty(), |panel| {
            panel.child(
                div()
                    .text_size(px(metrics.t(11.)))
                    .text_color(colors::text_secondary())
                    .child(tr("No active groups. Start one to invite others.")),
            )
        })
        .when(
            !loading && !has_current_group && party_item.is_none(),
            |panel| {
                panel.child(
                    div()
                        .text_size(px(metrics.t(11.)))
                        .text_color(colors::text_secondary())
                        .child(tr("Open a movie or episode to start a watch party.")),
                )
            },
        )
        .children(groups.into_iter().map(|group| {
            let state = entity.clone();
            let group_for_join = group.clone();
            div()
                .id(SharedString::from(format!(
                    "nav-syncplay-join-{}",
                    group.group_id
                )))
                .cursor(CursorStyle::PointingHand)
                .px(px(metrics.s(9.)))
                .py(px(metrics.s(7.)))
                .rounded(radii::control())
                .bg(colors::pill_surface())
                .flex()
                .items_center()
                .justify_between()
                .gap(px(metrics.s(8.)))
                .on_click(move |_, _, cx| {
                    state.update(cx, |state, cx| {
                        state.join_syncplay_group(group_for_join.clone(), cx);
                    });
                })
                .child(
                    div()
                        .text_size(px(metrics.t(11.)))
                        .text_color(colors::text_primary())
                        .child(group.group_name),
                )
                .child(
                    div()
                        .text_size(px(metrics.t(10.)))
                        .text_color(colors::text_secondary())
                        .child(group.participants.len().to_string()),
                )
        }))
}

fn syncplay_party_item(state: &CrustyFinState) -> Option<MediaItem> {
    let active = state.active_session.as_ref()?;
    let candidates = [
        state.selected_media_for_details.as_ref(),
        state.hero_items.get(state.hero_index),
        state.continue_watching.first(),
        state.recently_added_movies.first(),
        state.movies_catalog.first(),
    ];
    candidates
        .into_iter()
        .flatten()
        .find(|item| {
            item.media_type.as_deref().is_some_and(|kind| {
                ["Movie", "Episode", "Video", "MusicVideo"]
                    .iter()
                    .any(|supported| kind.eq_ignore_ascii_case(supported))
            }) && state.session_for_item(item).is_some_and(|item_session| {
                item_session.user_id == active.user_id
                    && crate::backend::normalizer::server_urls_equal(
                        &item_session.server_url,
                        &active.server_url,
                    )
            })
        })
        .cloned()
}

fn nav_pill(
    id: impl Into<SharedString>,
    ic: IconName,
    label: impl Into<SharedString>,
    active: bool,
    pill_h: f32,
    font_sz: f32,
    scale: f32,
    compact: bool,
    on_click: impl Fn(&mut gpui::App) + 'static,
) -> impl IntoElement {
    let key: SharedString = id.into();
    let key_hover = key.clone();
    let hover_t = transitions::is_hover_animated(key.as_ref());
    let icon_color = if active {
        colors::on_accent()
    } else {
        lerp_hsla(colors::text_secondary(), colors::text_primary(), hover_t)
    };
    let text_color = if active {
        colors::on_accent()
    } else {
        lerp_hsla(colors::text_secondary(), colors::text_primary(), hover_t)
    };
    let bg = if active {
        colors::accent()
    } else {
        lerp_hsla(colors::nav_pill_bg(), colors::pill_hover(), hover_t)
    };
    let border = if active {
        colors::accent()
    } else {
        lerp_hsla(colors::border_subtle(), colors::border_strong(), hover_t)
    };

    div()
        .id(key)
        .relative()
        .flex_shrink_0()
        .cursor(CursorStyle::PointingHand)
        .min_h(px(pill_h))
        .px(px((if compact { 9.5 } else { 14.0 } * scale).round()))
        .py(px((4.0 * scale).round()))
        .flex()
        .items_center()
        .gap(px((if compact { 5.0 } else { 7.0 } * scale).round()))
        .text_size(px(font_sz))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(text_color)
        .on_hover(move |hovered, window, cx| {
            transitions::set_target(
                key_hover.as_ref(),
                if *hovered { 1.0 } else { 0.0 },
                175,
                window,
                cx,
            );
        })
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            on_click(cx);
        })
        .child(hover_pill_layer(
            hover_t,
            1.5 * scale,
            radii::pill(),
            bg,
            border,
            colors::hover_glow(),
            if active { 0.28 } else { 0.22 },
        ))
        .child(icon(ic, 14.0 * scale, icon_color))
        .child(label.into())
}
