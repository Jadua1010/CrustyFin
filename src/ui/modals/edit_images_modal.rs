use crate::ui::widgets::ellipsis_text::ellipsis;
use gpui::{
    AnimationExt, AppContext, Context, CursorStyle, Entity, IntoElement, ObjectFit, SharedString,
    SharedUri, Window, div, img, prelude::*, px,
};
use std::collections::HashSet;

use crate::backend::{
    models::{
        LocalImageItem, RemoteImageItem, RemoteImageSort, preview_aspect_ratio, sort_remote_images,
    },
    normalizer::normalize_server_url,
};
use crate::ui::app_state::{ActiveModal, CrustyFinState};
use crate::ui::icons::{IconName, icon, spinner};
use crate::ui::theme::{self, colors, radii};
use crate::ui::widgets::text_input::TextInput;

const IMAGE_TYPES: &[&str] = &[
    "Primary",
    "Backdrop",
    "Logo",
    "Thumb",
    "Banner",
    "Art",
    "Disc",
    "Box",
    "Screenshot",
    "Menu",
];

/// Remote results drawn per "Show more" step; fills whole rows at 2, 3, 4 or 5 columns.
const REMOTE_PAGE: usize = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditImagesView {
    Overview,
    Search,
}

pub struct EditImagesModal {
    app_state: Entity<CrustyFinState>,
    item_id: String,
    item_name: String,
    /// The server the item is on; `None` for the signed-in server.
    origin: Option<String>,
    view: EditImagesView,

    local_images: Vec<LocalImageItem>,
    loading_local: bool,
    cache_bust: u64,

    // Search view state
    search_type: String,
    search_provider: String,
    include_all_languages: bool,
    remote_images: Vec<RemoteImageItem>,
    remote_sort: RemoteImageSort,
    remote_visible: usize,
    available_providers: Vec<String>,
    loading_remote: bool,
    downloading_urls: HashSet<String>,
    downloaded_urls: HashSet<String>,

    // Direct URL modal prompt & safety state
    url_prompt_type: Option<String>,
    url_input: Entity<TextInput>,
    remote_generation: u64,
    confirm_delete_key: Option<String>,
}

impl EditImagesModal {
    /// Escape inside this dialog: backs out of what is open within it and returns `true`, or
    /// returns `false` when nothing is, so the dialog itself closes.
    pub fn back_out(&mut self, cx: &mut Context<Self>) -> bool {
        let closed_prompt = self.url_prompt_type.take().is_some();
        let disarmed = self.confirm_delete_key.take().is_some();
        if closed_prompt || disarmed {
            cx.notify();
            return true;
        }
        if self.view == EditImagesView::Search {
            self.view = EditImagesView::Overview;
            cx.notify();
            return true;
        }
        false
    }

    pub fn new(
        app_state: Entity<CrustyFinState>,
        item_id: String,
        item_name: String,
        origin: Option<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        let url_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder("https://image.tmdb.org/t/p/original/...")
                .monospace(true)
        });
        let mut this = Self {
            app_state,
            item_id,
            item_name,
            origin,
            view: EditImagesView::Overview,
            local_images: Vec::new(),
            loading_local: true,
            cache_bust: 1,
            search_type: "Primary".into(),
            search_provider: "all".into(),
            include_all_languages: false,
            remote_images: Vec::new(),
            remote_sort: RemoteImageSort::default(),
            remote_visible: REMOTE_PAGE,
            available_providers: Vec::new(),
            loading_remote: false,
            downloading_urls: HashSet::new(),
            downloaded_urls: HashSet::new(),
            url_prompt_type: None,
            url_input,
            remote_generation: 0,
            confirm_delete_key: None,
        };
        this.load_local_images(cx);
        this
    }

    fn load_local_images(&mut self, cx: &mut Context<Self>) {
        let Some(sess) = self
            .app_state
            .read(cx)
            .admin_session(self.origin.as_deref())
        else {
            self.loading_local = false;
            return;
        };
        let jf = self.app_state.read(cx).jellyfin.clone();
        let iid = self.item_id.clone();
        self.loading_local = true;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let res = crate::tokio_rt::run_tokio(async move {
                jf.fetch_typed_item_images(&sess.server_url, &iid, &sess.token)
                    .await
            })
            .await;

            let _ = this.update(cx, |this, cx| {
                this.loading_local = false;
                match res {
                    Ok(list) => {
                        this.local_images = list;
                    }
                    Err(e) => {
                        this.app_state.update(cx, |s, cx| {
                            s.show_toast(
                                format!(
                                    "Failed loading local images: {}",
                                    crate::backend::jellyfin::user_facing_error(&e)
                                ),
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

    fn open_search_for(&mut self, img_type: &str, cx: &mut Context<Self>) {
        self.search_type = img_type.to_string();
        // What was armed or asked on the overview doesn't carry over to the search.
        self.confirm_delete_key = None;
        self.url_prompt_type = None;
        self.view = EditImagesView::Search;
        self.fetch_remote(cx);
    }

    fn fetch_remote(&mut self, cx: &mut Context<Self>) {
        let Some(sess) = self
            .app_state
            .read(cx)
            .admin_session(self.origin.as_deref())
        else {
            return;
        };
        let jf = self.app_state.read(cx).jellyfin.clone();
        let iid = self.item_id.clone();
        let stype = self.search_type.clone();
        let all_lang = self.include_all_languages;
        let prov = self.search_provider.clone();

        self.remote_generation = self.remote_generation.wrapping_add(1);
        let expected_gen = self.remote_generation;
        self.loading_remote = true;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let res = crate::tokio_rt::run_tokio(async move {
                jf.get_remote_images(
                    &sess.server_url,
                    &iid,
                    Some(&stype),
                    all_lang,
                    Some(&prov),
                    &sess.token,
                )
                .await
            })
            .await;

            let _ = this.update(cx, |this, cx| {
                if this.remote_generation != expected_gen {
                    return;
                }
                this.loading_remote = false;
                match res {
                    Ok(r) => {
                        this.remote_images = r.images;
                        sort_remote_images(&mut this.remote_images, this.remote_sort);
                        this.remote_visible = REMOTE_PAGE;
                        if !r.providers.is_empty() {
                            this.available_providers = r.providers;
                        }
                    }
                    Err(e) => {
                        this.remote_images.clear();
                        this.app_state.update(cx, |s, cx| {
                            s.show_toast(
                                format!(
                                    "Failed searching remote artwork: {}",
                                    crate::backend::jellyfin::user_facing_error(&e)
                                ),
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

    fn set_remote_sort(&mut self, sort: RemoteImageSort, cx: &mut Context<Self>) {
        if self.remote_sort == sort {
            return;
        }
        self.remote_sort = sort;
        sort_remote_images(&mut self.remote_images, sort);
        self.remote_visible = REMOTE_PAGE;
        cx.notify();
    }

    fn download_image(
        &mut self,
        image_type: String,
        image_url: String,
        provider_name: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(sess) = self
            .app_state
            .read(cx)
            .admin_session(self.origin.as_deref())
        else {
            return;
        };
        let jf = self.app_state.read(cx).jellyfin.clone();
        let iid = self.item_id.clone();
        let url_key = image_url.clone();
        self.downloading_urls.insert(url_key.clone());
        cx.notify();

        cx.spawn(async move |this, cx| {
            let res = crate::tokio_rt::run_tokio(async move {
                jf.download_remote_image(
                    &sess.server_url,
                    &iid,
                    &image_type,
                    &image_url,
                    provider_name.as_deref(),
                    &sess.token,
                )
                .await
            })
            .await;

            let _ = this.update(cx, |this, cx| {
                this.downloading_urls.remove(&url_key);
                match res {
                    Ok(_) => {
                        this.downloaded_urls.insert(url_key);
                        this.cache_bust += 1;
                        this.load_local_images(cx);
                        this.app_state.update(cx, |s, cx| {
                            s.show_toast("Image saved to Jellyfin library", false, cx);
                            s.reload_active_item_after_edit(cx);
                        });
                    }
                    Err(e) => {
                        this.app_state.update(cx, |s, cx| {
                            s.show_toast(format!("Failed to apply image: {}", e), true, cx);
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn delete_local_image(&mut self, img_type: String, idx: Option<i32>, cx: &mut Context<Self>) {
        let confirm_key = format!(
            "{}:{}",
            img_type,
            idx.map(|i| i.to_string()).unwrap_or_default()
        );
        if self.confirm_delete_key.as_deref() != Some(confirm_key.as_str()) {
            self.confirm_delete_key = Some(confirm_key);
            self.app_state.update(cx, |s, cx| {
                s.show_toast(
                    "Click delete again to permanently remove this artwork",
                    false,
                    cx,
                );
            });
            cx.notify();
            return;
        }
        self.confirm_delete_key = None;
        let Some(sess) = self
            .app_state
            .read(cx)
            .admin_session(self.origin.as_deref())
        else {
            return;
        };
        let jf = self.app_state.read(cx).jellyfin.clone();
        let iid = self.item_id.clone();
        cx.spawn(async move |this, cx| {
            let res = crate::tokio_rt::run_tokio(async move {
                jf.delete_item_image(&sess.server_url, &iid, &img_type, idx, &sess.token)
                    .await
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(_) => {
                        this.cache_bust += 1;
                        this.load_local_images(cx);
                        this.app_state.update(cx, |s, cx| {
                            s.show_toast("Deleted image", false, cx);
                            s.reload_active_item_after_edit(cx);
                        });
                    }
                    Err(e) => {
                        this.app_state.update(cx, |s, cx| {
                            s.show_toast(
                                format!(
                                    "Failed deleting image: {}",
                                    crate::backend::jellyfin::user_facing_error(&e)
                                ),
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
}

impl Render for EditImagesModal {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        super::modal_backdrop("edit-img-backdrop")
            .items_center()
            .p(px(24.))
            .child(
                div()
                    .id("edit-img-panel")
                    .w(px(1080.))
                    .max_w_full()
                    .max_h(px(800.))
                    .max_h_full()
                    .rounded(radii::modal())
                    .bg(colors::modal_edit_images())
                    .border_1()
                    .border_color(colors::border_subtle())
                    .shadow_2xl()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    // Header
                    .child(
                        div()
                            .px(px(24.))
                            .py(px(18.))
                            .border_b_1()
                            .border_color(colors::border_faint())
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(16.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .flex()
                                    .items_center()
                                    .gap(px(10.))
                                    .when(self.view == EditImagesView::Search, |r| {
                                        r.child(
                                            div()
                                                .id("ei-back-over")
                                                .flex_shrink_0()
                                                .cursor(CursorStyle::PointingHand)
                                                .size(px(30.))
                                                .rounded(radii::pill())
                                                .bg(colors::pill_surface())
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.view = EditImagesView::Overview;
                                                    cx.notify();
                                                }))
                                                .child(icon(IconName::ArrowLeft, 14., colors::text_primary())),
                                        )
                                    })
                                    .child(div().flex_shrink_0().child(icon(IconName::Image, 18., colors::emerald_light())))
                                    .child(
                                        div()
                                            .min_w(px(0.))
                                            .truncate()
                                            .text_size(px(crate::ui::theme::ft(17.)))
                                            .font_weight(gpui::FontWeight::BLACK)
                                            .text_color(colors::text_primary())
                                            .child(ellipsis(format!("Edit Images — {}", self.item_name))),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .when(self.view == EditImagesView::Overview, |r| {
                                        r.child(
                                            div()
                                                .id("ei-jump-meta")
                                                .cursor(CursorStyle::PointingHand)
                                                .px(px(12.))
                                                .py(px(7.))
                                                .rounded(radii::pill())
                                                .bg(colors::pill_surface())
                                                .border_1()
                                                .border_color(colors::border_subtle())
                                                .hover(|s| {
                                                    s.bg(colors::pill_hover())
                                                        .border_color(colors::border_medium())
                                                })
                                                .flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .text_size(px(crate::ui::theme::ft(12.)))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(colors::text_secondary())
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    let iid = this.item_id.clone();
                                                    let iname = this.item_name.clone();
                                                    this.app_state.update(cx, |s, cx| {
                                                        s.active_modal =
                                                            Some(ActiveModal::EditMetadata {
                                                                item_id: iid,
                                                                item_name: iname,
                                                                item_type: None,
                                                                initial_identify: false,
                                                                origin: this.origin.clone(),
                                                            });
                                                        cx.notify();
                                                    });
                                                }))
                                                .child(icon(
                                                    IconName::Edit3,
                                                    13.,
                                                    colors::emerald_light(),
                                                ))
                                                .child("Edit Metadata"),
                                        )
                                        .child(
                                            div()
                                                .id("ei-browse-remote")
                                                .cursor(CursorStyle::PointingHand)
                                                .px(px(14.))
                                                .py(px(7.))
                                                .rounded(radii::pill())
                                                .bg(colors::accent())
                                                .flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .text_size(px(crate::ui::theme::ft(12.)))
                                                .font_weight(gpui::FontWeight::EXTRA_BOLD)
                                                .text_color(colors::on_accent())
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.open_search_for("Primary", cx);
                                                }))
                                                .child(icon(IconName::Search, 13., colors::on_accent()))
                                                .child("Search Online Art"),
                                        )
                                    })
                                    .child(
                                        div()
                                            .id("ei-close")
                                            .flex_shrink_0()
                                            .cursor(CursorStyle::PointingHand)
                                            .size(px(32.))
                                            .rounded(radii::pill())
                                            .bg(colors::pill_surface())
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
                                    ),
                            ),
                    )
                    // Direct URL sub-bar when toggled
                    .when_some(self.url_prompt_type.clone(), |col, utype| {
                        col.child(
                            div()
                                .px(px(24.))
                                .py(px(12.))
                                .bg(colors::modal_dashboard_header())
                                .border_b_1()
                                .border_color(colors::border_subtle())
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .child(
                                    div()
                                        .text_size(px(crate::ui::theme::ft(12.)))
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .text_color(colors::emerald_light())
                                        .child(format!("Direct {} URL:", utype)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .h(px(36.))
                                        .px(px(12.))
                                        .rounded(radii::control())
                                        .bg(colors::modal_wizard())
                                        .border_1()
                                        .border_color(colors::border_medium())
                                        .flex()
                                        .items_center()
                                        .child(div().flex_1().h_full().flex().items_center().child(self.url_input.clone())),
                                )
                                .child(
                                    div()
                                        .id("ei-url-save")
                                        .cursor(CursorStyle::PointingHand)
                                        .px(px(14.))
                                        .py(px(7.))
                                        .rounded(radii::pill())
                                        .bg(colors::accent())
                                        .text_size(px(crate::ui::theme::ft(12.)))
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .text_color(colors::on_accent())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let raw_url = this.url_input.read(cx).text().trim().to_string();
                                            match crate::backend::normalizer::validate_remote_image_url(&raw_url) {
                                                Ok(valid_url) => {
                                                    this.download_image(utype.clone(), valid_url, None, cx);
                                                    this.url_prompt_type = None;
                                                }
                                                Err(err) => {
                                                    this.app_state.update(cx, |s, cx| {
                                                        s.show_toast(err, true, cx);
                                                    });
                                                }
                                            }
                                        }))
                                        .child("Apply"),
                                )
                                .child(
                                    div()
                                        .id("ei-url-cancel")
                                        .cursor(CursorStyle::PointingHand)
                                        .px(px(10.))
                                        .py(px(7.))
                                        .text_size(px(crate::ui::theme::ft(12.)))
                                        .text_color(colors::text_muted())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.url_prompt_type = None;
                                            cx.notify();
                                        }))
                                        .child("Cancel"),
                                ),
                        )
                    })
                    .child(
                        div()
                            .id("ei-scroll")
                            .flex_1()
                            .overflow_y_scroll()
                            .p(px(24.))
                            .map(|body| match self.view {
                                EditImagesView::Overview => body.child(self.render_overview(cx)),
                                EditImagesView::Search => body.child(self.render_search(cx)),
                            }),
                    )
                    .with_animation(
                        "ei-fade-in",
                        gpui::Animation::new(std::time::Duration::from_millis(160))
                            .with_easing(gpui::ease_out_quint()),
                        |el, delta| el.opacity(0.15 + delta * 0.85),
                    ),
            )
    }
}

impl EditImagesModal {
    fn render_overview(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(sess) = self
            .app_state
            .read(cx)
            .admin_session(self.origin.as_deref())
        else {
            return div().into_any_element();
        };
        if self.loading_local && self.local_images.is_empty() {
            return div()
                .py(px(64.))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .text_size(px(crate::ui::theme::ft(13.)))
                .text_color(colors::text_muted())
                .child(spinner("ei-local-spinner", 16., colors::accent()))
                .child("Loading local artwork...")
                .into_any_element();
        }
        let clean = normalize_server_url(&sess.server_url);

        let standard: Vec<_> = self
            .local_images
            .iter()
            .filter(|i| !i.image_type.eq_ignore_ascii_case("Backdrop"))
            .collect();
        let backdrops: Vec<_> = self
            .local_images
            .iter()
            .filter(|i| i.image_type.eq_ignore_ascii_case("Backdrop"))
            .collect();

        let has_primary = standard.iter().any(|i| i.image_type == "Primary");
        let has_logo = standard.iter().any(|i| i.image_type == "Logo");

        div()
            .flex()
            .flex_col()
            .gap(px(24.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(
                        div()
                            .text_size(px(crate::ui::theme::ft(12.)))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(colors::text_muted())
                            .child("STANDARD ARTWORK"),
                    )
                    .child(
                        div()
                            .grid()
                            .grid_cols(3)
                            .gap(px(16.))
                            .children(standard.into_iter().map(|img_item| {
                                let itype = img_item.image_type.clone();
                                let preview = format!(
                                    "{}/Items/{}/Images/{}?quality=90&maxWidth=600&v={}",
                                    clean, self.item_id, itype, self.cache_bust
                                );
                                let itype_s = itype.clone();
                                let itype_d = itype.clone();
                                let idx_d = img_item.image_index;
                                let dims = format!(
                                    "{}×{}",
                                    img_item.width.unwrap_or(0),
                                    img_item.height.unwrap_or(0)
                                );

                                div()
                                    .p(px(12.))
                                    .rounded(radii::control())
                                    .bg(colors::surface())
                                    .border_1()
                                    .border_color(colors::border_subtle())
                                    .flex()
                                    .flex_col()
                                    .gap(px(10.))
                                    .child(art_frame(preview, None).h(px(180.)))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .child(
                                                        div()
                                                            .text_size(px(crate::ui::theme::ft(
                                                                13.,
                                                            )))
                                                            .font_weight(gpui::FontWeight::BOLD)
                                                            .text_color(colors::text_primary())
                                                            .child(itype),
                                                    )
                                                    .child(
                                                        div()
                                                            .font_family(theme::FONT_MONO)
                                                            .text_size(px(crate::ui::theme::ft(
                                                                10.,
                                                            )))
                                                            .text_color(colors::text_muted())
                                                            .child(dims),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(6.))
                                                    .child(
                                                        div()
                                                            .id(SharedString::from(format!(
                                                                "ei-src-{}",
                                                                itype_s
                                                            )))
                                                            .cursor(CursorStyle::PointingHand)
                                                            .size(px(30.))
                                                            .rounded(radii::pill())
                                                            .bg(colors::pill_surface())
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.open_search_for(
                                                                        &itype_s, cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child(icon(
                                                                IconName::Search,
                                                                13.,
                                                                colors::text_primary(),
                                                            )),
                                                    )
                                                    .child(
                                                        div()
                                                            .id(SharedString::from(format!(
                                                                "ei-del-{}",
                                                                itype_d
                                                            )))
                                                            .cursor(CursorStyle::PointingHand)
                                                            .size(px(30.))
                                                            .rounded(radii::pill())
                                                            .bg(colors::red_tint())
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.delete_local_image(
                                                                        itype_d.clone(),
                                                                        idx_d,
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child(icon(
                                                                IconName::Trash2,
                                                                13.,
                                                                colors::red_light(),
                                                            )),
                                                    ),
                                            ),
                                    )
                            }))
                            .when(!has_primary, |g| g.child(missing_art_slot("Primary", cx)))
                            .when(!has_logo, |g| g.child(missing_art_slot("Logo", cx))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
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
                                    .child(format!("BACKDROPS ({})", backdrops.len())),
                            )
                            .child(
                                div()
                                    .id("ei-add-bd")
                                    .cursor(CursorStyle::PointingHand)
                                    .px(px(12.))
                                    .py(px(5.))
                                    .rounded(radii::pill())
                                    .bg(colors::pill_surface())
                                    .border_1()
                                    .border_color(colors::border_subtle())
                                    .text_size(px(crate::ui::theme::ft(11.)))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(colors::text_primary())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.open_search_for("Backdrop", cx);
                                    }))
                                    .child("+ Add Backdrop"),
                            ),
                    )
                    .child(div().grid().grid_cols(3).gap(px(16.)).children(
                        backdrops.into_iter().map(|bd| {
                            let b_idx = bd.image_index.unwrap_or(0);
                            let preview = format!(
                                "{}/Items/{}/Images/Backdrop/{}?quality=85&maxWidth=800&v={}",
                                clean, self.item_id, b_idx, self.cache_bust
                            );
                            div()
                                .p(px(10.))
                                .rounded(radii::control())
                                .bg(colors::modal_wizard())
                                .border_1()
                                .border_color(colors::border_subtle())
                                .flex()
                                .flex_col()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .w_full()
                                        .h(px(172.))
                                        .rounded(px(8.))
                                        .overflow_hidden()
                                        .child(
                                            img(SharedUri::from(preview))
                                                .size_full()
                                                .rounded(px(8.))
                                                .object_fit(ObjectFit::Cover),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .font_family(theme::FONT_MONO)
                                                .text_size(px(crate::ui::theme::ft(11.)))
                                                .text_color(colors::text_muted())
                                                .child(format!(
                                                    "Backdrop #{} • {}×{}",
                                                    b_idx,
                                                    bd.width.unwrap_or(0),
                                                    bd.height.unwrap_or(0)
                                                )),
                                        )
                                        .child(
                                            div()
                                                .id(SharedString::from(format!(
                                                    "ei-del-bd-{}",
                                                    b_idx
                                                )))
                                                .cursor(CursorStyle::PointingHand)
                                                .size(px(28.))
                                                .rounded(radii::pill())
                                                .bg(colors::red_tint())
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.delete_local_image(
                                                        "Backdrop".into(),
                                                        Some(b_idx),
                                                        cx,
                                                    );
                                                }))
                                                .child(icon(
                                                    IconName::Trash2,
                                                    12.,
                                                    colors::red_light(),
                                                )),
                                        ),
                                )
                        }),
                    )),
            )
            .into_any_element()
    }

    fn render_search(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let frame_ratio = preview_aspect_ratio(&self.remote_images, &self.search_type);
        // Narrow art gets more columns so posters stay a readable size.
        let cols: u16 = match frame_ratio {
            r if r < 0.9 => 5,
            r if r < 1.3 => 4,
            r if r < 4.0 => 3,
            _ => 2,
        };

        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            // Type + Language filter bar
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(6.))
                            .children(IMAGE_TYPES.iter().map(|t| {
                                let active = self.search_type == *t;
                                let ts = (*t).to_string();
                                div()
                                    .id(SharedString::from(format!("ei-type-{}", t)))
                                    .cursor(CursorStyle::PointingHand)
                                    .px(px(11.))
                                    .py(px(5.))
                                    .rounded(radii::pill())
                                    .bg(if active { colors::accent() } else { colors::pill_surface() })
                                    .text_size(px(crate::ui::theme::ft(11.)))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(if active { colors::on_accent() } else { colors::text_secondary() })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.open_search_for(&ts, cx);
                                    }))
                                    .child(*t)
                            })),
                    )
                    .child(
                        div()
                            .id("ei-all-lang")
                            .cursor(CursorStyle::PointingHand)
                            .px(px(12.))
                            .py(px(5.))
                            .rounded(radii::pill())
                            .bg(if self.include_all_languages {
                                colors::emerald_tint()
                            } else {
                                colors::pill_surface()
                            })
                            .border_1()
                            .border_color(if self.include_all_languages {
                                colors::emerald_border()
                            } else {
                                colors::border_subtle()
                            })
                            .text_size(px(crate::ui::theme::ft(11.)))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(if self.include_all_languages {
                                colors::emerald_light()
                            } else {
                                colors::text_secondary()
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.include_all_languages = !this.include_all_languages;
                                this.fetch_remote(cx);
                            }))
                            .child("All Languages"),
                    ),
            )
            .map(|col| {
                if self.loading_remote {
                    col.child(
                        div()
                            .py(px(64.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(8.))
                            .text_size(px(crate::ui::theme::ft(13.)))
                            .text_color(colors::text_muted())
                            .child(spinner("ei-remote-spinner", 16., colors::emerald_light()))
                            .child("Querying remote artwork providers..."),
                    )
                } else if self.remote_images.is_empty() {
                    col.child(
                        div()
                            .py(px(64.))
                            .text_center()
                            .text_size(px(crate::ui::theme::ft(13.)))
                            .text_color(colors::text_muted())
                            .child("No remote artwork found for this type."),
                    )
                } else {
                    let total = self.remote_images.len();
                    let shown = total.min(self.remote_visible);
                    let hidden = total - shown;
                    col.child(self.render_sort_bar(total, shown, cx))
                    .child(
                        div()
                            .grid()
                            .grid_cols(cols)
                            .gap(px(14.))
                            .children(self.remote_images.iter().take(shown).enumerate().map(|(i, r)| {
                                let url = r.url.clone();
                                let preview = r.preview_url();
                                let itype = r.image_type.clone();
                                let prov = r.provider_name.clone();
                                let is_dl = self.downloading_urls.contains(&url);
                                let is_done = self.downloaded_urls.contains(&url);
                                let rating = r.rating_label();
                                let size = if r.pixel_count() > 0 {
                                    format!("{}×{}", r.width.unwrap_or(0), r.height.unwrap_or(0))
                                } else {
                                    "Size unknown".to_string()
                                };
                                let dims = match r.language.as_deref() {
                                    Some(lang) => format!("{} • {}", size, lang),
                                    None => size,
                                };

                                div()
                                    .p(px(10.))
                                    .rounded(radii::control())
                                    .bg(colors::modal_wizard())
                                    .border_1()
                                    .border_color(colors::border_subtle())
                                    .flex()
                                    .flex_col()
                                    .gap(px(8.))
                                    .child(art_frame(preview, Some(frame_ratio)))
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
                                                    .flex_col()
                                                    .child(
                                                        div()
                                                            .text_size(px(crate::ui::theme::ft(11.)))
                                                            .font_weight(gpui::FontWeight::BOLD)
                                                            .text_color(colors::text_primary())
                                                            .truncate()
                                                            .child(ellipsis(prov.clone().unwrap_or_else(|| "Provider".into()))),
                                                    )
                                                    .child(
                                                        div()
                                                            .font_family(theme::FONT_MONO)
                                                            .text_size(px(crate::ui::theme::ft(10.)))
                                                            .text_color(colors::text_muted())
                                                            .child(dims),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(4.))
                                                            .text_size(px(crate::ui::theme::ft(10.)))
                                                            .text_color(colors::text_secondary())
                                                            .map(|row| match rating {
                                                                Some(label) => row
                                                                    .child(icon(IconName::StarFilled, 10., colors::amber_light()))
                                                                    .child(ellipsis(label)),
                                                                None => row
                                                                    .text_color(colors::text_subtle())
                                                                    .child("No votes"),
                                                            }),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .id(SharedString::from(format!("ei-dl-{}", i)))
                                                    .cursor(CursorStyle::PointingHand)
                                                    .size(px(32.))
                                                    .rounded(radii::pill())
                                                    .bg(if is_done {
                                                        colors::emerald_tint()
                                                    } else {
                                                        colors::accent()
                                                    })
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if !is_dl {
                                                            this.download_image(
                                                                itype.clone(),
                                                                url.clone(),
                                                                prov.clone(),
                                                                cx,
                                                            );
                                                        }
                                                    }))
                                                    .child(if is_dl {
                                                        spinner(
                                                            SharedString::from(format!("ei-dl-spin-{i}")),
                                                            14.,
                                                            colors::on_accent(),
                                                        )
                                                        .into_any_element()
                                                    } else {
                                                        icon(
                                                            if is_done {
                                                                IconName::Check
                                                            } else {
                                                                IconName::CloudDownload
                                                            },
                                                            14.,
                                                            if is_done {
                                                                colors::emerald_light()
                                                            } else {
                                                                colors::on_accent()
                                                            },
                                                        )
                                                        .into_any_element()
                                                    }),
                                            ),
                                    )
                            })),
                    )
                    .when(hidden > 0, |col| {
                        col.child(
                            div().flex().justify_center().child(
                                div()
                                    .id("ei-show-more")
                                    .cursor(CursorStyle::PointingHand)
                                    .px(px(16.))
                                    .py(px(8.))
                                    .rounded(radii::pill())
                                    .bg(colors::pill_surface())
                                    .border_1()
                                    .border_color(colors::border_subtle())
                                    .hover(|s| s.bg(colors::pill_hover()).border_color(colors::border_medium()))
                                    .text_size(px(crate::ui::theme::ft(12.)))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(colors::text_primary())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.remote_visible = this.remote_visible.saturating_add(REMOTE_PAGE);
                                        cx.notify();
                                    }))
                                    .child(format!("Show {} more", hidden.min(REMOTE_PAGE))),
                            ),
                        )
                    })
                }
            })
    }

    fn render_sort_bar(
        &self,
        total: usize,
        shown: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let count = if shown < total {
            format!("Showing {} of {} images", shown, total)
        } else if total == 1 {
            "1 image".to_string()
        } else {
            format!("{} images", total)
        };
        let segment = |id: &'static str, label: &'static str, sort: RemoteImageSort| {
            let active = self.remote_sort == sort;
            div()
                .id(id)
                .cursor(CursorStyle::PointingHand)
                .px(px(12.))
                .py(px(4.))
                .rounded(radii::pill())
                .when(active, |s| s.bg(colors::accent()))
                .when(!active, |s| s.hover(|h| h.bg(colors::pill_hover())))
                .text_size(px(crate::ui::theme::ft(11.)))
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(if active {
                    colors::on_accent()
                } else {
                    colors::text_secondary()
                })
                .on_click(cx.listener(move |this, _, _, cx| this.set_remote_sort(sort, cx)))
                .child(label)
        };

        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(10.))
            .child(
                div()
                    .text_size(px(crate::ui::theme::ft(12.)))
                    .text_color(colors::text_muted())
                    .child(count),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(icon(IconName::ArrowUpDown, 12., colors::text_muted()))
                    .child(
                        div()
                            .text_size(px(crate::ui::theme::ft(11.)))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(colors::text_muted())
                            .child("Sort by"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(2.))
                            .p(px(2.))
                            .rounded(radii::pill())
                            .bg(colors::pill_surface())
                            .border_1()
                            .border_color(colors::border_subtle())
                            .child(segment(
                                "ei-sort-res",
                                "Resolution",
                                RemoteImageSort::Resolution,
                            ))
                            .child(segment("ei-sort-votes", "Votes", RemoteImageSort::Votes)),
                    ),
            )
    }
}

/// Preview box that shows the whole image, letterboxed, never cropped.
///
/// With `ratio`, the box takes that width ÷ height shape at the card's width;
/// without it the caller sets a height. The image is absolutely positioned so it
/// fills the finished box: a plain `size_full()` child resolved its height from
/// the image's own aspect ratio instead, overflowed, and got clipped.
fn art_frame(src: String, ratio: Option<f32>) -> gpui::Div {
    let mut frame = div()
        .relative()
        .w_full()
        .flex_shrink_0()
        .rounded(px(8.))
        .bg(colors::canvas())
        .overflow_hidden();
    if let Some(ratio) = ratio {
        frame.style().aspect_ratio = Some(ratio);
    }
    frame.child(
        img(SharedUri::from(src))
            .absolute()
            .inset_0()
            .size_full()
            .object_fit(ObjectFit::Contain),
    )
}

fn missing_art_slot(itype: &'static str, cx: &mut Context<EditImagesModal>) -> impl IntoElement {
    div()
        .p(px(16.))
        .h(px(230.))
        .rounded(radii::control())
        .border_1()
        .border_color(colors::border_medium())
        .bg(colors::ink_alpha(0.02))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(10.))
        .child(icon(IconName::Image, 22., colors::text_subtle()))
        .child(
            div()
                .text_size(px(crate::ui::theme::ft(13.)))
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(colors::text_secondary())
                .child(format!("Add {}", itype)),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .id(SharedString::from(format!("ei-slot-s-{}", itype)))
                        .cursor(CursorStyle::PointingHand)
                        .px(px(12.))
                        .py(px(6.))
                        .rounded(radii::pill())
                        .bg(colors::pill_surface())
                        .border_1()
                        .border_color(colors::border_subtle())
                        .text_size(px(crate::ui::theme::ft(11.)))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(colors::text_primary())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_search_for(itype, cx);
                        }))
                        .child("Search"),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("ei-slot-u-{}", itype)))
                        .cursor(CursorStyle::PointingHand)
                        .px(px(12.))
                        .py(px(6.))
                        .rounded(radii::pill())
                        .bg(colors::pill_surface())
                        .border_1()
                        .border_color(colors::border_subtle())
                        .text_size(px(crate::ui::theme::ft(11.)))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(colors::text_secondary())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.url_prompt_type = Some(itype.into());
                            this.url_input.update(cx, |i, cx| {
                                i.clear(cx);
                                i.focus(window);
                            });
                            cx.notify();
                        }))
                        .child("+ URL"),
                ),
        )
}
