use gpui::{
    AnimationExt, ClipboardItem, CursorStyle, Entity, IntoElement, MouseButton, SharedString,
    Window, div, prelude::*, px,
};

use crate::backend::models::federated_source_labels;

use crate::backend::normalizer::{build_stream_url_with_options, redact_url_token};
use crate::ui::app_state::{ActiveModal, ContextMenuState, CrustyFinState};
use crate::ui::icons::{IconName, icon};
use crate::ui::theme::{AmbientPagePalette, colors, hover_pill_layer, lerp_hsla, radii};
use crate::ui::transitions;
use crate::ui::widgets::text_input::TextInputMenuRequest;

/// Returns `true` for item types that represent concrete playable media streams
/// (movies, episodes, videos, audio) and `false` for containers/collections such
/// as Series, Seasons, Artists, Albums, Playlists, BoxSets, or People.
pub fn supports_media_info(media_type: Option<&str>) -> bool {
    let Some(t) = media_type.map(str::trim).filter(|s| !s.is_empty()) else {
        return true;
    };
    !(t.eq_ignore_ascii_case("Series")
        || t.eq_ignore_ascii_case("Season")
        || t.eq_ignore_ascii_case("MusicArtist")
        || t.eq_ignore_ascii_case("MusicAlbum")
        || t.eq_ignore_ascii_case("Playlist")
        || t.eq_ignore_ascii_case("BoxSet")
        || t.eq_ignore_ascii_case("Person")
        || t.eq_ignore_ascii_case("Folder")
        || t.eq_ignore_ascii_case("CollectionFolder"))
}

pub fn render_context_menu(
    menu: &ContextMenuState,
    state: &CrustyFinState,
    entity: Entity<CrustyFinState>,
    ambient: Option<&AmbientPagePalette>,
    window: &Window,
) -> impl IntoElement {
    let vp = window.viewport_size();
    let item = menu.item.clone();
    let show_media_info = supports_media_info(item.media_type.as_deref());
    let can_open_series = item
        .media_type
        .as_deref()
        .is_some_and(|t| t.eq_ignore_ascii_case("Episode"))
        && item.series_id.as_deref().is_some_and(|s| !s.is_empty());
    let hide_copy_url = item
        .media_type
        .as_deref()
        .map(|t| {
            t.eq_ignore_ascii_case("Season")
                || t.eq_ignore_ascii_case("MusicArtist")
                || t.eq_ignore_ascii_case("Person")
        })
        .unwrap_or(false);
    // A title on Continue Watching or Next Up can be taken off it from anywhere.
    let in_continue_watching = state.continue_watching_card(&item).is_some();
    let in_next_up = state.next_up_card(&item).is_some();
    let menu_w = px(if in_continue_watching {
        crate::ui::theme::ft(262.).max(224.)
    } else {
        224.
    });
    // Editing images/metadata, Identify and Refresh need an administrator; for other users the
    // server answers 403, so only offer them when the account isn't known to be a regular user.
    // With several servers, the server holding the item (or the version picked) decides.
    let (admin_origin, admin_id) = state.admin_target(&item);
    let show_admin = state.is_admin_for(admin_origin.as_deref()) == Some(true);
    // An item with several files (a 4K and a 1080p copy, a director's cut) can be played in
    // any of them from here, so episodes get the choice movies have on their details page.
    let versions: Vec<_> = item
        .media_sources
        .as_deref()
        .filter(|s| s.len() > 1)
        .map(|s| {
            let labels = federated_source_labels(s, state.show_server_badges(), &item.title);
            s.iter()
                .zip(labels)
                .map(|(src, label)| (src.key(), label))
                .collect()
        })
        .unwrap_or_default();
    let rows = (can_open_series as u8)
        + (in_continue_watching as u8)
        + (in_next_up as u8)
        + if show_admin { 4u8 } else { 0 }
        + (show_media_info as u8)
        + (!hide_copy_url as u8)
        + versions.len().min(20) as u8;
    let menu_h = px(8. + f32::from(rows.max(1)) * 40. + if versions.is_empty() { 0. } else { 38. });
    let panel_bg = ambient
        .map(|a| a.popover_bg())
        .unwrap_or_else(colors::popover_bg);
    let panel_border = ambient
        .map(|a| a.popover_border())
        .unwrap_or_else(colors::border_medium);
    let left = menu
        .position
        .x
        .min((vp.width - menu_w - px(12.)).max(px(12.)));
    let top = menu
        .position
        .y
        .min((vp.height - menu_h - px(12.)).max(px(12.)));
    // The selected version's file (or the first version), on the server that holds it.
    let active_source_override = state
        .selected_media_for_details
        .as_ref()
        .filter(|d| d.same_card(&item))
        .and(state.selected_source.as_ref());
    let stream_url = state
        .playback_target(&item, active_source_override)
        .map(|(target, sess)| {
            let is_audio = target
                .media_type
                .as_deref()
                .map(|t| t.eq_ignore_ascii_case("Audio"))
                .unwrap_or(false);
            build_stream_url_with_options(
                &sess.server_url,
                &target.id,
                active_source_override
                    .and_then(|sid| {
                        target
                            .media_sources
                            .as_ref()?
                            .iter()
                            .find(|s| s.matches(sid))
                            .map(|s| s.id.as_str())
                    })
                    .or_else(|| {
                        target
                            .media_sources
                            .as_ref()
                            .and_then(|s| s.first())
                            .map(|s| s.id.as_str())
                    }),
                is_audio,
            )
        });

    div()
        .id("ctx-menu-backdrop")
        .occlude()
        .absolute()
        .inset_0()
        .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Left, {
            let st = entity.clone();
            move |_, _, cx| {
                st.update(cx, |s, cx| {
                    s.context_menu = None;
                    cx.notify();
                });
            }
        })
        .on_mouse_down(MouseButton::Right, {
            let st = entity.clone();
            move |_, _, cx| {
                st.update(cx, |s, cx| {
                    s.context_menu = None;
                    cx.notify();
                });
            }
        })
        .child(
            div()
                .id("ctx-menu-panel")
                .absolute()
                .left(left)
                .top(top)
                .w(menu_w)
                .p(px(6.))
                .rounded(radii::control())
                .bg(panel_bg)
                .border_1()
                .border_color(panel_border)
                .shadow_lg()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .flex()
                .flex_col()
                .gap(px(2.))
                .when(!versions.is_empty(), |col| {
                    let has_more = can_open_series
                        || in_continue_watching
                        || in_next_up
                        || show_admin
                        || show_media_info
                        || !hide_copy_url;
                    col.child(
                        div()
                            .px(px(10.))
                            .pt(px(6.))
                            .pb(px(2.))
                            .text_size(px(crate::ui::theme::ft(10.)))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(colors::text_subtle())
                            .child("PLAY VERSION"),
                    )
                    .children(versions.iter().enumerate().map(|(idx, (sid, label))| {
                        let st = entity.clone();
                        let item_c = item.clone();
                        let sid = sid.clone();
                        ctx_row_inner(
                            format!("ctx-version-{idx}"),
                            IconName::PlayFilled,
                            label.clone(),
                            false,
                            move |_, _, cx| {
                                st.update(cx, |s, cx| {
                                    s.context_menu = None;
                                    s.play_item(
                                        item_c.clone(),
                                        Some(sid.clone()),
                                        None,
                                        None,
                                        true,
                                        cx,
                                    );
                                });
                            },
                        )
                    }))
                    .when(has_more, |col| {
                        col.child(div().h(px(1.)).my(px(4.)).bg(colors::border_subtle()))
                    })
                })
                .when(rows == 0, |col| {
                    col.child(
                        div()
                            .px(px(10.))
                            .py(px(9.))
                            .text_size(px(crate::ui::theme::ft(12.)))
                            .text_color(colors::text_muted())
                            .child("No actions available"),
                    )
                })
                .when(can_open_series, |col| {
                    let st = entity.clone();
                    let ep_c = item.clone();
                    col.child(ctx_row(
                        "ctx-go-to-series",
                        IconName::Tv,
                        "Go to Series",
                        move |cx| {
                            st.update(cx, |s, cx| {
                                s.context_menu = None;
                                s.open_series_of(&ep_c, cx);
                            });
                        },
                    ))
                })
                .when(in_continue_watching, |col| {
                    let st = entity.clone();
                    let item_c = item.clone();
                    col.child(ctx_row(
                        "ctx-remove-continue-watching",
                        IconName::X,
                        "Remove from Continue Watching",
                        move |cx| {
                            st.update(cx, |s, cx| {
                                s.context_menu = None;
                                s.remove_from_continue_watching(&item_c, cx);
                            });
                        },
                    ))
                })
                .when(in_next_up, |col| {
                    let st = entity.clone();
                    let item_c = item.clone();
                    col.child(ctx_row(
                        "ctx-remove-next-up",
                        IconName::X,
                        "Remove from Next Up",
                        move |cx| {
                            st.update(cx, |s, cx| {
                                s.context_menu = None;
                                s.remove_from_next_up(&item_c, cx);
                            });
                        },
                    ))
                })
                .when(show_admin, |col| {
                    col.child(ctx_row(
                        "ctx-edit-images",
                        IconName::Image,
                        "Edit images",
                        {
                            let st = entity.clone();
                            let item_id = admin_id.clone();
                            let origin = admin_origin.clone();
                            let item_name = item.title.clone();
                            let item_type = item.media_type.clone();
                            move |cx| {
                                st.update(cx, |s, cx| {
                                    s.context_menu = None;
                                    s.active_modal = Some(ActiveModal::EditImages {
                                        item_id: item_id.clone(),
                                        item_name: item_name.clone(),
                                        item_type: item_type.clone(),
                                        origin: origin.clone(),
                                    });
                                    cx.notify();
                                });
                            }
                        },
                    ))
                })
                .when(show_admin, |col| {
                    col.child(ctx_row(
                        "ctx-edit-metadata",
                        IconName::Edit3,
                        "Edit metadata",
                        {
                            let st = entity.clone();
                            let item_id = admin_id.clone();
                            let origin = admin_origin.clone();
                            let item_name = item.title.clone();
                            let item_type = item.media_type.clone();
                            move |cx| {
                                st.update(cx, |s, cx| {
                                    s.context_menu = None;
                                    s.active_modal = Some(ActiveModal::EditMetadata {
                                        item_id: item_id.clone(),
                                        item_name: item_name.clone(),
                                        item_type: item_type.clone(),
                                        initial_identify: false,
                                        origin: origin.clone(),
                                    });
                                    cx.notify();
                                });
                            }
                        },
                    ))
                })
                .when(show_admin, |col| {
                    col.child(ctx_row("ctx-identify", IconName::Search, "Identify", {
                        let st = entity.clone();
                        let item_id = admin_id.clone();
                        let origin = admin_origin.clone();
                        let item_name = item.title.clone();
                        let item_type = item.media_type.clone();
                        move |cx| {
                            st.update(cx, |s, cx| {
                                s.context_menu = None;
                                s.active_modal = Some(ActiveModal::EditMetadata {
                                    item_id: item_id.clone(),
                                    item_name: item_name.clone(),
                                    item_type: item_type.clone(),
                                    initial_identify: true,
                                    origin: origin.clone(),
                                });
                                cx.notify();
                            });
                        }
                    }))
                })
                .when(show_media_info, |col| {
                    let st = entity.clone();
                    let item_id = admin_id.clone();
                    let origin = admin_origin.clone();
                    col.child(ctx_row(
                        "ctx-media-info",
                        IconName::Info,
                        "Media Info",
                        move |cx| {
                            st.update(cx, |s, cx| {
                                s.context_menu = None;
                                s.active_modal =
                                    Some(ActiveModal::MediaInfo(item_id.clone(), origin.clone()));
                                cx.notify();
                            });
                        },
                    ))
                })
                .when(show_admin, |col| {
                    col.child(ctx_row(
                        "ctx-refresh-meta",
                        IconName::RefreshCw,
                        "Refresh metadata",
                        {
                            let st = entity.clone();
                            let item_c = item.clone();
                            move |cx| {
                                st.update(cx, |s, cx| {
                                    s.context_menu = None;
                                    s.refresh_metadata_for(item_c.clone(), cx);
                                });
                            }
                        },
                    ))
                })
                .when(!hide_copy_url, |col| {
                    col.when(
                        can_open_series
                            || in_continue_watching
                            || in_next_up
                            || show_admin
                            || show_media_info,
                        |col| col.child(div().h(px(1.)).my(px(4.)).bg(colors::border_subtle())),
                    )
                    .child(ctx_row(
                        "ctx-copy-url",
                        IconName::Copy,
                        "Copy Stream URL",
                        {
                            let st = entity.clone();
                            let url_opt = stream_url;
                            move |cx| {
                                if let Some(u) = url_opt.clone() {
                                    let safe = redact_url_token(&u);
                                    cx.write_to_clipboard(ClipboardItem::new_string(safe));
                                    st.update(cx, |s, cx| {
                                        s.context_menu = None;
                                        s.show_toast(
                                            "Copied stream URL (token omitted) to clipboard",
                                            false,
                                            cx,
                                        );
                                    });
                                } else {
                                    st.update(cx, |s, cx| {
                                        s.context_menu = None;
                                        s.show_toast("No active session for stream URL", true, cx);
                                    });
                                }
                            }
                        },
                    ))
                })
                .with_animation(
                    "ctx-menu-fade",
                    gpui::Animation::new(std::time::Duration::from_millis(120))
                        .with_easing(gpui::ease_out_quint()),
                    |el, delta| el.opacity(0.15 + delta * 0.85),
                ),
        )
}

fn ctx_row(
    id: &'static str,
    ic: IconName,
    label: &'static str,
    on_click: impl Fn(&mut gpui::App) + 'static,
) -> impl IntoElement {
    ctx_row_inner(id, ic, label, false, move |_, _, cx| on_click(cx))
}

fn ctx_row_window(
    id: &'static str,
    ic: IconName,
    label: &'static str,
    disabled: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    ctx_row_inner(id, ic, label, disabled, on_click)
}

fn ctx_row_inner(
    id: impl Into<SharedString>,
    ic: IconName,
    label: impl Into<SharedString>,
    disabled: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let id: SharedString = id.into();
    let row_t = if disabled {
        0.0
    } else {
        transitions::is_hover_animated(&id)
    };
    let hover_key = id.clone();
    div()
        .id(id)
        .relative()
        .cursor(if disabled {
            CursorStyle::Arrow
        } else {
            CursorStyle::PointingHand
        })
        .w_full()
        .px(px(10.))
        .py(px(8.))
        .flex()
        .items_center()
        .gap(px(10.))
        .text_size(px(crate::ui::theme::ft(13.)))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(if disabled {
            colors::text_subtle()
        } else {
            lerp_hsla(colors::text_secondary(), colors::text_primary(), row_t)
        })
        .when(!disabled, |el| {
            el.on_hover(move |hovered, window, cx| {
                transitions::set_target(
                    &hover_key,
                    if *hovered { 1.0 } else { 0.0 },
                    160,
                    window,
                    cx,
                );
            })
            .on_click(move |ev, win, cx| on_click(ev, win, cx))
        })
        .child(hover_pill_layer(
            row_t,
            1.0,
            px(8.),
            lerp_hsla(gpui::rgba(0x00000000).into(), colors::pill_hover(), row_t),
            lerp_hsla(
                gpui::rgba(0x00000000).into(),
                colors::border_subtle(),
                row_t,
            ),
            colors::hover_glow(),
            if disabled { 0.0 } else { 0.16 },
        ))
        .child(icon(
            ic,
            14.,
            if disabled {
                colors::text_subtle()
            } else {
                lerp_hsla(colors::text_muted(), colors::text_primary(), row_t)
            },
        ))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(crate::ui::widgets::ellipsis_text::ellipsis(label)),
        )
}

pub fn render_text_input_context_menu(
    req: &TextInputMenuRequest,
    entity: Entity<CrustyFinState>,
    cx_app: &gpui::App,
    window: &Window,
) -> impl IntoElement {
    let vp = window.viewport_size();
    let menu_w = px(196.);
    let menu_h = px(208.);
    let left = req
        .position
        .x
        .min((vp.width - menu_w - px(12.)).max(px(12.)));
    let top = req
        .position
        .y
        .min((vp.height - menu_h - px(12.)).max(px(12.)));

    let input_read = req.entity.read(cx_app);
    let has_sel = input_read.has_selection();
    let is_empty = input_read.is_empty();
    let is_pw = input_read.is_password_field();
    let has_clip = cx_app
        .read_from_clipboard()
        .and_then(|c| c.text())
        .map(|s| !s.is_empty())
        .unwrap_or(false);

    let inp_cut = req.entity.clone();
    let inp_copy = req.entity.clone();
    let inp_paste = req.entity.clone();
    let inp_sel = req.entity.clone();
    let inp_clr = req.entity.clone();

    let st_cut = entity.clone();
    let st_copy = entity.clone();
    let st_paste = entity.clone();
    let st_sel = entity.clone();
    let st_clr = entity.clone();

    div()
        .id("txt-ctx-backdrop")
        .occlude()
        .absolute()
        .inset_0()
        .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Left, {
            let st = entity.clone();
            move |_, _, cx| {
                st.update(cx, |s, cx| {
                    s.text_input_menu = None;
                    cx.notify();
                });
                cx.stop_propagation();
            }
        })
        .on_mouse_down(MouseButton::Right, {
            let st = entity.clone();
            move |_, _, cx| {
                st.update(cx, |s, cx| {
                    s.text_input_menu = None;
                    cx.notify();
                });
                cx.stop_propagation();
            }
        })
        .child(
            div()
                .id("txt-ctx-panel")
                .absolute()
                .left(left)
                .top(top)
                .w(menu_w)
                .p(px(6.))
                .rounded(radii::control())
                .bg(colors::popover_bg())
                .border_1()
                .border_color(colors::border_medium())
                .shadow_2xl()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(ctx_row_window(
                    "txt-ctx-cut",
                    IconName::Trash2,
                    "Cut",
                    !has_sel || is_pw,
                    move |_, window, cx| {
                        inp_cut.update(cx, |i, cx| {
                            i.focus(window);
                            i.perform_cut(window, cx);
                        });
                        st_cut.update(cx, |s, cx| {
                            s.text_input_menu = None;
                            cx.notify();
                        });
                    },
                ))
                .child(ctx_row_window(
                    "txt-ctx-copy",
                    IconName::Copy,
                    "Copy",
                    !has_sel || is_pw,
                    move |_, _, cx| {
                        inp_copy.update(cx, |i, cx| {
                            i.perform_copy(cx);
                        });
                        st_copy.update(cx, |s, cx| {
                            s.text_input_menu = None;
                            cx.notify();
                        });
                    },
                ))
                .child(ctx_row_window(
                    "txt-ctx-paste",
                    IconName::Edit3,
                    "Paste",
                    !has_clip,
                    move |_, window, cx| {
                        inp_paste.update(cx, |i, cx| {
                            i.focus(window);
                            i.perform_paste(window, cx);
                        });
                        st_paste.update(cx, |s, cx| {
                            s.text_input_menu = None;
                            cx.notify();
                        });
                    },
                ))
                .child(div().h(px(1.)).my(px(3.)).bg(colors::border_subtle()))
                .child(ctx_row_window(
                    "txt-ctx-select-all",
                    IconName::CheckCircle2,
                    "Select All",
                    is_empty,
                    move |_, window, cx| {
                        inp_sel.update(cx, |i, cx| {
                            i.focus(window);
                            i.perform_select_all(cx);
                        });
                        st_sel.update(cx, |s, cx| {
                            s.text_input_menu = None;
                            cx.notify();
                        });
                    },
                ))
                .child(ctx_row_window(
                    "txt-ctx-clear",
                    IconName::X,
                    "Clear",
                    is_empty,
                    move |_, window, cx| {
                        inp_clr.update(cx, |i, cx| {
                            i.focus(window);
                            i.perform_clear(cx);
                        });
                        st_clr.update(cx, |s, cx| {
                            s.text_input_menu = None;
                            cx.notify();
                        });
                    },
                ))
                .with_animation(
                    "txt-ctx-fade",
                    gpui::Animation::new(std::time::Duration::from_millis(110))
                        .with_easing(gpui::ease_out_quint()),
                    |el, delta| el.opacity(0.15 + delta * 0.85),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_info_is_only_offered_for_playable_items_not_series_or_seasons() {
        assert!(supports_media_info(Some("Movie")));
        assert!(supports_media_info(Some("Episode")));
        assert!(supports_media_info(Some("Video")));
        assert!(supports_media_info(None));
        assert!(!supports_media_info(Some("Series")));
        assert!(!supports_media_info(Some("series")));
        assert!(!supports_media_info(Some("Season")));
        assert!(!supports_media_info(Some("MusicArtist")));
        assert!(!supports_media_info(Some("MusicAlbum")));
        assert!(!supports_media_info(Some("Playlist")));
        assert!(!supports_media_info(Some("Person")));
    }
}
