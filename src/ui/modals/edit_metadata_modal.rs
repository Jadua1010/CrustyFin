use crate::ui::widgets::ellipsis_text::ellipsis;
use std::time::Duration;

use gpui::{
    Animation, AnimationExt, Context, CursorStyle, Entity, IntoElement, SharedString, Window, div,
    prelude::*, px,
};

use crate::backend::metadata::{
    EditableItemMetadata, RemoteMetadataSearchQuery, RemoteMetadataSearchResult,
    remote_search_target, truncate_text_at_word,
};
use crate::ui::app_state::{ActiveModal, CrustyFinState};
use crate::ui::components::loading_skeleton::status_loading_pill;
use crate::ui::icons::{IconName, icon};
use crate::ui::theme::{self, colors, radii};
use crate::ui::widgets::cover_image::cover_img;
use crate::ui::widgets::text_input::{TextInput, TextInputEvent};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditMetadataTab {
    Metadata,
    Identify,
}

pub struct EditMetadataModal {
    app_state: Entity<CrustyFinState>,
    item_id: String,
    item_name: String,
    item_type: String,
    /// The server the item is on; `None` for the signed-in server.
    origin: Option<String>,
    tab: EditMetadataTab,

    loading: bool,
    saving: bool,
    refreshing: bool,
    error_message: Option<String>,
    metadata: Option<EditableItemMetadata>,
    lock_data: bool,

    // Edit Metadata inputs
    name_input: Entity<TextInput>,
    original_title_input: Entity<TextInput>,
    sort_name_input: Entity<TextInput>,
    overview_input: Entity<TextInput>,
    tagline_input: Entity<TextInput>,
    year_input: Entity<TextInput>,
    premiere_date_input: Entity<TextInput>,
    index_number_input: Entity<TextInput>,
    parent_index_number_input: Entity<TextInput>,
    official_rating_input: Entity<TextInput>,
    community_rating_input: Entity<TextInput>,
    critic_rating_input: Entity<TextInput>,
    genres_input: Entity<TextInput>,
    tags_input: Entity<TextInput>,
    studios_input: Entity<TextInput>,
    imdb_input: Entity<TextInput>,
    tmdb_input: Entity<TextInput>,
    tvdb_input: Entity<TextInput>,

    // Identify inputs & state
    identify_name_input: Entity<TextInput>,
    identify_year_input: Entity<TextInput>,
    identify_imdb_input: Entity<TextInput>,
    identify_tmdb_input: Entity<TextInput>,
    identify_tvdb_input: Entity<TextInput>,
    identify_replace_images: bool,
    confirm_refresh: bool,
    confirm_apply_idx: Option<usize>,
    searching: bool,
    has_searched: bool,
    applying_idx: Option<usize>,
    identify_target_id: Option<String>,
    identify_is_parent_series: bool,
    search_error: Option<String>,
    search_results: Vec<RemoteMetadataSearchResult>,

    _subs: Vec<gpui::Subscription>,
}

impl EditMetadataModal {
    /// Escape inside this dialog: backs out of what is open within it and returns `true`, or
    /// returns `false` when nothing is, so the dialog itself closes.
    pub fn back_out(&mut self, cx: &mut Context<Self>) -> bool {
        if self.confirm_refresh || self.confirm_apply_idx.is_some() {
            self.confirm_refresh = false;
            self.confirm_apply_idx = None;
            cx.notify();
            return true;
        }
        false
    }

    pub fn new(
        app_state: Entity<CrustyFinState>,
        item_id: String,
        item_name: String,
        item_type: Option<String>,
        initial_identify: bool,
        origin: Option<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        let resolved_type = item_type.unwrap_or_else(|| "Movie".to_string());
        let name_input = cx.new(|cx| TextInput::new(cx).with_placeholder("Title"));
        let original_title_input =
            cx.new(|cx| TextInput::new(cx).with_placeholder("Original title"));
        let sort_name_input = cx.new(|cx| TextInput::new(cx).with_placeholder("Sort title"));
        let overview_input =
            cx.new(|cx| TextInput::new(cx).with_placeholder("Plot summary / overview..."));
        let tagline_input = cx.new(|cx| TextInput::new(cx).with_placeholder("Tagline"));
        let year_input = cx.new(|cx| TextInput::new(cx).with_placeholder("YYYY"));
        let premiere_date_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder("YYYY-MM-DD")
                .monospace(true)
        });
        let index_number_input =
            cx.new(|cx| TextInput::new(cx).with_placeholder("#").monospace(true));
        let parent_index_number_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder("Season #")
                .monospace(true)
        });
        let official_rating_input =
            cx.new(|cx| TextInput::new(cx).with_placeholder("PG-13, TV-MA..."));
        let community_rating_input =
            cx.new(|cx| TextInput::new(cx).with_placeholder("8.5").monospace(true));
        let critic_rating_input =
            cx.new(|cx| TextInput::new(cx).with_placeholder("92").monospace(true));
        let genres_input =
            cx.new(|cx| TextInput::new(cx).with_placeholder("Drama, Sci-Fi, Thriller"));
        let tags_input = cx.new(|cx| TextInput::new(cx).with_placeholder("tag1, tag2"));
        let studios_input = cx.new(|cx| TextInput::new(cx).with_placeholder("Studio A, Studio B"));
        let imdb_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder("tt0185906")
                .monospace(true)
        });
        let tmdb_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder("TMDb ID")
                .monospace(true)
        });
        let tvdb_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder("TVDb ID")
                .monospace(true)
        });

        let identify_name_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder("Search title...")
                .with_initial_value(item_name.clone())
        });
        let identify_year_input =
            cx.new(|cx| TextInput::new(cx).with_placeholder("Year").monospace(true));
        let identify_imdb_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder("IMDb (tt...)")
                .monospace(true)
        });
        let identify_tmdb_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder("TMDb ID")
                .monospace(true)
        });
        let identify_tvdb_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder("TVDb ID")
                .monospace(true)
        });

        let sub_id_name = cx.subscribe(&identify_name_input, |this, _, ev: &TextInputEvent, cx| {
            if matches!(ev, TextInputEvent::Submit(_)) {
                this.run_identify_search(cx);
            }
        });
        let sub_id_year = cx.subscribe(&identify_year_input, |this, _, ev: &TextInputEvent, cx| {
            if matches!(ev, TextInputEvent::Submit(_)) {
                this.run_identify_search(cx);
            }
        });
        let sub_id_imdb = cx.subscribe(&identify_imdb_input, |this, _, ev: &TextInputEvent, cx| {
            if matches!(ev, TextInputEvent::Submit(_)) {
                this.run_identify_search(cx);
            }
        });
        let sub_id_tmdb = cx.subscribe(&identify_tmdb_input, |this, _, ev: &TextInputEvent, cx| {
            if matches!(ev, TextInputEvent::Submit(_)) {
                this.run_identify_search(cx);
            }
        });
        let sub_id_tvdb = cx.subscribe(&identify_tvdb_input, |this, _, ev: &TextInputEvent, cx| {
            if matches!(ev, TextInputEvent::Submit(_)) {
                this.run_identify_search(cx);
            }
        });

        let mut modal = Self {
            app_state,
            item_id,
            item_name,
            item_type: resolved_type,
            origin,
            tab: if initial_identify {
                EditMetadataTab::Identify
            } else {
                EditMetadataTab::Metadata
            },
            loading: true,
            saving: false,
            refreshing: false,
            error_message: None,
            metadata: None,
            lock_data: false,
            name_input,
            original_title_input,
            sort_name_input,
            overview_input,
            tagline_input,
            year_input,
            premiere_date_input,
            index_number_input,
            parent_index_number_input,
            official_rating_input,
            community_rating_input,
            critic_rating_input,
            genres_input,
            tags_input,
            studios_input,
            imdb_input,
            tmdb_input,
            tvdb_input,
            identify_name_input,
            identify_year_input,
            identify_imdb_input,
            identify_tmdb_input,
            identify_tvdb_input,
            identify_replace_images: false,
            confirm_refresh: false,
            confirm_apply_idx: None,
            searching: false,
            has_searched: false,
            applying_idx: None,
            identify_target_id: None,
            identify_is_parent_series: false,
            search_error: None,
            search_results: Vec::new(),
            _subs: vec![
                sub_id_name,
                sub_id_year,
                sub_id_imdb,
                sub_id_tmdb,
                sub_id_tvdb,
            ],
        };

        modal.load_editable_metadata(initial_identify, cx);
        modal
    }

    fn load_editable_metadata(&mut self, auto_search_identify: bool, cx: &mut Context<Self>) {
        let Some(sess) = self
            .app_state
            .read(cx)
            .admin_session(self.origin.as_deref())
        else {
            self.loading = false;
            self.error_message = Some("No active Jellyfin session".to_string());
            return;
        };
        let jf = self.app_state.read(cx).jellyfin.clone();
        let iid = self.item_id.clone();

        cx.spawn(async move |this, cx| {
            let res = crate::tokio_rt::run_tokio(async move {
                jf.fetch_editable_metadata(&sess.server_url, &sess.user_id, &iid, &sess.token)
                    .await
            })
            .await;

            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                match res {
                    Ok(meta) => {
                        this.apply_loaded_metadata(meta, cx);
                        if auto_search_identify {
                            this.run_identify_search(cx);
                        }
                    }
                    Err(e) => {
                        this.error_message = Some(format!("Failed to load metadata: {}", e));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn apply_loaded_metadata(&mut self, meta: EditableItemMetadata, cx: &mut Context<Self>) {
        if !meta.item_type.is_empty() {
            self.item_type = meta.item_type.clone();
        }
        if !meta.name.is_empty() {
            self.item_name = meta.name.clone();
        }
        self.lock_data = meta.lock_data;

        self.name_input
            .update(cx, |i, cx| i.set_text(meta.name.clone(), cx));
        self.original_title_input
            .update(cx, |i, cx| i.set_text(meta.original_title.clone(), cx));
        self.sort_name_input
            .update(cx, |i, cx| i.set_text(meta.sort_name.clone(), cx));
        self.overview_input
            .update(cx, |i, cx| i.set_text(meta.overview.clone(), cx));
        self.tagline_input
            .update(cx, |i, cx| i.set_text(meta.tagline.clone(), cx));
        self.year_input
            .update(cx, |i, cx| i.set_text(meta.production_year.clone(), cx));
        self.premiere_date_input
            .update(cx, |i, cx| i.set_text(meta.premiere_date.clone(), cx));
        self.index_number_input
            .update(cx, |i, cx| i.set_text(meta.index_number.clone(), cx));
        self.parent_index_number_input
            .update(cx, |i, cx| i.set_text(meta.parent_index_number.clone(), cx));
        self.official_rating_input
            .update(cx, |i, cx| i.set_text(meta.official_rating.clone(), cx));
        self.community_rating_input
            .update(cx, |i, cx| i.set_text(meta.community_rating.clone(), cx));
        self.critic_rating_input
            .update(cx, |i, cx| i.set_text(meta.critic_rating.clone(), cx));
        self.genres_input
            .update(cx, |i, cx| i.set_text(meta.genres_csv.clone(), cx));
        self.tags_input
            .update(cx, |i, cx| i.set_text(meta.tags_csv.clone(), cx));
        self.studios_input
            .update(cx, |i, cx| i.set_text(meta.studios_csv.clone(), cx));
        self.imdb_input
            .update(cx, |i, cx| i.set_text(meta.imdb_id.clone(), cx));
        self.tmdb_input
            .update(cx, |i, cx| i.set_text(meta.tmdb_id.clone(), cx));
        self.tvdb_input
            .update(cx, |i, cx| i.set_text(meta.tvdb_id.clone(), cx));

        let (_, target_id, is_parent_series) =
            remote_search_target(&meta.id, &self.item_type, meta.series_id.as_deref());
        self.identify_target_id = Some(target_id.to_string());
        self.identify_is_parent_series = is_parent_series;

        let default_search_name = if is_parent_series {
            meta.series_name
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| meta.name.clone())
        } else {
            meta.name.clone()
        };
        self.identify_name_input
            .update(cx, |i, cx| i.set_text(default_search_name, cx));

        if is_parent_series {
            self.identify_year_input.update(cx, |i, cx| i.clear(cx));
            self.identify_imdb_input.update(cx, |i, cx| i.clear(cx));
            self.identify_tmdb_input.update(cx, |i, cx| i.clear(cx));
            self.identify_tvdb_input.update(cx, |i, cx| i.clear(cx));
        } else {
            self.identify_year_input
                .update(cx, |i, cx| i.set_text(meta.production_year.clone(), cx));
            self.identify_imdb_input
                .update(cx, |i, cx| i.set_text(meta.imdb_id.clone(), cx));
            self.identify_tmdb_input
                .update(cx, |i, cx| i.set_text(meta.tmdb_id.clone(), cx));
            self.identify_tvdb_input
                .update(cx, |i, cx| i.set_text(meta.tvdb_id.clone(), cx));
        }

        self.metadata = Some(meta);
    }

    fn collect_edited_metadata(&self, cx: &Context<Self>) -> Option<EditableItemMetadata> {
        let mut meta = self.metadata.clone()?;
        meta.name = self.name_input.read(cx).text().to_string();
        meta.original_title = self.original_title_input.read(cx).text().to_string();
        meta.sort_name = self.sort_name_input.read(cx).text().to_string();
        meta.overview = self.overview_input.read(cx).text().to_string();
        meta.tagline = self.tagline_input.read(cx).text().to_string();
        meta.production_year = self.year_input.read(cx).text().to_string();
        meta.premiere_date = self.premiere_date_input.read(cx).text().to_string();
        meta.index_number = self.index_number_input.read(cx).text().to_string();
        meta.parent_index_number = self.parent_index_number_input.read(cx).text().to_string();
        meta.official_rating = self.official_rating_input.read(cx).text().to_string();
        meta.community_rating = self.community_rating_input.read(cx).text().to_string();
        meta.critic_rating = self.critic_rating_input.read(cx).text().to_string();
        meta.genres_csv = self.genres_input.read(cx).text().to_string();
        meta.tags_csv = self.tags_input.read(cx).text().to_string();
        meta.studios_csv = self.studios_input.read(cx).text().to_string();
        meta.imdb_id = self.imdb_input.read(cx).text().to_string();
        meta.tmdb_id = self.tmdb_input.read(cx).text().to_string();
        meta.tvdb_id = self.tvdb_input.read(cx).text().to_string();
        meta.lock_data = self.lock_data;
        Some(meta)
    }

    fn save_metadata(&mut self, cx: &mut Context<Self>) {
        if self.loading || self.saving || self.refreshing {
            return;
        }
        self.confirm_refresh = false;
        let Some(edited) = self.collect_edited_metadata(cx) else {
            return;
        };
        if let Err(validation_err) = edited.to_patched_dto() {
            self.error_message = Some(validation_err);
            cx.notify();
            return;
        }
        let Some(sess) = self
            .app_state
            .read(cx)
            .admin_session(self.origin.as_deref())
        else {
            self.error_message = Some("No active Jellyfin session".to_string());
            cx.notify();
            return;
        };

        self.error_message = None;
        self.saving = true;
        cx.notify();

        let jf = self.app_state.read(cx).jellyfin.clone();
        let iid = self.item_id.clone();

        cx.spawn(async move |this, cx| {
            let res = crate::tokio_rt::run_tokio(async move {
                jf.save_item_metadata(&sess.server_url, &iid, &edited, &sess.token)
                    .await
            })
            .await;

            let _ = this.update(cx, |this, cx| {
                this.saving = false;
                match res {
                    Ok(_) => {
                        this.app_state.update(cx, |s, cx| {
                            s.show_toast("Metadata saved to Jellyfin", false, cx);
                            s.active_modal = None;
                            s.reload_active_item_after_edit(cx);
                        });
                    }
                    Err(e) => {
                        this.error_message = Some(format!("{}", e));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn refresh_metadata_now(&mut self, cx: &mut Context<Self>) {
        if self.loading || self.saving || self.refreshing {
            return;
        }
        if !self.confirm_refresh {
            self.confirm_refresh = true;
            self.app_state.update(cx, |s, cx| {
                s.show_toast(
                    "Click Refresh again to overwrite Jellyfin metadata from providers",
                    false,
                    cx,
                );
            });
            cx.notify();
            return;
        }
        self.confirm_refresh = false;
        let Some(sess) = self
            .app_state
            .read(cx)
            .admin_session(self.origin.as_deref())
        else {
            return;
        };
        self.error_message = None;
        self.refreshing = true;
        cx.notify();

        let jf = self.app_state.read(cx).jellyfin.clone();
        let iid = self.item_id.clone();

        cx.spawn(async move |this, cx| {
            let res = crate::tokio_rt::run_tokio(async move {
                jf.refresh_item_metadata_with_options(
                    &sess.server_url,
                    &iid,
                    true,
                    false,
                    &sess.token,
                )
                .await
            })
            .await;

            let _ = this.update(cx, |this, cx| {
                this.refreshing = false;
                match res {
                    Ok(_) => {
                        this.app_state.update(cx, |s, cx| {
                            s.show_toast("Metadata refresh queued on Jellyfin", false, cx);
                            s.reload_active_item_after_edit(cx);
                        });
                        this.load_editable_metadata(false, cx);
                    }
                    Err(e) => {
                        this.error_message = Some(format!("{}", e));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn run_identify_search(&mut self, cx: &mut Context<Self>) {
        if self.searching || self.applying_idx.is_some() {
            return;
        }
        self.confirm_apply_idx = None;
        let Some(sess) = self
            .app_state
            .read(cx)
            .admin_session(self.origin.as_deref())
        else {
            return;
        };
        let name = self.identify_name_input.read(cx).text().trim().to_string();
        let year_str = self.identify_year_input.read(cx).text().trim().to_string();
        let year = if year_str.is_empty() {
            None
        } else {
            match year_str.parse::<i32>() {
                Ok(y) => Some(y),
                Err(_) => {
                    self.search_error =
                        Some("Search year must be a valid 4-digit year".to_string());
                    cx.notify();
                    return;
                }
            }
        };
        let imdb_id = self.identify_imdb_input.read(cx).text().trim().to_string();
        let tmdb_id = self.identify_tmdb_input.read(cx).text().trim().to_string();
        let tvdb_id = self.identify_tvdb_input.read(cx).text().trim().to_string();

        if name.is_empty() && imdb_id.is_empty() && tmdb_id.is_empty() && tvdb_id.is_empty() {
            self.search_error =
                Some("Enter a title or at least one Provider ID to search".to_string());
            cx.notify();
            return;
        }

        let query = RemoteMetadataSearchQuery {
            item_id: self.item_id.clone(),
            item_type: self.item_type.clone(),
            series_id: self.metadata.as_ref().and_then(|m| m.series_id.clone()),
            name,
            year,
            imdb_id,
            tmdb_id,
            tvdb_id,
        };

        self.search_error = None;
        self.searching = true;
        self.has_searched = true;
        cx.notify();

        let jf = self.app_state.read(cx).jellyfin.clone();
        cx.spawn(async move |this, cx| {
            let res = crate::tokio_rt::run_tokio(async move {
                jf.remote_search_metadata(&sess.server_url, &query, &sess.token)
                    .await
            })
            .await;

            let _ = this.update(cx, |this, cx| {
                this.searching = false;
                match res {
                    Ok((target_id, is_parent_series, results)) => {
                        this.identify_target_id = Some(target_id);
                        this.identify_is_parent_series = is_parent_series;
                        this.search_results = results;
                    }
                    Err(e) => {
                        this.search_results.clear();
                        this.search_error = Some(format!("{}", e));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn apply_search_result(&mut self, idx: usize, cx: &mut Context<Self>) {
        if self.applying_idx.is_some() || self.searching {
            return;
        }
        if self.confirm_apply_idx != Some(idx) {
            self.confirm_apply_idx = Some(idx);
            self.app_state.update(cx, |s, cx| {
                s.show_toast(
                    if self.identify_is_parent_series {
                        "Click Apply again to update the parent Series match"
                    } else {
                        "Click Apply again to overwrite this item's metadata match"
                    },
                    false,
                    cx,
                );
            });
            cx.notify();
            return;
        }
        self.confirm_apply_idx = None;
        let Some(result) = self.search_results.get(idx).cloned() else {
            return;
        };
        let Some(sess) = self
            .app_state
            .read(cx)
            .admin_session(self.origin.as_deref())
        else {
            return;
        };
        let target_id = self
            .identify_target_id
            .clone()
            .unwrap_or_else(|| self.item_id.clone());
        let replace_images = self.identify_replace_images;
        let provider_label = result
            .search_provider_name
            .clone()
            .unwrap_or_else(|| "provider".to_string());

        self.applying_idx = Some(idx);
        self.search_error = None;
        cx.notify();

        let jf = self.app_state.read(cx).jellyfin.clone();
        let own_item_id = self.item_id.clone();
        let refresh_child_too = self.identify_is_parent_series && target_id != own_item_id;

        cx.spawn(async move |this, cx| {
            let res = crate::tokio_rt::run_tokio(async move {
                jf.apply_remote_search_result(
                    &sess.server_url,
                    &target_id,
                    &result,
                    replace_images,
                    &sess.token,
                )
                .await?;
                if refresh_child_too {
                    let _ = jf
                        .refresh_item_metadata_with_options(
                            &sess.server_url,
                            &own_item_id,
                            true,
                            replace_images,
                            &sess.token,
                        )
                        .await;
                }
                anyhow::Ok(())
            })
            .await;

            let _ = this.update(cx, |this, cx| {
                this.applying_idx = None;
                match res {
                    Ok(_) => {
                        this.app_state.update(cx, |s, cx| {
                            s.show_toast(
                                format!("Identified via {} — updating library", provider_label),
                                false,
                                cx,
                            );
                            s.active_modal = None;
                            s.reload_active_item_after_edit(cx);
                        });
                    }
                    Err(e) => {
                        this.search_results.clear();
                        this.search_error = Some(format!("{}", e));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for EditMetadataModal {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let header_type = if self.item_type.is_empty() {
            "Item".to_string()
        } else {
            self.item_type.clone()
        };

        super::modal_backdrop("edit-meta-backdrop")
            .items_center()
            .p(px(24.))
            .child(
                div()
                    .id("edit-meta-panel")
                    .w(px(980.))
                    .max_w_full()
                    .h(px(760.))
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
                            .py(px(16.))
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
                                    .child(div().flex_shrink_0().child(icon(
                                        if self.tab == EditMetadataTab::Identify {
                                            IconName::Search
                                        } else {
                                            IconName::Edit3
                                        },
                                        18.,
                                        colors::emerald_light(),
                                    )))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(0.))
                                            .flex()
                                            .items_center()
                                            .gap(px(8.))
                                            .child(
                                                div()
                                                    .min_w(px(0.))
                                                    .truncate()
                                                    .text_size(px(crate::ui::theme::ft(16.)))
                                                    .font_weight(gpui::FontWeight::BLACK)
                                                    .text_color(colors::text_primary())
                                                    .child(ellipsis(self.item_name.clone())),
                                            )
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .px(px(8.))
                                                    .py(px(2.))
                                                    .rounded(radii::small())
                                                    .bg(colors::pill_surface())
                                                    .border_1()
                                                    .border_color(colors::border_subtle())
                                                    .font_family(theme::FONT_MONO)
                                                    .text_size(px(crate::ui::theme::ft(10.)))
                                                    .font_weight(gpui::FontWeight::BOLD)
                                                    .text_color(colors::text_muted())
                                                    .child(header_type.to_uppercase()),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    // Tab Switcher
                                    .child(
                                        div()
                                            .p(px(3.))
                                            .rounded(radii::pill())
                                            .bg(colors::modal_wizard())
                                            .border_1()
                                            .border_color(colors::border_subtle())
                                            .flex()
                                            .items_center()
                                            .gap(px(2.))
                                            .child(tab_pill(
                                                "em-tab-meta",
                                                "Edit Metadata",
                                                IconName::Edit3,
                                                self.tab == EditMetadataTab::Metadata,
                                                cx.listener(|this, _, _, cx| {
                                                    this.tab = EditMetadataTab::Metadata;
                                                    this.confirm_refresh = false;
                                                    this.confirm_apply_idx = None;
                                                    cx.notify();
                                                }),
                                            ))
                                            .child(tab_pill(
                                                "em-tab-identify",
                                                "Identify",
                                                IconName::Search,
                                                self.tab == EditMetadataTab::Identify,
                                                cx.listener(|this, _, _, cx| {
                                                    this.tab = EditMetadataTab::Identify;
                                                    this.confirm_refresh = false;
                                                    this.confirm_apply_idx = None;
                                                    if !this.has_searched && !this.loading {
                                                        this.run_identify_search(cx);
                                                    }
                                                    cx.notify();
                                                }),
                                            )),
                                    )
                                    // Jump to Edit Images
                                    .child(
                                        div()
                                            .id("em-jump-images")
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
                                                let itype = Some(this.item_type.clone());
                                                this.app_state.update(cx, |s, cx| {
                                                    s.active_modal =
                                                        Some(ActiveModal::EditImages {
                                                            item_id: iid,
                                                            item_name: iname,
                                                            item_type: itype,
                                                            origin: this.origin.clone(),
                                                        });
                                                    cx.notify();
                                                });
                                            }))
                                            .child(icon(
                                                IconName::Image,
                                                13.,
                                                colors::emerald_light(),
                                            ))
                                            .child("Images"),
                                    )
                                    // Close button
                                    .child(
                                        div()
                                            .id("em-close")
                                            .flex_shrink_0()
                                            .cursor(CursorStyle::PointingHand)
                                            .size(px(32.))
                                            .rounded(radii::pill())
                                            .bg(colors::pill_surface())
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
                    // Scrollable Body
                    .child(
                        div()
                            .id("em-scroll")
                            .flex_1()
                            .overflow_y_scroll()
                            .p(px(24.))
                            .map(|body| match self.tab {
                                EditMetadataTab::Metadata => {
                                    body.child(self.render_metadata_tab(cx))
                                }
                                EditMetadataTab::Identify => {
                                    body.child(self.render_identify_tab(cx))
                                }
                            }),
                    )
                    // Persistent Footer on Metadata Tab
                    .when(self.tab == EditMetadataTab::Metadata, |panel| {
                        panel.child(self.render_metadata_footer(cx))
                    })
                    .with_animation(
                        "em-fade-in",
                        Animation::new(Duration::from_millis(160))
                            .with_easing(gpui::ease_out_quint()),
                        |el, delta| el.opacity(0.15 + delta * 0.85),
                    ),
            )
    }
}

impl EditMetadataModal {
    fn render_metadata_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        if self.loading {
            return div()
                .py(px(64.))
                .flex()
                .items_center()
                .justify_center()
                .child(status_loading_pill(
                    "em-loading-pill",
                    "Loading Jellyfin item metadata...".into(),
                    1.0,
                ))
                .into_any_element();
        }

        let is_season = self.item_type.eq_ignore_ascii_case("Season");
        let is_episode = self.item_type.eq_ignore_ascii_case("Episode");
        let lock = self.lock_data;

        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .when_some(self.error_message.clone(), |col, err| {
                col.child(error_banner(&err))
            })
            // Primary Titles
            .child(section_label("GENERAL INFORMATION"))
            .child(labeled_field("Title / Name", &self.name_input))
            .child(
                div()
                    .flex()
                    .gap(px(12.))
                    .child(div().flex_1().child(labeled_field("Original Title", &self.original_title_input)))
                    .child(div().flex_1().child(labeled_field("Sort Title", &self.sort_name_input))),
            )
            // Season / Episode numbers when applicable
            .when(is_season || is_episode, |col| {
                col.child(
                    div()
                        .flex()
                        .gap(px(12.))
                        .when(is_episode, |row| {
                            row.child(
                                div()
                                    .flex_1()
                                    .child(labeled_field("Season Number", &self.parent_index_number_input)),
                            )
                        })
                        .child(div().flex_1().child(labeled_field(
                            if is_season {
                                "Season Number"
                            } else {
                                "Episode Number"
                            },
                            &self.index_number_input,
                        ))),
                )
            })
            .child(labeled_field("Tagline", &self.tagline_input))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(labeled_field("Overview / Synopsis", &self.overview_input))
                    .when(!self.overview_input.read(cx).text().trim().is_empty(), |col| {
                        col.child(
                            div()
                                .px(px(12.))
                                .py(px(8.))
                                .rounded(radii::small())
                                .bg(colors::pill_surface())
                                .border_1()
                                .border_color(colors::border_faint())
                                .text_size(px(crate::ui::theme::ft(12.)))
                                .line_height(px(crate::ui::theme::flh(18.)))
                                .text_color(colors::text_muted())
                                .child(self.overview_input.read(cx).text().to_string()),
                        )
                    }),
            )
            // Release & Ratings
            .child(section_label("RELEASE & RATINGS"))
            .child(
                div()
                    .flex()
                    .gap(px(12.))
                    .child(div().w(px(120.)).child(labeled_field("Year", &self.year_input)))
                    .child(div().flex_1().child(labeled_field("Release Date (YYYY-MM-DD)", &self.premiere_date_input)))
                    .child(div().flex_1().child(labeled_field("Parental Rating", &self.official_rating_input)))
                    .child(div().w(px(120.)).child(labeled_field("Community", &self.community_rating_input)))
                    .child(div().w(px(110.)).child(labeled_field("Critic %", &self.critic_rating_input))),
            )
            // Classification
            .child(section_label("CLASSIFICATION & STUDIOS"))
            .child(labeled_field("Genres (comma separated)", &self.genres_input))
            .child(
                div()
                    .flex()
                    .gap(px(12.))
                    .child(div().flex_1().child(labeled_field("Tags (comma separated)", &self.tags_input)))
                    .child(div().flex_1().child(labeled_field("Studios (comma separated)", &self.studios_input))),
            )
            // External Provider IDs
            .child(section_label("EXTERNAL PROVIDER IDS"))
            .child(
                div()
                    .flex()
                    .gap(px(12.))
                    .child(div().flex_1().child(labeled_field("IMDb ID", &self.imdb_input)))
                    .child(div().flex_1().child(labeled_field("TMDb ID", &self.tmdb_input)))
                    .child(div().flex_1().child(labeled_field("TVDb ID", &self.tvdb_input))),
            )
            // Lock metadata toggle
            .child(
                div()
                    .id("em-lock-toggle")
                    .cursor(CursorStyle::PointingHand)
                    .px(px(14.))
                    .py(px(11.))
                    .rounded(radii::control())
                    .bg(if lock {
                        colors::amber_tint()
                    } else {
                        colors::modal_wizard()
                    })
                    .border_1()
                    .border_color(if lock {
                        colors::amber_border()
                    } else {
                        colors::border_subtle()
                    })
                    .flex()
                    .items_center()
                    .justify_between()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.lock_data = !this.lock_data;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(icon(
                                IconName::Lock,
                                15.,
                                if lock {
                                    colors::amber_light()
                                } else {
                                    colors::text_muted()
                                },
                            ))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(px(crate::ui::theme::ft(13.)))
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(colors::text_primary())
                                            .child("Lock metadata against future automatic refreshes"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(crate::ui::theme::ft(11.)))
                                            .text_color(colors::text_muted())
                                            .child("Prevents Jellyfin scheduled scans from overwriting manual edits"),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .px(px(10.))
                            .py(px(4.))
                            .rounded(radii::pill())
                            .bg(if lock {
                                colors::amber_light()
                            } else {
                                colors::pill_surface()
                            })
                            .text_size(px(crate::ui::theme::ft(11.)))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(if lock {
                                colors::canvas()
                            } else {
                                colors::text_muted()
                            })
                            .child(if lock { "LOCKED" } else { "UNLOCKED" }),
                    ),
            )
            .into_any_element()
    }

    fn render_metadata_footer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.loading || self.saving || self.refreshing;
        div()
            .px(px(24.))
            .py(px(14.))
            .border_t_1()
            .border_color(colors::border_faint())
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .child(
                div()
                    .id("em-refresh-meta")
                    .cursor(CursorStyle::PointingHand)
                    .px(px(14.))
                    .py(px(8.))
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
                    .gap(px(7.))
                    .text_size(px(crate::ui::theme::ft(12.)))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(colors::text_secondary())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.refresh_metadata_now(cx);
                    }))
                    .child(icon(IconName::RefreshCw, 13., colors::text_secondary()))
                    .child(if self.refreshing {
                        "Refreshing..."
                    } else {
                        "Refresh From Providers"
                    }),
            )
            .child(
                div()
                    .id("em-save")
                    .cursor(CursorStyle::PointingHand)
                    .px(px(18.))
                    .py(px(8.))
                    .rounded(radii::pill())
                    .bg(if busy {
                        colors::pill_surface()
                    } else {
                        colors::accent()
                    })
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .text_size(px(crate::ui::theme::ft(12.)))
                    .font_weight(gpui::FontWeight::EXTRA_BOLD)
                    .text_color(if busy {
                        colors::text_muted()
                    } else {
                        colors::on_accent()
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.save_metadata(cx);
                    }))
                    .child(icon(
                        IconName::Check,
                        13.,
                        if busy {
                            colors::text_muted()
                        } else {
                            colors::on_accent()
                        },
                    ))
                    .child(if self.saving {
                        "Saving..."
                    } else {
                        "Save Metadata"
                    }),
            )
    }

    fn render_identify_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let replace_imgs = self.identify_replace_images;
        let series_hint = if self.identify_is_parent_series {
            let sname = self
                .metadata
                .as_ref()
                .and_then(|m| m.series_name.clone())
                .unwrap_or_else(|| "Parent Series".to_string());
            Some(format!(
                "Jellyfin identifies Seasons & Episodes through their parent Show (matches apply to \"{}\"). Note: Identify updates show IDs & metadata, not local Season folder names — rename a Season in Edit Metadata or rename its folder on the server.",
                sname
            ))
        } else {
            None
        };

        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .when_some(series_hint, |col, hint| {
                col.child(
                    div()
                        .px(px(14.))
                        .py(px(10.))
                        .rounded(radii::control())
                        .bg(colors::blue_tint())
                        .border_1()
                        .border_color(colors::blue_border())
                        .flex()
                        .items_start()
                        .gap(px(9.))
                        .text_size(px(crate::ui::theme::ft(12.)))
                        .text_color(colors::text_secondary())
                        .child(div().flex_shrink_0().pt(px(2.)).child(icon(
                            IconName::Info,
                            14.,
                            colors::emerald_light(),
                        )))
                        .child(div().flex_1().min_w(px(0.)).child(hint)),
                )
            })
            // Search Query Box
            .child(
                div()
                    .p(px(16.))
                    .rounded(radii::control())
                    .bg(colors::modal_wizard())
                    .border_1()
                    .border_color(colors::border_subtle())
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex()
                            .items_end()
                            .gap(px(10.))
                            .child(div().flex_1().child(labeled_field(
                                "Title / Search Query",
                                &self.identify_name_input,
                            )))
                            .child(
                                div()
                                    .w(px(110.))
                                    .child(labeled_field("Year", &self.identify_year_input)),
                            )
                            .child(
                                div()
                                    .id("em-id-search-btn")
                                    .cursor(CursorStyle::PointingHand)
                                    .h(px(36.))
                                    .px(px(18.))
                                    .rounded(radii::control())
                                    .bg(colors::accent())
                                    .flex()
                                    .items_center()
                                    .gap(px(7.))
                                    .text_size(px(crate::ui::theme::ft(12.)))
                                    .font_weight(gpui::FontWeight::EXTRA_BOLD)
                                    .text_color(colors::on_accent())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.run_identify_search(cx);
                                    }))
                                    .child(icon(IconName::Search, 13., colors::on_accent()))
                                    .child(if self.searching {
                                        "Searching..."
                                    } else {
                                        "Search"
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_end()
                            .gap(px(10.))
                            .child(
                                div()
                                    .flex_1()
                                    .child(labeled_field("IMDb ID", &self.identify_imdb_input)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .child(labeled_field("TMDb ID", &self.identify_tmdb_input)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .child(labeled_field("TVDb ID", &self.identify_tvdb_input)),
                            )
                            .child(
                                div()
                                    .id("em-replace-imgs-toggle")
                                    .cursor(CursorStyle::PointingHand)
                                    .h(px(36.))
                                    .px(px(12.))
                                    .rounded(radii::control())
                                    .bg(if replace_imgs {
                                        colors::emerald_tint()
                                    } else {
                                        colors::pill_surface()
                                    })
                                    .border_1()
                                    .border_color(if replace_imgs {
                                        colors::emerald_border()
                                    } else {
                                        colors::border_subtle()
                                    })
                                    .flex()
                                    .items_center()
                                    .gap(px(7.))
                                    .text_size(px(crate::ui::theme::ft(11.5)))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(if replace_imgs {
                                        colors::emerald_light()
                                    } else {
                                        colors::text_muted()
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.identify_replace_images =
                                            !this.identify_replace_images;
                                        cx.notify();
                                    }))
                                    .child(icon(
                                        IconName::Image,
                                        13.,
                                        if replace_imgs {
                                            colors::emerald_light()
                                        } else {
                                            colors::text_muted()
                                        },
                                    ))
                                    .child("Replace existing images"),
                            ),
                    ),
            )
            .when_some(
                self.search_error
                    .clone()
                    .or_else(|| self.error_message.clone()),
                |col, err| col.child(error_banner(&err)),
            )
            // Search results
            .child(if self.searching {
                div()
                    .py(px(48.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(crate::ui::theme::ft(13.)))
                    .text_color(colors::text_muted())
                    .child("Searching Jellyfin remote metadata providers...")
                    .into_any_element()
            } else if !self.has_searched {
                div()
                    .py(px(48.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(crate::ui::theme::ft(13.)))
                    .text_color(colors::text_muted())
                    .child("Enter a title or Provider ID and click Search to browse matches.")
                    .into_any_element()
            } else if self.search_results.is_empty() {
                div()
                    .py(px(48.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(crate::ui::theme::ft(13.)))
                    .text_color(colors::text_muted())
                    .child("No matches found. Try simplifying the title or clearing the year.")
                    .into_any_element()
            } else {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(section_label(&format!(
                        "MATCHES FOUND ({})",
                        self.search_results.len()
                    )))
                    .children(self.search_results.iter().enumerate().map(|(idx, r)| {
                        let is_applying = self.applying_idx == Some(idx);
                        let mut id_chips: Vec<String> = r
                            .provider_ids
                            .iter()
                            .map(|(k, v)| format!("{}: {}", k, v))
                            .collect();
                        id_chips.sort();

                        div()
                            .id(SharedString::from(format!("em-res-{}", idx)))
                            .p(px(12.))
                            .rounded(radii::control())
                            .bg(colors::modal_wizard())
                            .border_1()
                            .border_color(colors::border_faint())
                            .hover(|s| s.border_color(colors::border_medium()))
                            .flex()
                            .items_center()
                            .gap(px(14.))
                            .child(
                                div()
                                    .w(px(64.))
                                    .h(px(94.))
                                    .flex_shrink_0()
                                    .rounded(radii::small())
                                    .bg(colors::card_placeholder())
                                    .overflow_hidden()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .map(|box_d| {
                                        if let Some(url) =
                                            r.image_url.clone().filter(|u| !u.is_empty())
                                        {
                                            box_d.child(
                                                cover_img(
                                                    SharedString::from(format!(
                                                        "em-res-img-{}",
                                                        idx
                                                    )),
                                                    url,
                                                )
                                                .rounded(radii::small())
                                                .with_fallback(|| {
                                                    icon(IconName::Film, 20., colors::text_subtle())
                                                        .into_any_element()
                                                }),
                                            )
                                        } else {
                                            box_d.child(icon(
                                                IconName::Film,
                                                20.,
                                                colors::text_subtle(),
                                            ))
                                        }
                                    }),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .flex_wrap()
                                            .gap(px(8.))
                                            .child(
                                                div()
                                                    .text_size(px(crate::ui::theme::ft(14.)))
                                                    .font_weight(gpui::FontWeight::BOLD)
                                                    .text_color(colors::text_primary())
                                                    .child(r.name.clone()),
                                            )
                                            .when_some(r.production_year, |row, y| {
                                                row.child(
                                                    div()
                                                        .px(px(6.))
                                                        .py(px(1.))
                                                        .rounded(radii::small())
                                                        .bg(colors::pill_surface())
                                                        .font_family(theme::FONT_MONO)
                                                        .text_size(px(crate::ui::theme::ft(11.)))
                                                        .text_color(colors::text_secondary())
                                                        .child(y.to_string()),
                                                )
                                            })
                                            .when_some(
                                                r.search_provider_name.clone(),
                                                |row, prov| {
                                                    row.child(
                                                        div()
                                                            .px(px(7.))
                                                            .py(px(1.))
                                                            .rounded(radii::pill())
                                                            .bg(colors::emerald_tint())
                                                            .border_1()
                                                            .border_color(colors::emerald_border())
                                                            .font_family(theme::FONT_MONO)
                                                            .text_size(px(crate::ui::theme::ft(
                                                                10.,
                                                            )))
                                                            .font_weight(gpui::FontWeight::BOLD)
                                                            .text_color(colors::emerald_light())
                                                            .child(prov),
                                                    )
                                                },
                                            ),
                                    )
                                    .when(!id_chips.is_empty(), |col| {
                                        col.child(div().flex().flex_wrap().gap(px(6.)).children(
                                            id_chips.into_iter().map(|chip| {
                                                div()
                                                    .font_family(theme::FONT_MONO)
                                                    .text_size(px(crate::ui::theme::ft(10.5)))
                                                    .text_color(colors::text_muted())
                                                    .child(chip)
                                            }),
                                        ))
                                    })
                                    .when_some(
                                        r.overview.clone().filter(|o| !o.trim().is_empty()),
                                        |col, ov| {
                                            col.child(
                                                div()
                                                    .text_size(px(crate::ui::theme::ft(12.)))
                                                    .line_height(px(crate::ui::theme::flh(17.)))
                                                    .max_h(px(34.))
                                                    .overflow_hidden()
                                                    .text_color(colors::text_muted())
                                                    .child(truncate_text_at_word(&ov, 195)),
                                            )
                                        },
                                    ),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("em-apply-{}", idx)))
                                    .cursor(CursorStyle::PointingHand)
                                    .flex_shrink_0()
                                    .px(px(14.))
                                    .py(px(8.))
                                    .rounded(radii::pill())
                                    .bg(if is_applying {
                                        colors::pill_surface()
                                    } else {
                                        colors::accent()
                                    })
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .text_size(px(crate::ui::theme::ft(12.)))
                                    .font_weight(gpui::FontWeight::EXTRA_BOLD)
                                    .text_color(if is_applying {
                                        colors::text_muted()
                                    } else {
                                        colors::on_accent()
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.apply_search_result(idx, cx);
                                    }))
                                    .child(icon(
                                        IconName::Check,
                                        13.,
                                        if is_applying {
                                            colors::text_muted()
                                        } else {
                                            colors::on_accent()
                                        },
                                    ))
                                    .child(if is_applying {
                                        "Applying..."
                                    } else if self.confirm_apply_idx == Some(idx) {
                                        "Confirm?"
                                    } else {
                                        "Apply"
                                    }),
                            )
                    }))
                    .into_any_element()
            })
            .into_any_element()
    }
}

fn tab_pill(
    id: &'static str,
    label: &'static str,
    ic: IconName,
    active: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .cursor(CursorStyle::PointingHand)
        .px(px(12.))
        .py(px(5.))
        .rounded(radii::pill())
        .bg(if active {
            colors::accent()
        } else {
            gpui::rgba(0x00000000).into()
        })
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(px(crate::ui::theme::ft(12.)))
        .font_weight(if active {
            gpui::FontWeight::EXTRA_BOLD
        } else {
            gpui::FontWeight::SEMIBOLD
        })
        .text_color(if active {
            colors::on_accent()
        } else {
            colors::text_muted()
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

fn section_label(label: &str) -> impl IntoElement {
    div()
        .text_size(px(crate::ui::theme::ft(11.)))
        .font_weight(gpui::FontWeight::BOLD)
        .text_color(colors::text_muted())
        .child(label.to_string())
}

fn labeled_field(label: &str, input: &Entity<TextInput>) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(5.))
        .child(
            div()
                .text_size(px(crate::ui::theme::ft(11.5)))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(colors::text_secondary())
                .child(label.to_string()),
        )
        .child(
            div()
                .h(px(36.))
                .px(px(11.))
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
                        .child(input.clone()),
                ),
        )
}

fn error_banner(msg: &str) -> impl IntoElement {
    div()
        .px(px(14.))
        .py(px(10.))
        .rounded(radii::control())
        .bg(colors::red_tint())
        .border_1()
        .border_color(colors::red_border())
        .flex()
        .items_center()
        .gap(px(9.))
        .text_size(px(crate::ui::theme::ft(12.)))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(colors::red_light())
        .child(icon(IconName::AlertCircle, 14., colors::red_light()))
        .child(msg.to_string())
}
