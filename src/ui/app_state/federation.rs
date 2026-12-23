//! Unified Library: the pool of signed-in servers, loading every server's libraries into one,
//! and sending each request about an item to the server that item came from.
//!
//! The signed-in profile (`active_session`) is the primary server: it owns the home layout,
//! preferences and the admin dashboard. With the Unified Library on, the other saved servers in
//! `FederationSettings::members` take part too, each with its own saved profile, endpoint,
//! token and health. Requests always go straight to the server that owns the item, so a token
//! never leaves its own server.

use crate::i18n::{tr, trf};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::future::join_all;
use gpui::Context;

use super::{CrustyFinState, UserChange, ViewCategory, build_hero_spotlight, classify_library};
use crate::backend::federation::{self, MergeBase, OriginTag};
use crate::backend::jellyfin::{JellyfinService, PersonFilter, PublicServerInfo, user_facing_error};
use crate::backend::models::SourceKey;
use crate::backend::models::{
    FederatedItemRef, FederationMember, FederationSettings, JellyfinServer, JellyfinSession,
    LibraryView, MediaItem, SeasonItem, release_watched_on, visible_next_up,
};
use crate::backend::normalizer::{normalize_server_url, server_host_label};

/// How many items each Home row keeps when several servers' rows are combined.
const RECENT_LIMIT: usize = 32;
const RECENT_KIND_LIMIT: usize = 24;
const RESUME_LIMIT: usize = 16;

/// A server taking part in the Unified Library, and how it is doing.
#[derive(Debug, Clone)]
pub struct FederatedEndpointState {
    pub tag: OriginTag,
    /// The saved profile used on this server; `server_url` is the endpoint in use.
    pub session: JellyfinSession,
    pub local_url: Option<String>,
    pub remote_url: Option<String>,
    /// The signed-in server. Its health lives in `server_online` & co. on the state.
    pub is_primary: bool,
    pub is_online: bool,
    pub ping_ms: Option<u64>,
    pub version: Option<String>,
    pub last_error: Option<String>,
    pub is_admin: Option<bool>,
    pub auth_failed: bool,
    last_probe: Option<Instant>,
    probe_in_flight: bool,
}

/// The servers to ask, cloned out of the state for background tasks. The primary comes first.
#[derive(Debug, Clone, Default)]
pub struct PoolView {
    primary_offline: bool,
    members: Vec<(OriginTag, JellyfinSession)>,
}

impl PoolView {
    pub fn members(&self) -> &[(OriginTag, JellyfinSession)] {
        &self.members
    }

    /// Only untagged legacy rows belong to the primary. Never substitute a different account.
    pub fn get(&self, server_id: Option<&str>) -> Option<&(OriginTag, JellyfinSession)> {
        match server_id.filter(|s| !s.is_empty()) {
            None if !self.primary_offline => self.members.first(),
            None => None,
            Some(id) => self.members.iter().find(|(tag, _)| tag.server_id == id),
        }
    }

    /// An item's details from every server holding it, merged, plus for a show its seasons and
    /// the episodes of `preferred_season` (else the first season). A server that fails is left
    /// out; it only errors when none answers.
    pub async fn fetch_details_bundle(
        &self,
        jf: &JellyfinService,
        item: &MediaItem,
        preferred_season: Option<String>,
    ) -> anyhow::Result<(MediaItem, Vec<SeasonItem>, Option<String>, Vec<MediaItem>)> {
        let targets: Vec<(OriginTag, JellyfinSession, String)> = federation::item_origins(item)
            .into_iter()
            .filter_map(|o| {
                let (t, s) = self.get(Some(&o.server_id))?;
                if o.user_id.as_ref().is_some_and(|uid| uid != &s.user_id) {
                    return None;
                }
                Some((t.clone(), s.clone(), o.item_id))
            })
            .collect();
        if targets.is_empty() {
            anyhow::bail!(tr("The server this title is on isn't connected"));
        }
        // A series card already identifies the show. Load its seasons while
        // Jellyfin returns the details and episode preview for that same copy.
        let known_series = item
            .media_type
            .as_deref()
            .is_some_and(|t| t.eq_ignore_ascii_case("Series"));
        let results = join_all(targets.iter().map(|(t, s, id)| async move {
            let details = jf.fetch_typed_item_details(&s.server_url, &s.user_id, id, &s.token);
            let (mut d, seasons) = if known_series {
                tokio::try_join!(details, async {
                    anyhow::Ok(Self::tagged_seasons(jf, t, s, id).await)
                })?
            } else {
                (details.await?, Vec::new())
            };
            federation::tag_item(&mut d, t);
            anyhow::Ok((d, seasons))
        }))
        .await;
        let mut first_err = None;
        let mut copies = Vec::new();
        let mut season_lists = Vec::new();
        for r in results {
            match r {
                Ok((d, seasons)) => {
                    copies.push(d);
                    season_lists.push(seasons);
                }
                Err(e) if first_err.is_none() => first_err = Some(e),
                Err(_) => {}
            }
        }
        if copies.is_empty() {
            return Err(first_err.unwrap_or_else(|| anyhow::anyhow!(tr("No server answered"))));
        }
        let details = federation::merge_group(copies, MergeBase::First);

        let is_series = details
            .media_type
            .as_deref()
            .is_some_and(|t| t.eq_ignore_ascii_case("Series"));
        if !is_series {
            return Ok((details, Vec::new(), None, Vec::new()));
        }
        let series_origins = federation::item_origins(&details);
        let seasons = if known_series {
            federation::merge_seasons(season_lists)
        } else {
            self.fetch_merged_seasons(jf, &series_origins).await
        };
        let chosen = preferred_season
            .and_then(|want| {
                seasons
                    .iter()
                    .find(|s| s.contains_key(&want))
                    .map(SeasonItem::key)
            })
            .or_else(|| seasons.first().map(SeasonItem::key));
        let episodes = match chosen
            .as_deref()
            .and_then(|id| seasons.iter().find(|s| s.key() == id))
        {
            Some(season) => self
                .fetch_merged_episodes(jf, &federation::season_origins(season), &series_origins)
                .await
                .unwrap_or_default(),
            None => Vec::new(),
        };
        Ok((details, seasons, chosen, episodes))
    }

    async fn tagged_seasons(
        jf: &JellyfinService,
        tag: &OriginTag,
        session: &JellyfinSession,
        series_id: &str,
    ) -> Vec<SeasonItem> {
        let mut seasons = jf
            .fetch_typed_show_seasons(
                &session.server_url,
                &session.user_id,
                series_id,
                &session.token,
            )
            .await
            .unwrap_or_default();
        for season in &mut seasons {
            if season.series_id.is_empty() {
                season.series_id = series_id.to_owned();
            }
        }
        federation::tag_seasons(&mut seasons, tag);
        seasons
    }

    /// A show's seasons from every server holding it, matched by number.
    pub async fn fetch_merged_seasons(
        &self,
        jf: &JellyfinService,
        series_origins: &[FederatedItemRef],
    ) -> Vec<SeasonItem> {
        let futs: Vec<_> = series_origins
            .iter()
            .filter_map(|o| {
                let (t, s) = self.get(Some(&o.server_id))?;
                if o.user_id.as_ref().is_some_and(|uid| uid != &s.user_id) {
                    return None;
                }
                Some(Self::tagged_seasons(jf, t, s, &o.item_id))
            })
            .collect();
        federation::merge_seasons(join_all(futs).await)
    }

    /// A person's page: their photo and bio from the server they were credited on, and the movies
    /// and shows they worked on across every server, one card per title, newest first.
    ///
    /// Only that server knows the person's id; the others, or every server when it is offline or
    /// gave no id, are asked by name. A server that fails is left out; it only errors when none
    /// answers.
    pub async fn fetch_person_page(
        &self,
        jf: &JellyfinService,
        person: &MediaItem,
    ) -> anyhow::Result<(Option<MediaItem>, Vec<MediaItem>)> {
        let name = person.title.trim();
        if self.members.is_empty() {
            anyhow::bail!(tr("No server is connected"));
        }
        // An empty PersonIds filter matches every title, so a person without an id goes by name.
        let id = person.id.trim();
        let home = self
            .get(person.origin_server_id.as_deref())
            .filter(|_| !id.is_empty());
        let home_id = home.map(|(t, _)| t.server_id.clone());
        let bio = async {
            let (tag, s) = home?;
            let mut p = jf
                .fetch_typed_item_details(&s.server_url, &s.user_id, id, &s.token)
                .await
                .ok()?;
            federation::tag_item(&mut p, tag);
            Some(p)
        };
        let lists = join_all(self.members.iter().map(|(t, s)| {
            let filter = if home_id.as_deref() == Some(t.server_id.as_str()) {
                PersonFilter::Id(id)
            } else {
                PersonFilter::Name(name)
            };
            async move {
                let mut items = jf
                    .fetch_person_filmography(&s.server_url, &s.user_id, &s.token, filter, 400)
                    .await?;
                federation::tag_items(&mut items, t);
                anyhow::Ok(items)
            }
        }));
        let (bio, results) = futures::join!(bio, lists);
        let mut first_err = None;
        let mut per_server = Vec::new();
        for r in results {
            match r {
                Ok(l) => per_server.push(l),
                Err(e) if first_err.is_none() => first_err = Some(e),
                Err(_) => {}
            }
        }
        if per_server.is_empty()
            && let Some(e) = first_err
        {
            return Err(e);
        }
        let mut titles = federation::merge_catalog(per_server);
        federation::sort_newest_first(&mut titles);
        Ok((bio, titles))
    }

    /// One season's episodes from every server holding it, matched by episode number.
    pub async fn fetch_merged_episodes(
        &self,
        jf: &JellyfinService,
        season_origins: &[FederatedItemRef],
        series_origins: &[FederatedItemRef],
    ) -> anyhow::Result<Vec<MediaItem>> {
        let futs: Vec<_> = season_origins
            .iter()
            .filter_map(|o| {
                let (t, s) = self.get(Some(&o.server_id))?;
                if o.user_id.as_ref().is_some_and(|uid| uid != &s.user_id) {
                    return None;
                }
                let series_id = o.series_id.clone().or_else(|| {
                    series_origins
                        .iter()
                        .find(|r| r.server_id == o.server_id)
                        .map(|r| r.item_id.clone())
                })?;
                let (t, s, season_id) = (t.clone(), s.clone(), o.item_id.clone());
                Some(async move {
                    let mut eps = jf
                        .fetch_typed_season_episodes(
                            &s.server_url,
                            &s.user_id,
                            &series_id,
                            &season_id,
                            &s.token,
                        )
                        .await?;
                    federation::tag_items(&mut eps, &t);
                    anyhow::Ok(eps)
                })
            })
            .collect();
        let mut lists = Vec::new();
        let mut first_err = None;
        for r in join_all(futs).await {
            match r {
                Ok(l) => lists.push(l),
                Err(e) if first_err.is_none() => first_err = Some(e),
                Err(_) => {}
            }
        }
        if lists.is_empty()
            && let Some(e) = first_err
        {
            return Err(e);
        }
        Ok(federation::merge_episodes(lists))
    }

    /// The copy of `item` to play: the version picked (else the first), on its own server, with
    /// that server's ids. Other servers' versions are dropped from the copy, so the player only
    /// offers files on the server it streams from.
    pub fn playback_target(
        &self,
        item: &MediaItem,
        source_override: Option<&SourceKey>,
    ) -> Option<(MediaItem, JellyfinSession)> {
        let sources = item.media_sources.as_deref().unwrap_or_default();
        let src = match source_override {
            Some(key) => Some(sources.iter().find(|s| s.matches(key))?),
            None if sources.is_empty() => None,
            None => Some(sources.iter().find(|s| {
                self.get(
                    s.origin_server_id
                        .as_deref()
                        .or(item.origin_server_id.as_deref()),
                )
                .is_some()
            })?),
        };
        let origin = src
            .and_then(|s| s.origin_server_id.clone())
            .or_else(|| item.origin_server_id.clone());
        let origin_item_id = src
            .and_then(|s| s.origin_item_id.clone())
            .unwrap_or_else(|| item.id.clone());
        let (tag, session) = self.get(origin.as_deref())?.clone();
        let expected_user = src
            .and_then(|s| s.origin_user_id.as_deref())
            .or(item.origin_user_id.as_deref());
        if expected_user.is_some_and(|uid| uid != session.user_id) {
            return None;
        }
        let mut target = item.clone();
        target.origin_user_id = Some(session.user_id.clone());
        target.set_copy_state(item.state_for(origin.as_deref(), &origin_item_id));
        if origin != item.origin_server_id || origin_item_id != item.id {
            let copy = item
                .merged_origins
                .iter()
                .find(|o| o.item_id == origin_item_id && Some(&o.server_id) == origin.as_ref())?;
            target.id = origin_item_id;
            target.series_id = copy.series_id.clone();
            target.season_id = copy.season_id.clone();
        }
        if origin.is_some() {
            target.origin_server_id = Some(tag.server_id.clone());
            target.origin_server_name = Some(tag.server_name.clone());
        }
        if let Some(srcs) = target.media_sources.as_mut() {
            srcs.retain(|s| {
                (s.origin_server_id.is_none() || s.origin_server_id == target.origin_server_id)
                    && s.origin_item_id
                        .as_deref()
                        .is_none_or(|oid| oid == target.id)
            });
        }
        Some((target, session))
    }

    /// Include offline copies in the plan so failed writes are reported to the viewer.
    pub(super) fn write_targets(
        &self,
        item: &MediaItem,
        server: &str,
        id: &str,
        cross_server: bool,
        skip_current: bool,
    ) -> Vec<(String, String, Option<JellyfinSession>)> {
        federation::item_origins(item)
            .into_iter()
            .filter(|o| {
                let same_server = o.server_id == server;
                (cross_server || same_server) && !(skip_current && same_server && o.item_id == id)
            })
            .map(|o| {
                let session = self
                    .get(Some(&o.server_id))
                    .filter(|(_, s)| o.user_id.as_ref().is_none_or(|id| id == &s.user_id))
                    .map(|(_, s)| s.clone());
                (o.server_id, o.item_id, session)
            })
            .collect()
    }

    #[cfg(test)]
    fn mirror_targets(
        &self,
        item: &MediaItem,
        server: Option<&str>,
        id: Option<&str>,
        cross: bool,
    ) -> Vec<(JellyfinSession, String)> {
        self.write_targets(item, server.unwrap(), id.unwrap(), cross, true)
            .into_iter()
            .filter_map(|(_, id, s)| Some((s?, id)))
            .collect()
    }

    /// Run `fetch` against each server in `targets` (server id + that server's own id for the
    /// thing being fetched, such as a library), tagging what comes back. Failures count as empty.
    pub async fn fan_out<F, Fut>(
        &self,
        targets: Vec<(String, String)>,
        fetch: F,
    ) -> Vec<Vec<MediaItem>>
    where
        F: Fn(&OriginTag, JellyfinSession, String) -> Fut,
        Fut: std::future::Future<Output = anyhow::Result<Vec<MediaItem>>>,
    {
        let futs: Vec<_> = targets
            .into_iter()
            .filter_map(|(server_id, id)| {
                let (t, s) = self.get(Some(&server_id))?;
                let t = t.clone();
                let fut = fetch(&t, s.clone(), id);
                Some(async move {
                    let mut items = fut.await.unwrap_or_default();
                    federation::tag_items(&mut items, &t);
                    items
                })
            })
            .collect();
        join_all(futs).await
    }
}

/// Run every planned write and return a separate outcome, including unavailable servers.
pub(super) async fn send_changes(
    jf: Arc<JellyfinService>,
    targets: Vec<(String, String, Option<JellyfinSession>)>,
    change: UserChange,
) -> Vec<(String, String, bool)> {
    join_all(targets.into_iter().map(|(server, id, session)| {
        let jf = jf.clone();
        async move {
            let ok = if let Some(s) = session {
                let (url, uid, tok) = (&s.server_url, &s.user_id, &s.token);
                match change {
                    UserChange::Watched(true) => jf.mark_played(url, uid, &id, tok).await,
                    UserChange::Watched(false) => jf.mark_unplayed(url, uid, &id, tok).await,
                    UserChange::Favorite(on) => jf.set_favorite(url, uid, &id, on, tok).await,
                    UserChange::Progress(_) => {
                        unreachable!("Resume positions are local to each copy")
                    }
                }
                .is_ok()
            } else {
                false
            };
            (server, id, ok)
        }
    }))
    .await
}

fn linked_profile<'a>(
    profiles: &'a [JellyfinSession],
    server: &JellyfinServer,
    uid: &str,
) -> Option<&'a JellyfinSession> {
    profiles.iter().find(|p| {
        p.user_id == uid
            && !uid.is_empty()
            && !p.token.is_empty()
            && server.matches_url(&p.server_url)
    })
}

/// What one server returned for the Home screen and catalogs.
#[derive(Debug, Clone)]
pub(super) struct MemberSnapshot {
    pub tag: OriginTag,
    pub loaded_url: String,
    pub auth_unauthorized: bool,
    pub is_admin: Option<bool>,
    pub views_err: Option<String>,
    pub views: Vec<LibraryView>,
    pub continue_watching: Vec<MediaItem>,
    pub next_up: Vec<MediaItem>,
    pub recent: Vec<MediaItem>,
    pub recent_movies: Vec<MediaItem>,
    pub recent_shows: Vec<MediaItem>,
    pub movies: Vec<MediaItem>,
    pub shows: Vec<MediaItem>,
    pub youtube: Vec<MediaItem>,
    pub ping: Result<(PublicServerInfo, u64), String>,
}

/// One server to load from.
#[derive(Debug, Clone)]
pub(super) struct MemberTarget {
    pub tag: OriginTag,
    pub session: JellyfinSession,
    pub local_url: Option<String>,
    pub remote_url: Option<String>,
    /// How many Next Up episodes to ask for: the row's worth plus the shows this account took
    /// off, so the row stays full without them.
    pub next_up_limit: usize,
}

/// Load one server's Home rows and catalogs, failing over between its LAN and remote
/// addresses first.
pub(super) async fn load_member_snapshot(
    jf: Arc<JellyfinService>,
    target: MemberTarget,
) -> MemberSnapshot {
    let MemberTarget {
        tag,
        session,
        local_url,
        remote_url,
        next_up_limit,
    } = target;
    let fail = |reason: String, unauthorized| MemberSnapshot {
        tag: tag.clone(),
        loaded_url: String::new(),
        auth_unauthorized: unauthorized,
        is_admin: None,
        views_err: Some(reason.clone()),
        ping: Err(reason),
        views: vec![],
        continue_watching: vec![],
        next_up: vec![],
        recent: vec![],
        recent_movies: vec![],
        recent_shows: vec![],
        movies: vec![],
        shows: vec![],
        youtube: vec![],
    };
    let Some(expected) = session.server_id.as_deref().filter(|s| !s.is_empty()) else {
        return fail(tr("Sign in again to verify this server").into(), true);
    };
    let ep = match jf
        .resolve_verified_endpoint(local_url.as_deref(), remote_url.as_deref(), Some(expected))
        .await
    {
        Ok(ep) => ep,
        Err(e) => return fail(user_facing_error(&e), false),
    };
    let url = ep.url;
    let tok = session.token;
    let uid = session.user_id;
    let is_admin = match jf.validate_session(&url, &tok).await {
        Ok(Some(user)) if !uid.is_empty() && user.id == uid => user.is_administrator(),
        Ok(_) => return fail(tr("Sign in again from Profiles").into(), true),
        Err(e) => return fail(user_facing_error(&e), false),
    };
    let (views_r, cw_r, next_r, rec_r, rec_m_r, rec_s_r, mov_r, shw_r) = tokio::join!(
        jf.get_user_views(&url, &uid, &tok),
        jf.fetch_continue_watching(&url, &uid, &tok),
        jf.fetch_next_up(&url, &uid, &tok, next_up_limit, None),
        jf.fetch_library_media(&url, &uid, &tok, None, Some("recently_added"), Some(32)),
        jf.fetch_library_media(
            &url,
            &uid,
            &tok,
            None,
            Some("recently_added_movies"),
            Some(24)
        ),
        jf.fetch_library_media(
            &url,
            &uid,
            &tok,
            None,
            Some("recently_added_shows"),
            Some(24)
        ),
        jf.fetch_library_media(&url, &uid, &tok, None, Some("movies"), None),
        jf.fetch_library_media(&url, &uid, &tok, None, Some("tvshows"), None),
    );

    let views_err = views_r.as_ref().err().map(user_facing_error);
    let mut views: Vec<LibraryView> = views_r
        .unwrap_or_default()
        .into_iter()
        .map(|v| LibraryView {
            id: v.id,
            name: v.name,
            collection_type: v.collection_type,
            origin_server_id: None,
            origin_server_name: None,
            federated_sources: Vec::new(),
        })
        .collect();
    federation::tag_views(&mut views, &tag);

    let yt_view_id = views
        .iter()
        .find(|v| classify_library(v) == ViewCategory::YouTube)
        .map(|v| v.id.clone());
    let youtube = match yt_view_id.as_deref() {
        Some(pid) => jf
            .fetch_library_media(&url, &uid, &tok, Some(pid), Some("youtube"), None)
            .await
            .unwrap_or_default(),
        None => Vec::new(),
    };
    let yt_ids: std::collections::HashSet<String> = youtube.iter().map(|y| y.id.clone()).collect();
    let not_youtube = |list: Vec<MediaItem>| -> Vec<MediaItem> {
        list.into_iter()
            .filter(|m| !yt_ids.contains(&m.id))
            .collect()
    };

    let tagged = |mut list: Vec<MediaItem>| {
        federation::tag_items(&mut list, &tag);
        list
    };
    MemberSnapshot {
        loaded_url: url,
        auth_unauthorized: false,
        is_admin,
        views_err,
        views,
        continue_watching: tagged(cw_r.unwrap_or_default()),
        next_up: tagged(next_r.unwrap_or_default()),
        recent: tagged(not_youtube(rec_r.unwrap_or_default())),
        recent_movies: tagged(not_youtube(rec_m_r.unwrap_or_default())),
        recent_shows: tagged(rec_s_r.unwrap_or_default()),
        movies: tagged(not_youtube(mov_r.unwrap_or_default())),
        shows: tagged(shw_r.unwrap_or_default()),
        youtube: tagged(youtube),
        ping: Ok((ep.info, ep.ping_ms)),
        tag,
    }
}

impl CrustyFinState {
    /// More than one server is being shown together.
    pub fn federation_active(&self) -> bool {
        self.federation_settings.enabled && self.federated_sessions.len() > 1
    }

    /// Show which server a card or version comes from.
    pub fn show_server_badges(&self) -> bool {
        self.federation_active()
    }

    /// The saved server a session belongs to: its id and display name.
    pub(super) fn origin_tag_for_session(&self, sess: &JellyfinSession) -> OriginTag {
        if let Some(srv) = self
            .saved_servers
            .iter()
            .find(|s| s.matches_url(&sess.server_url))
        {
            return OriginTag {
                user_id: sess.user_id.clone(),
                server_id: srv.id.clone(),
                server_name: self.server_display_label(srv),
            };
        }
        let host = server_host_label(&sess.server_url);
        OriginTag {
            user_id: sess.user_id.clone(),
            server_id: sess
                .server_id
                .clone()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| crate::backend::cache::server_endpoint_id(&sess.server_url)),
            server_name: sess
                .server_name
                .clone()
                .filter(|n| !n.is_empty())
                .unwrap_or(host),
        }
    }

    /// Only an explicitly linked account may supply this server’s credentials.
    fn member_profile(
        &self,
        member: &FederationMember,
    ) -> Option<(JellyfinServer, JellyfinSession)> {
        let srv = self
            .saved_servers
            .iter()
            .find(|s| s.id == member.server_id)?;
        let profile = linked_profile(&self.saved_profiles, srv, &member.user_id)?.clone();
        Some((srv.clone(), profile))
    }

    /// Bring `federated_sessions` in line with the signed-in profile and the Unified Library
    /// settings, keeping what is known about servers that stay.
    pub(super) fn rebuild_federation_pool(&mut self) {
        let Some(primary) = self.active_session.clone() else {
            self.federated_sessions.clear();
            self.federation_snapshots.clear();
            return;
        };
        let mut previous: HashMap<String, FederatedEndpointState> = self
            .federated_sessions
            .drain(..)
            .map(|m| (m.tag.server_id.clone(), m))
            .collect();
        let primary_tag = self.origin_tag_for_session(&primary);
        let (pl, pr) = self.endpoints_for_session(&primary);
        let mut pool = vec![FederatedEndpointState {
            tag: primary_tag.clone(),
            session: primary,
            local_url: pl,
            remote_url: pr,
            is_primary: true,
            is_online: self.server_online,
            ping_ms: self.server_ping_ms,
            version: self.server_version.clone(),
            last_error: None,
            is_admin: self.user_is_admin,
            auth_failed: self.session_auth_failed,
            last_probe: None,
            probe_in_flight: false,
        }];
        previous.remove(&primary_tag.server_id);

        if self.federation_settings.enabled {
            let members = self.federation_settings.members.clone();
            for member in &members {
                let Some((srv, profile)) = self.member_profile(member) else {
                    continue;
                };
                if pool.iter().any(|m| m.tag.server_id == srv.id) {
                    continue;
                }
                let tag = OriginTag {
                    user_id: profile.user_id.clone(),
                    server_id: srv.id.clone(),
                    server_name: self.server_display_label(&srv),
                };
                let (l, r) = srv.normalized_endpoints();
                match previous.remove(&srv.id) {
                    // Same profile as before: keep its resolved address and health.
                    Some(mut kept)
                        if kept.session.user_id == profile.user_id
                            && kept.session.token == profile.token
                            && srv.matches_url(&kept.session.server_url) =>
                    {
                        kept.probe_in_flight = false;
                        kept.tag = tag;
                        kept.local_url = l;
                        kept.remote_url = r;
                        kept.is_primary = false;
                        pool.push(kept);
                    }
                    _ => pool.push(FederatedEndpointState {
                        tag,
                        session: profile,
                        local_url: l,
                        remote_url: r,
                        is_primary: false,
                        is_online: false,
                        ping_ms: srv.ping_ms,
                        version: srv.version.clone(),
                        last_error: None,
                        is_admin: None,
                        auth_failed: false,
                        last_probe: None,
                        probe_in_flight: false,
                    }),
                }
            }
        }
        let keep: std::collections::HashSet<String> =
            pool.iter().map(|m| m.tag.server_id.clone()).collect();
        self.federation_snapshots.retain(|id, _| keep.contains(id));
        self.federated_sessions = pool;
        crate::ui::widgets::media_card::set_server_badges(self.show_server_badges());
    }

    /// The servers to ask, for a background task.
    pub fn pool_view(&self) -> PoolView {
        let members = self
            .federated_sessions
            .iter()
            .filter(|m| m.is_online && !m.auth_failed)
            .map(|m| (m.tag.clone(), m.session.clone()))
            .collect();
        PoolView {
            members,
            primary_offline: !self.server_online || self.session_auth_failed,
        }
    }

    /// The signed-in profile on the server `origin` names (the primary for `None`).
    pub fn session_for_origin(&self, origin: Option<&str>) -> Option<JellyfinSession> {
        self.pool_view().get(origin).map(|(_, s)| s.clone())
    }

    /// The signed-in profile on the server `item` came from.
    pub fn session_for_item(&self, item: &MediaItem) -> Option<JellyfinSession> {
        self.session_for_origin(item.origin_server_id.as_deref())
            .filter(|s| {
                item.origin_user_id
                    .as_ref()
                    .is_none_or(|id| id == &s.user_id)
            })
    }

    pub fn is_admin_for(&self, origin: Option<&str>) -> Option<bool> {
        self.federated_sessions
            .iter()
            .find(|m| {
                origin
                    .filter(|s| !s.is_empty())
                    .map_or(m.is_primary, |id| m.tag.server_id == id)
            })
            .filter(|m| m.is_online && !m.auth_failed)?
            .is_admin
    }

    pub fn admin_session(&self, origin: Option<&str>) -> Option<JellyfinSession> {
        if self.is_admin_for(origin) != Some(true) {
            return None;
        }
        self.session_for_origin(origin)
    }

    /// Whether any server in the pool can be reached. The offline banner only shows when
    /// none can.
    pub fn any_server_online(&self) -> bool {
        self.server_online
            || self
                .federated_sessions
                .iter()
                .any(|m| !m.is_primary && m.is_online)
    }

    /// `(online, ping)` of a pool member, reading the primary's from the state.
    pub fn member_health(&self, m: &FederatedEndpointState) -> (bool, Option<u64>) {
        if m.is_primary {
            (self.server_online, self.server_ping_ms)
        } else {
            (m.is_online, m.ping_ms)
        }
    }

    /// Whether `server` is one of the Unified Library's other servers.
    pub fn is_federation_member(&self, server: &JellyfinServer) -> bool {
        self.federation_settings
            .members
            .iter()
            .any(|m| m.server_id == server.id)
    }

    /// Where an admin action on `item` goes: the version picked on its details page when that
    /// is another server's copy, else the item's own server. Returns `(server id, item id)`.
    pub fn admin_target(&self, item: &MediaItem) -> (Option<String>, String) {
        let picked = self
            .selected_media_for_details
            .as_ref()
            .filter(|d| d.same_card(item))
            .and(self.selected_source.as_ref())
            .and_then(|sid| item.media_sources.as_ref()?.iter().find(|s| s.matches(sid)));
        match picked {
            Some(src) if src.origin_server_id.is_some() => (
                src.origin_server_id.clone(),
                src.origin_item_id
                    .clone()
                    .unwrap_or_else(|| item.id.clone()),
            ),
            _ => (item.origin_server_id.clone(), item.id.clone()),
        }
    }

    /// The copy of `item` to play: the version picked (else the first), on its own server, with
    /// that server's ids. Other servers' versions are dropped from the copy, so the player only
    /// offers files on the server it streams from.
    pub fn playback_target(
        &self,
        item: &MediaItem,
        source_override: Option<&SourceKey>,
    ) -> Option<(MediaItem, JellyfinSession)> {
        self.pool_view().playback_target(item, source_override)
    }

    /// Every server's copy of the show `item` (an episode or the show itself) belongs to, as
    /// far as the loaded catalogs know.
    pub fn series_origins_for(&self, item: &MediaItem) -> Vec<FederatedItemRef> {
        let Some(series_id) = item.series_id.as_deref().filter(|s| !s.is_empty()) else {
            return federation::item_origins(item);
        };
        let known = self
            .selected_media_for_details
            .iter()
            .chain(self.shows_catalog.iter())
            .chain(self.library_items.values().flatten())
            .find(|m| {
                m.has_origin(item.origin_server_id.as_deref(), series_id)
                    && !m.merged_origins.is_empty()
            });
        match known {
            Some(series) => series.merged_origins.clone(),
            None => vec![FederatedItemRef {
                user_id: item.origin_user_id.clone(),
                state: Default::default(),
                server_id: item.origin_server_id.clone().unwrap_or_default(),
                server_name: item.origin_server_name.clone().unwrap_or_default(),
                item_id: series_id.to_string(),
                series_id: Some(series_id.to_string()),
                season_id: None,
            }],
        }
    }

    /// Load targets for every server in the pool, the primary first.
    pub(super) fn member_targets(&self) -> Vec<MemberTarget> {
        self.federated_sessions
            .iter()
            .map(|m| {
                let mut session = if m.is_primary {
                    self.active_session
                        .clone()
                        .unwrap_or_else(|| m.session.clone())
                } else {
                    m.session.clone()
                };
                if session.server_id.as_deref().is_none_or(str::is_empty)
                    && let Some(server) =
                        self.saved_servers.iter().find(|s| s.id == m.tag.server_id)
                {
                    session.server_id = self.cache.jellyfin_id(server).ok().flatten();
                }
                let (local_url, remote_url) = if m.is_primary {
                    self.endpoints_for_session(&session)
                } else {
                    (m.local_url.clone(), m.remote_url.clone())
                };
                let hidden = self
                    .next_up_hidden
                    .iter()
                    .filter(|h| h.server_id == m.tag.server_id && h.user_id == session.user_id)
                    .count();
                MemberTarget {
                    tag: m.tag.clone(),
                    session,
                    local_url,
                    remote_url,
                    next_up_limit: RESUME_LIMIT + hidden.min(RESUME_LIMIT * 2),
                }
            })
            .collect()
    }

    /// Publish each verified server as it becomes ready. Other servers may still be loading.
    pub(super) fn apply_member_snapshot(&mut self, snap: MemberSnapshot, cx: &mut Context<Self>) {
        let id = snap.tag.server_id.clone();
        let Some(m) = self
            .federated_sessions
            .iter_mut()
            .find(|m| m.tag.server_id == id)
        else {
            return;
        };
        if m.is_primary && snap.auth_unauthorized {
            // A confirmed rejection ends this profile's access. Network failures alone
            // leave independently authenticated servers available.
            self.content_generation = self.content_generation.wrapping_add(1);
            self.clear_server_session_content(cx);
            self.session_auth_failed = true;
            self.is_loading_content = false;
            self.active_modal = None;
            cx.notify();
            return;
        }
        let was_online = m.is_online;
        let was_signed_out = m.auth_failed;
        m.probe_in_flight = false;
        m.auth_failed = snap.auth_unauthorized;
        m.is_online = snap.ping.is_ok() && snap.views_err.is_none() && !m.auth_failed;
        m.is_admin = snap.is_admin;
        m.ping_ms = snap.ping.as_ref().ok().map(|(_, ms)| *ms);
        m.last_error = snap.views_err.clone();
        if let Ok((info, ms)) = &snap.ping {
            m.version = Some(info.version.clone());
            m.session.server_url = snap.loaded_url.clone();
            m.session.server_id = Some(info.id.clone());
            let _ = self
                .cache
                .update_server_ping(&snap.loaded_url, *ms, &info.version);
        }
        if m.is_primary {
            self.session_auth_failed = m.auth_failed;
            self.user_is_admin = m.is_admin;
            self.server_online = m.is_online;
            self.server_ping_ms = m.ping_ms;
            self.server_version = m.version.clone();
            self.content_load_failed = !m.is_online;
            if m.is_online
                && self.active_session.as_ref().is_some_and(|s| {
                    s.server_url != m.session.server_url || s.server_id != m.session.server_id
                })
            {
                self.active_session = Some(m.session.clone());
                let _ = self.cache.set_active_session(self.active_session.as_ref());
            }
        }
        let online = m.is_online;
        let auth_changed = was_signed_out != m.auth_failed;
        let name = m.tag.server_name.clone();
        let was_initializing = self.is_initializing;
        if online || !self.is_loading_content {
            self.is_initializing = false;
        }
        if snap.auth_unauthorized {
            self.federation_snapshots.remove(&id);
            if !was_signed_out {
                self.show_toast(
                    trf("{} requires sign-in. Open Profiles to reconnect.", &[&name]),
                    true,
                    cx,
                );
            }
        } else if online {
            if release_watched_on(
                &mut self.next_up_hidden,
                &snap.tag.server_id,
                &snap.tag.user_id,
                &snap.next_up,
            ) {
                self.save_hidden_next_up();
            }
            self.federation_snapshots.insert(id, snap);
        } else if was_online || self.is_loading_content || was_initializing {
            self.show_toast(trf("{} is unavailable", &[&name]), true, cx);
        }
        if !online && !was_online && !auth_changed {
            cx.notify();
            return;
        }
        self.rebuild_merged_content();
        if auth_changed {
            self.nav_back_stack.clear();
            self.nav_forward_stack.clear();
            self.context_menu = None;
        }
        if was_online != online || auth_changed {
            self.invalidate_scoped_views(cx);
        }
        cx.notify();
    }

    /// Build the Home rows, catalogs and library tabs from the servers' latest snapshots. With
    /// one server this is that server's lists as they came.
    pub(super) fn rebuild_merged_content(&mut self) {
        self.catalog_revision = self.catalog_revision.wrapping_add(1);
        super::forget_catalog_memos();
        let order: Vec<String> = self
            .federated_sessions
            .iter()
            .map(|m| m.tag.server_id.clone())
            .collect();
        let snaps: Vec<&MemberSnapshot> = order
            .iter()
            .filter_map(|id| self.federation_snapshots.get(id))
            .collect();
        let primary_id = order.first().cloned().unwrap_or_default();
        if order.len() == 1 && snaps.len() == 1 {
            let s = snaps[0].clone();
            let fed = &self.federation_settings;
            self.library_views = if fed.enabled && fed.combine_libraries_by_type {
                federation::merge_views(vec![(s.tag.clone(), s.views)], &primary_id, true)
            } else {
                s.views
            };
            let mut cw = federation::merge_resume(vec![s.continue_watching]);
            cw.truncate(RESUME_LIMIT);
            self.continue_watching = cw;
            let mut next =
                federation::merge_next_up(vec![visible_next_up(&s.next_up, &self.next_up_hidden)]);
            next.truncate(RESUME_LIMIT);
            self.next_up_shows = next;
            self.recently_added = federation::merge_recent(vec![s.recent], RECENT_LIMIT);
            self.recently_added_movies =
                federation::merge_recent(vec![s.recent_movies], RECENT_KIND_LIMIT);
            self.recently_added_shows =
                federation::merge_recent(vec![s.recent_shows], RECENT_KIND_LIMIT);
            self.movies_catalog = federation::merge_catalog(vec![s.movies]);
            self.shows_catalog = federation::merge_catalog(vec![s.shows]);
            self.youtube_catalog = s.youtube;
        } else {
            let lists = |f: fn(&MemberSnapshot) -> &Vec<MediaItem>| -> Vec<Vec<MediaItem>> {
                snaps.iter().map(|s| f(s).clone()).collect()
            };
            self.library_views = federation::merge_views(
                snaps
                    .iter()
                    .map(|s| (s.tag.clone(), s.views.clone()))
                    .collect(),
                &primary_id,
                self.federation_settings.combine_libraries_by_type,
            );
            let mut cw = federation::merge_resume(lists(|s| &s.continue_watching));
            cw.truncate(RESUME_LIMIT);
            self.continue_watching = cw;
            let mut next = federation::merge_next_up(
                snaps
                    .iter()
                    .map(|s| visible_next_up(&s.next_up, &self.next_up_hidden))
                    .collect(),
            );
            next.truncate(RESUME_LIMIT);
            self.next_up_shows = next;
            self.recently_added = federation::merge_recent(lists(|s| &s.recent), RECENT_LIMIT);
            self.recently_added_movies =
                federation::merge_recent(lists(|s| &s.recent_movies), RECENT_KIND_LIMIT);
            self.recently_added_shows =
                federation::merge_recent(lists(|s| &s.recent_shows), RECENT_KIND_LIMIT);
            let mut movies = federation::merge_catalog(lists(|s| &s.movies));
            federation::sort_by_title(&mut movies);
            self.movies_catalog = movies;
            let mut shows = federation::merge_catalog(lists(|s| &s.shows));
            federation::sort_by_title(&mut shows);
            self.shows_catalog = shows;
            let mut youtube: Vec<MediaItem> = lists(|s| &s.youtube).into_iter().flatten().collect();
            federation::sort_by_title(&mut youtube);
            self.youtube_catalog = youtube;
        }

        let had_hero = !self.hero_items.is_empty();
        self.hero_items = build_hero_spotlight(
            &self.recently_added,
            &self.movies_catalog,
            &self.shows_catalog,
            self.launch_seed,
        );
        if !had_hero && !self.hero_items.is_empty() {
            self.hero_index = 0;
            self.prev_hero_index = None;
            self.hero_elapsed_ms = 0;
            self.hero_hover_mask = 0;
            self.hero_hovered = false;
        } else if self.hero_index >= self.hero_items.len() {
            self.hero_index = 0;
        }
        if self
            .prev_hero_index
            .is_some_and(|p| p >= self.hero_items.len())
        {
            self.prev_hero_index = None;
        }
    }

    /// Check servers that are down, and reload a server's part of the library when it is back.
    /// Called from the connectivity monitor; `trouble` means a request just failed somewhere.
    pub(super) fn tick_federation_members(&mut self, trouble: bool, cx: &mut Context<Self>) {
        if !trouble
            && self
                .federated_sessions
                .iter()
                .all(|m| m.is_online || m.auth_failed)
        {
            return;
        }
        let epoch = self.load_epoch;
        let generation = self.content_generation;
        let targets = self.member_targets();
        for (m, target) in self.federated_sessions.iter_mut().zip(targets) {
            if m.probe_in_flight || m.auth_failed || (m.is_online && !trouble) {
                continue;
            }
            let gap = Duration::from_secs(if m.is_online { 5 } else { 10 });
            if m.last_probe.is_some_and(|t| t.elapsed() < gap) {
                continue;
            }
            m.probe_in_flight = true;
            m.last_probe = Some(Instant::now());
            let jf = self.jellyfin.clone();
            let id = m.tag.server_id.clone();
            let online = m.is_online;
            cx.spawn(async move |this: gpui::WeakEntity<Self>, cx| {
                let snapshot = crate::tokio_rt::run_tokio(async move {
                    if online
                        && let Ok((info, _)) = jf
                            .ping_server_with_timeout(
                                &target.session.server_url,
                                Duration::from_secs(4),
                            )
                            .await
                        && target
                            .session
                            .server_id
                            .as_deref()
                            .is_some_and(|s| s.eq_ignore_ascii_case(&info.id))
                    {
                        return None;
                    }
                    Some(load_member_snapshot(jf, target).await)
                })
                .await;
                let _ = this.update(cx, |state, cx| {
                    if state.content_generation != generation || state.load_epoch != epoch {
                        return;
                    }
                    if let Some(snap) = snapshot {
                        state.apply_member_snapshot(snap, cx);
                    } else if let Some(m) = state
                        .federated_sessions
                        .iter_mut()
                        .find(|m| m.tag.server_id == id)
                    {
                        m.probe_in_flight = false;
                    }
                });
            })
            .detach();
        }
    }

    fn primary_key(&self) -> Option<(String, String)> {
        let primary = self.active_session.as_ref()?;
        Some((
            self.origin_tag_for_session(primary).server_id,
            primary.user_id.clone(),
        ))
    }

    pub(super) fn read_profile_links(&mut self) {
        self.federation_settings = self
            .primary_key()
            .map(|(s, u)| self.cache.get_federation_settings(&s, &u))
            .unwrap_or_default();
        self.apply_copy_choice();
    }

    /// "Best quality only" counts while the Unified Library is on.
    pub(crate) fn apply_copy_choice(&self) {
        federation::set_best_copy_only(
            self.federation_settings.enabled && self.federation_settings.best_copy_only,
        );
    }

    pub fn linked_user(&self, server: &JellyfinServer) -> Option<&str> {
        self.federation_settings
            .members
            .iter()
            .find(|m| m.server_id == server.id)
            .map(|m| m.user_id.as_str())
    }

    fn commit_links(
        &mut self,
        settings: FederationSettings,
        reload: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((s, u)) = self.primary_key() else {
            return false;
        };
        if self
            .cache
            .set_federation_settings(&s, &u, &settings)
            .is_err()
        {
            self.show_toast(tr("Could not save Unified Library settings"), true, cx);
            return false;
        }
        self.federation_settings = settings;
        self.apply_copy_choice();
        if reload {
            self.reload_for_federation_change(cx);
        }
        cx.notify();
        true
    }

    pub fn set_federation_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.federation_settings.enabled != enabled {
            self.commit_links(
                FederationSettings {
                    enabled,
                    ..self.federation_settings.clone()
                },
                true,
                cx,
            );
        }
    }

    pub fn set_member_profile(
        &mut self,
        server: &JellyfinServer,
        user: Option<&str>,
        cx: &mut Context<Self>,
    ) -> bool {
        if self
            .active_session
            .as_ref()
            .is_none_or(|s| server.matches_url(&s.server_url))
        {
            return false;
        }
        let mut settings = self.federation_settings.clone();
        settings.members.retain(|m| m.server_id != server.id);
        if let Some(uid) = user {
            if linked_profile(&self.saved_profiles, server, uid).is_none() {
                self.show_toast(tr("Sign in to this profile again"), true, cx);
                return false;
            }
            settings.members.push(FederationMember {
                server_id: server.id.clone(),
                server_url: normalize_server_url(&server.url),
                user_id: uid.to_owned(),
            });
        }
        self.commit_links(settings, self.federation_settings.enabled, cx)
    }

    /// Saved servers or profiles changed. The library reloads, dropping tasks that may still hold
    /// old credentials, only when that can change what it shows: the Unified Library is in use,
    /// or `signed_in_server_changed`. Adding or removing an unused server leaves Home alone.
    pub fn saved_accounts_changed(
        &mut self,
        signed_in_server_changed: bool,
        cx: &mut Context<Self>,
    ) {
        let unified = self.federation_active();
        self.persist_from_cache();
        self.read_profile_links();
        if unified || signed_in_server_changed {
            self.reload_for_federation_change(cx);
        } else {
            cx.notify();
        }
    }

    /// Save a profile just signed in to on another server and add that server to the Unified
    /// Library, staying signed in where the user is.
    pub fn add_unified_member_session(&mut self, session: JellyfinSession, cx: &mut Context<Self>) {
        let clean_url = normalize_server_url(&session.server_url);
        let mut sess = session;
        sess.server_url = clean_url.clone();
        let candidate = JellyfinServer {
            id: sess.server_id.clone().unwrap_or_else(|| clean_url.clone()),
            name: sess
                .server_name
                .clone()
                .unwrap_or_else(|| "Jellyfin Server".to_string()),
            url: clean_url.clone(),
            local_url: sess.local_url.clone(),
            remote_url: sess.remote_url.clone(),
            last_connected: Some(chrono::Utc::now().to_rfc3339()),
            last_user_id: Some(sess.user_id.clone()),
            last_username: Some(sess.username.clone()),
            ping_ms: None,
            version: None,
        };
        let Ok(saved) =
            self.cache
                .upsert_server_endpoints(&candidate, sess.server_id.as_deref(), true)
        else {
            self.show_toast(
                tr("Could not save this server. Check its identity and addresses."),
                true,
                cx,
            );
            return;
        };
        sess.server_name = Some(saved.name.clone());
        if self
            .cache
            .save_profile(
                &sess.server_url,
                &sess.user_id,
                &sess.username,
                &sess.token,
                sess.server_name.as_deref(),
                sess.server_id.as_deref(),
                sess.primary_image_tag.as_deref(),
            )
            .is_err()
        {
            self.show_toast(tr("Could not save this profile"), true, cx);
            return;
        }
        self.persist_from_cache();
        if self.set_member_profile(&saved, Some(&sess.user_id), cx) {
            self.show_toast(
                trf("Linked {} on {}", &[&sess.username, &saved.name]),
                false,
                cx,
            );
        }
    }

    pub fn set_federation_sync(
        &mut self,
        sync_watched: bool,
        sync_favorites: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        self.commit_links(
            FederationSettings {
                sync_watched,
                sync_favorites,
                ..self.federation_settings.clone()
            },
            false,
            cx,
        )
    }

    /// How the Unified Library combines: library tabs by kind or by name, and a title's copies
    /// as every version or the best only. The library reloads to show it.
    pub fn set_federation_combining(
        &mut self,
        by_type: bool,
        best_only: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let settings = FederationSettings {
            combine_libraries_by_type: by_type,
            best_copy_only: best_only,
            ..self.federation_settings.clone()
        };
        if settings == self.federation_settings {
            return true;
        }
        let reload = self.federation_settings.enabled;
        self.commit_links(settings, reload, cx)
    }

    fn reload_for_federation_change(&mut self, cx: &mut Context<Self>) {
        self.content_generation = self.content_generation.wrapping_add(1);
        self.clear_server_session_content(cx);
        self.active_view_id = "home".to_string();
        self.load_content(cx);
        cx.notify();
    }

    /// The label for the server line in the top bar: the signed-in server, or the Unified
    /// Library with how many servers answer.
    pub fn federation_label(&self) -> Option<String> {
        if !self.federation_active() {
            return None;
        }
        let total = self.federated_sessions.len();
        let online = self
            .federated_sessions
            .iter()
            .filter(|m| self.member_health(m).0)
            .count();
        Some(if online == total {
            trf("Unified · {} servers", &[&total])
        } else {
            trf("Unified · {} of {} online", &[&online, &total])
        })
    }
}

/// Combine one list per server: as it came for one server, else merged per `merge`.
pub(super) fn combine<T>(
    mut lists: Vec<Vec<T>>,
    merge: impl FnOnce(Vec<Vec<T>>) -> Vec<T>,
) -> Vec<T> {
    match lists.len() {
        0 => Vec::new(),
        1 => lists.pop().unwrap_or_default(),
        _ => merge(lists),
    }
}

#[cfg(test)]
mod tests {
    //! Two mock Jellyfin servers with their own tokens and an overlapping title, plus one that
    //! is offline: loading, merging and per-item routing end to end.
    use super::*;
    use std::sync::Mutex;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    struct MockServer {
        url: String,
        /// Request lines that arrived with another server's token (or none).
        foreign_tokens: Arc<Mutex<Vec<String>>>,
        seen: Arc<Mutex<Vec<String>>>,
        task: tokio::task::JoinHandle<()>,
    }

    fn movie_json(id: &str, title: &str, tmdb: &str, height: i32) -> serde_json::Value {
        serde_json::json!({
            "Id": id, "Name": title, "Type": "Movie", "ProductionYear": 2016,
            "ProviderIds": { "Tmdb": tmdb },
            "MediaSources": [{
                "Id": format!("src-{id}"), "Name": format!("{title} - {height}p"), "Container": "mkv",
                "MediaStreams": [{ "Type": "Video", "Index": 0, "Height": height, "Width": height * 16 / 9 }]
            }]
        })
    }

    /// A server answering the calls a load and a details page make. `movies` are its library.
    async fn mock_server(
        key: &'static str,
        admin: bool,
        movies: Vec<serde_json::Value>,
    ) -> MockServer {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let foreign_tokens = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (ft, sn) = (foreign_tokens.clone(), seen.clone());
        let series_requests = Arc::new(tokio::sync::Barrier::new(2));
        let task = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let (ft, sn, movies) = (ft.clone(), sn.clone(), movies.clone());
                let series_requests = series_requests.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 16 * 1024];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]).to_string();
                    let line = req.lines().next().unwrap_or("").to_string();
                    let path = line.split_whitespace().nth(1).unwrap_or("").to_string();
                    sn.lock().unwrap().push(path.clone());
                    let public = path.starts_with("/System/Info/Public");
                    if (public && req.contains("Token=\"tok-"))
                        || (!public && !req.contains(&format!("Token=\"tok-{key}\"")))
                    {
                        ft.lock().unwrap().push(line.clone());
                    }
                    let uid = format!("/Users/u-{key}");
                    // The parallel-series fixture won't answer either request until
                    // both arrive, so the test doesn't rely on wall-clock timings.
                    if path.starts_with(&format!("{uid}/Items/parallel-series?"))
                        || path.starts_with("/Shows/parallel-series/Seasons?")
                    {
                        series_requests.wait().await;
                    }
                    let body = if public {
                        serde_json::json!({ "ServerName": format!("Server {key}"), "Version": "10.10.3", "Id": format!("jf-{key}") })
                    } else if path.starts_with("/Users/Me") {
                        serde_json::json!({ "Id": format!("u-{key}"), "Name": "viewer", "Policy": { "IsAdministrator": admin } })
                    } else if path.starts_with(&format!("{uid}/Views")) {
                        serde_json::json!({ "Items": [{ "Id": format!("view-movies-{key}"), "Name": "Movies", "CollectionType": "movies" }] })
                    } else if path.starts_with("/Shows/parallel-series/Seasons?") {
                        serde_json::json!({ "Items": [{ "Id": "season-1", "IndexNumber": 1 }] })
                    } else if let Some(rest) = path.strip_prefix(&format!("{uid}/Items/")) {
                        let id = rest.split('?').next().unwrap_or("");
                        match movies.iter().find(|m| m["Id"] == id) {
                            Some(m) => m.clone(),
                            None => serde_json::Value::Null,
                        }
                    } else if path.starts_with(&format!("{uid}/Items?"))
                        && path.contains("IncludeItemTypes=Movie&")
                        && path.contains("SortBy=SortName")
                    {
                        serde_json::json!({ "Items": movies })
                    } else {
                        serde_json::json!({ "Items": [] })
                    };
                    let (status, body) = if key == "b" && path.contains("/FavoriteItems/") {
                        ("403 Forbidden", String::new())
                    } else if body.is_null() {
                        ("404 Not Found", String::new())
                    } else {
                        ("200 OK", body.to_string())
                    };
                    let resp = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });
        MockServer {
            url,
            foreign_tokens,
            seen,
            task,
        }
    }

    fn member(key: &str, url: &str) -> (OriginTag, JellyfinSession) {
        (
            OriginTag {
                user_id: format!("u-{key}"),
                server_id: format!("srv-{key}"),
                server_name: format!("Server {key}"),
            },
            JellyfinSession {
                server_url: url.to_string(),
                user_id: format!("u-{key}"),
                username: "viewer".into(),
                token: format!("tok-{key}"),
                server_name: Some(format!("Server {key}")),
                server_id: Some(format!("jf-{key}")),
                primary_image_tag: None,
                local_url: Some(url.to_string()),
                remote_url: None,
            },
        )
    }

    fn target((tag, session): &(OriginTag, JellyfinSession)) -> MemberTarget {
        MemberTarget {
            tag: tag.clone(),
            session: session.clone(),
            local_url: session.local_url.clone(),
            remote_url: None,
            next_up_limit: RESUME_LIMIT,
        }
    }

    #[test]
    fn missing_link_never_falls_back_by_username_or_server_history() {
        let (_, profile) = member("a", "https://one.example.test");
        let mut second = profile.clone();
        second.user_id = "second".into();
        let server = JellyfinServer {
            id: "srv-a".into(),
            name: "Server A".into(),
            url: profile.server_url.clone(),
            local_url: None,
            remote_url: Some(profile.server_url.clone()),
            last_connected: None,
            last_user_id: Some(profile.user_id.clone()),
            last_username: Some(profile.username.clone()),
            ping_ms: None,
            version: None,
        };
        let mut accounts = vec![profile, second];
        assert_eq!(
            linked_profile(&accounts, &server, "second")
                .unwrap()
                .user_id,
            "second"
        );
        accounts[1].token.clear();
        assert!(linked_profile(&accounts, &server, "second").is_none());
        accounts.pop();
        assert!(linked_profile(&accounts, &server, "second").is_none());
    }

    #[tokio::test]
    async fn favorite_write_reports_each_servers_outcome() {
        let (mut pool, item) = collision_fixture();
        let a = mock_server("a", true, vec![]).await;
        let b = mock_server("b", false, vec![]).await;
        pool.members[0].1.server_url = a.url.clone();
        pool.members[1].1.server_url = b.url.clone();
        let targets = pool.write_targets(&item, "srv-a", "shared", true, false);
        let results = send_changes(
            Arc::new(JellyfinService::new()),
            targets,
            UserChange::Favorite(true),
        )
        .await;
        assert_eq!(
            results,
            vec![
                ("srv-a".into(), "shared".into(), true),
                ("srv-b".into(), "shared".into(), false)
            ]
        );
        assert!(
            a.foreign_tokens.lock().unwrap().is_empty()
                && b.foreign_tokens.lock().unwrap().is_empty()
        );
        a.task.abort();
        b.task.abort();
    }

    #[tokio::test]
    async fn failover_skips_wrong_instance_and_never_sends_it_credentials() {
        let wrong = mock_server("wrong", true, vec![]).await;
        let right = mock_server("right", false, vec![]).await;
        let jf = Arc::new(JellyfinService::new());
        let mut request = target(&member("right", &wrong.url));
        let failed = load_member_snapshot(jf.clone(), request.clone()).await;
        assert!(failed.ping.is_err());
        assert!(failed.is_admin.is_none());
        request.remote_url = Some(right.url.clone());
        let verified = load_member_snapshot(jf, request).await;
        assert!(verified.views_err.is_none());
        assert_eq!(verified.loaded_url, right.url);
        assert_eq!(verified.is_admin, Some(false));
        assert!(
            wrong
                .seen
                .lock()
                .unwrap()
                .iter()
                .all(|p| p.starts_with("/System/Info/Public"))
        );
        assert!(wrong.foreign_tokens.lock().unwrap().is_empty());
        assert!(right.foreign_tokens.lock().unwrap().is_empty());
        wrong.task.abort();
        right.task.abort();
    }

    #[tokio::test]
    async fn mismatched_profile_stops_before_any_library_call() {
        let a = mock_server("a", true, vec![]).await;
        let mut req = target(&member("a", &a.url));
        req.session.user_id = "another-user".into();
        let result = load_member_snapshot(Arc::new(JellyfinService::new()), req).await;
        assert!(result.auth_unauthorized);
        assert!(result.is_admin.is_none());
        assert!(result.views.is_empty() && result.movies.is_empty());
        assert_eq!(a.seen.lock().unwrap().len(), 2);
        a.task.abort();
    }

    #[tokio::test]
    async fn known_series_fetches_seasons_alongside_details_for_the_right_profile() {
        let series = serde_json::json!({
            "Id": "parallel-series", "Name": "Show", "Type": "Series"
        });
        let server = mock_server("a", false, vec![series.clone()]).await;
        let a = member("a", &server.url);
        let mut card = crate::backend::normalizer::normalize_jellyfin_item(&series, &server.url);
        federation::tag_item(&mut card, &a.0);
        let pool = PoolView {
            members: vec![a],
            primary_offline: false,
        };
        let jf = JellyfinService::new();
        let (_, seasons, selected, _) = tokio::time::timeout(
            Duration::from_secs(5),
            pool.fetch_details_bundle(&jf, &card, None),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(seasons.len(), 1);
        assert_eq!(seasons[0].series_id, "parallel-series");
        assert_eq!(seasons[0].origin_user_id.as_deref(), Some("u-a"));
        assert_eq!(selected, Some(seasons[0].key()));
        assert!(server.foreign_tokens.lock().unwrap().is_empty());
        server.task.abort();
    }

    fn collision_fixture() -> (PoolView, MediaItem) {
        let a = member("a", "https://a.example.test");
        let b = member("b", "https://b.example.test");
        let mut copies = Vec::new();
        for ((tag, sess), height, progress) in [(&a, 2160, 3600), (&b, 1080, 0)] {
            let mut copy = crate::backend::normalizer::normalize_jellyfin_item(
                &movie_json("shared", "Heat", "949", height),
                &sess.server_url,
            );
            federation::tag_item(&mut copy, tag);
            copy.playback_position_seconds = Some(progress);
            copy.is_played = Some(progress > 0);
            copies.push(copy);
        }
        (
            PoolView {
                primary_offline: false,
                members: vec![a, b],
            },
            federation::merge_group(copies, MergeBase::First),
        )
    }

    #[test]
    fn colliding_ids_keep_the_selected_version_progress_and_account() {
        let (pool, mut item) = collision_fixture();
        let sources = item.media_sources.as_ref().unwrap();
        let (a, b) = (sources[0].key(), sources[1].key());
        assert_eq!(a.source_id, b.source_id);
        assert_eq!(a.item_id, b.item_id);
        assert_ne!(a, b);
        let (played, sess) = pool.playback_target(&item, Some(&b)).unwrap();
        assert_eq!(sess.user_id, "u-b");
        assert_eq!(played.playback_position_seconds, Some(0));
        assert_eq!(played.is_played, Some(false));
        assert_eq!(played.media_sources.unwrap().len(), 1);
        item.update_copy("srv-b", "shared", |s| s.progress = Some(52));
        assert_eq!(
            pool.playback_target(&item, Some(&a))
                .unwrap()
                .0
                .playback_position_seconds,
            Some(3600)
        );
        assert_eq!(
            pool.playback_target(&item, Some(&b))
                .unwrap()
                .0
                .playback_position_seconds,
            Some(52)
        );
        let writes = pool.write_targets(&item, "srv-b", "shared", false, false);
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].2.as_ref().unwrap().user_id, "u-b");
    }

    #[test]
    fn relinking_another_user_rejects_previous_profiles_sources_and_writes() {
        let (mut pool, item) = collision_fixture();
        let old = item.media_sources.as_ref().unwrap()[1].key();
        pool.members[1].1.user_id = "guest".into();
        assert!(pool.playback_target(&item, Some(&old)).is_none());
        let writes = pool.write_targets(&item, "srv-b", "shared", false, false);
        assert!(writes[0].2.is_none());
    }

    #[test]
    fn offline_primary_allows_default_fallback_but_never_redirects_explicit_actions() {
        let (mut pool, item) = collision_fixture();
        let a = item.media_sources.as_ref().unwrap()[0].key();
        pool.members.remove(0);
        pool.primary_offline = true;
        assert!(pool.get(None).is_none() && pool.get(Some("srv-a")).is_none());
        assert_eq!(pool.playback_target(&item, None).unwrap().1.user_id, "u-b");
        assert!(pool.playback_target(&item, Some(&a)).is_none());
        let writes = pool.write_targets(&item, "srv-b", "shared", true, false);
        assert_eq!(writes.len(), 2);
        assert!(writes[0].2.is_none());
        assert_eq!(writes[1].2.as_ref().unwrap().user_id, "u-b");
    }

    #[tokio::test]
    async fn two_servers_load_merge_and_route_each_request_to_its_own_server() {
        let a = mock_server(
            "a",
            true,
            vec![
                movie_json("a-arrival", "Arrival", "329865", 1080),
                movie_json("a-heat", "Heat", "949", 1080),
            ],
        )
        .await;
        let b = mock_server(
            "b",
            false,
            vec![
                movie_json("b-arrival", "Arrival", "329865", 2160),
                // Same title and year, different film: must stay separate.
                movie_json("b-heat", "Heat", "11111", 720),
            ],
        )
        .await;
        // Offline: a port that was bound and released.
        let offline_url = {
            let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
            format!("http://{}", l.local_addr().unwrap())
        };

        let jf = Arc::new(JellyfinService::new());
        let (ma, mb, mc) = (
            member("a", &a.url),
            member("b", &b.url),
            member("c", &offline_url),
        );
        let snaps =
            join_all([&ma, &mb, &mc].map(|m| load_member_snapshot(jf.clone(), target(m)))).await;
        let (sa, sb, sc) = (&snaps[0], &snaps[1], &snaps[2]);

        // Each server loaded with its own sign-in and is labelled with where it came from.
        assert!(sa.views_err.is_none() && sb.views_err.is_none());
        assert_eq!(sa.is_admin, Some(true));
        assert_eq!(sb.is_admin, Some(false));
        assert_eq!(sa.views[0].origin_server_id.as_deref(), Some("srv-a"));
        assert!(
            sb.movies
                .iter()
                .all(|m| m.origin_server_id.as_deref() == Some("srv-b"))
        );
        // The offline server fails on its own.
        assert!(sc.views_err.is_some() && sc.ping.is_err() && sc.movies.is_empty());

        // One server: lists pass through untouched.
        let single = combine(vec![sa.movies.clone()], federation::merge_catalog);
        assert_eq!(single.len(), 2);
        assert!(single.iter().all(|m| m.merged_origins.is_empty()));

        // Two servers: Arrival (same TMDb id) shows once with both files, the 4K first; the
        // two different films called Heat stay apart.
        let merged = federation::merge_catalog(vec![
            sa.movies.clone(),
            sb.movies.clone(),
            sc.movies.clone(),
        ]);
        assert_eq!(merged.len(), 3);
        let arrival = merged.iter().find(|m| m.title == "Arrival").unwrap();
        assert_eq!(arrival.server_count(), 2);
        assert!(arrival.has_id("a-arrival") && arrival.has_id("b-arrival"));
        let srcs = arrival.media_sources.as_ref().unwrap();
        assert_eq!(srcs.len(), 2);
        assert_eq!(srcs[0].origin_server_id.as_deref(), Some("srv-b"));
        assert_eq!(srcs[0].origin_item_id.as_deref(), Some("b-arrival"));
        assert_eq!(merged.iter().filter(|m| m.title == "Heat").count(), 2);

        // A details page asks every server for its own copy, by its own id.
        let pool = PoolView {
            primary_offline: false,
            members: vec![ma.clone(), mb.clone()],
        };
        let (details, seasons, _, _) = pool.fetch_details_bundle(&jf, arrival, None).await.unwrap();
        assert!(seasons.is_empty());
        assert_eq!(details.media_sources.as_ref().map(Vec::len), Some(2));
        assert!(
            a.seen
                .lock()
                .unwrap()
                .iter()
                .any(|p| p.starts_with("/Users/u-a/Items/a-arrival"))
        );
        assert!(
            b.seen
                .lock()
                .unwrap()
                .iter()
                .any(|p| p.starts_with("/Users/u-b/Items/b-arrival"))
        );
        assert!(
            !a.seen
                .lock()
                .unwrap()
                .iter()
                .any(|p| p.contains("b-arrival"))
        );
        assert!(
            !b.seen
                .lock()
                .unwrap()
                .iter()
                .any(|p| p.contains("a-arrival"))
        );

        // With one of its servers offline the title still opens from the other.
        let pool_with_offline = PoolView {
            primary_offline: false,
            members: vec![ma.clone(), mc.clone()],
        };
        let mut half = arrival.clone();
        half.merged_origins[1].server_id = "srv-c".into();
        let (d2, _, _, _) = pool_with_offline
            .fetch_details_bundle(&jf, &half, None)
            .await
            .unwrap();
        assert_eq!(d2.origin_server_id.as_deref(), Some("srv-a"));

        // Playing the 4K version goes to server B, with B's id, B's token and only B's files.
        let (played, sess) = pool.playback_target(arrival, Some(&srcs[0].key())).unwrap();
        assert_eq!(
            (played.id.as_str(), sess.token.as_str()),
            ("b-arrival", "tok-b")
        );
        assert!(
            played
                .media_sources
                .as_ref()
                .unwrap()
                .iter()
                .all(|s| s.origin_server_id.as_deref() == Some("srv-b"))
        );
        let stream = crate::backend::normalizer::build_stream_url_with_options(
            &sess.server_url,
            &played.id,
            Some(&srcs[0].id),
            false,
        );
        assert!(
            stream.starts_with(&b.url) && stream.contains("b-arrival"),
            "{stream}"
        );
        let subtitle = crate::backend::normalizer::build_subtitle_stream_url(
            &sess.server_url,
            &played.id,
            Some(&srcs[0].id),
            2,
            "srt",
        )
        .unwrap();
        assert!(subtitle.starts_with(&b.url));
        assert!(subtitle.contains("/Videos/b-arrival/src-b-arrival/Subtitles/2/"));
        let meta =
            crate::backend::jellyfin::PlaybackReportMeta::new(&played.id, Some(srcs[0].id.clone()));
        jf.report_playback_stopped(&sess.server_url, &meta, 12000000, &sess.token)
            .await
            .unwrap();
        assert!(
            b.seen
                .lock()
                .unwrap()
                .iter()
                .any(|p| p == "/Sessions/Playing/Stopped")
        );
        assert!(
            !a.seen
                .lock()
                .unwrap()
                .iter()
                .any(|p| p == "/Sessions/Playing/Stopped")
        );
        // The 1080p version goes to server A.
        let (played_a, sess_a) = pool.playback_target(arrival, Some(&srcs[1].key())).unwrap();
        assert_eq!(
            (played_a.id.as_str(), sess_a.token.as_str()),
            ("a-arrival", "tok-a")
        );

        // Finishing it on B marks A's copy watched, on A, with A's id and token, and B is not
        // written to again.
        let mirror = pool.mirror_targets(arrival, Some("srv-b"), Some("b-arrival"), true);
        assert_eq!(mirror.len(), 1);
        for (s, id) in mirror {
            jf.mark_played(&s.server_url, &s.user_id, &id, &s.token)
                .await
                .unwrap();
        }
        assert!(
            a.seen
                .lock()
                .unwrap()
                .iter()
                .any(|p| p == "/Users/u-a/PlayedItems/a-arrival")
        );
        assert!(
            !b.seen
                .lock()
                .unwrap()
                .iter()
                .any(|p| p.contains("PlayedItems"))
        );
        // A one-server pool never mirrors a copy onto another server, but does mirror to a
        // second distinct item on the same server.
        let only_a = PoolView {
            primary_offline: false,
            members: vec![ma.clone()],
        };
        assert!(
            only_a
                .mirror_targets(arrival, Some("srv-a"), Some("a-arrival"), false)
                .is_empty()
        );

        let same_srv_merged = federation::merge_catalog(vec![
            vec![
                movie_json("a-1080", "Dune", "438631", 1080),
                movie_json("a-4k", "Dune", "438631", 2160),
            ]
            .into_iter()
            .map(|v| {
                let mut m = crate::backend::normalizer::normalize_jellyfin_item(&v, &a.url);
                federation::tag_item(&mut m, &ma.0);
                m
            })
            .collect(),
        ])
        .remove(0);
        let mut same_srv_merged = same_srv_merged;
        for source in same_srv_merged.media_sources.iter_mut().flatten() {
            source.id = "shared-source".to_string();
        }
        let same_srcs = same_srv_merged.media_sources.as_ref().unwrap();
        let (second_file, _) = only_a
            .playback_target(&same_srv_merged, Some(&same_srcs[1].key()))
            .unwrap();
        assert_eq!(second_file.id, "a-1080");
        let (played_4k, _) = only_a
            .playback_target(&same_srv_merged, Some(&same_srcs[0].key()))
            .unwrap();
        assert_eq!(played_4k.id, "a-4k");
        assert_eq!(played_4k.media_sources.as_ref().map(Vec::len), Some(1));
        let same_mirror = only_a.mirror_targets(&played_4k, Some("srv-a"), Some("a-4k"), false);
        assert_eq!(same_mirror.len(), 1);
        assert_eq!(same_mirror[0].1, "a-1080");

        // Routing by origin: an unknown or missing server id never borrows another's session
        // when there are several.
        assert_eq!(pool.get(Some("srv-b")).unwrap().1.token, "tok-b");
        assert_eq!(pool.get(None).unwrap().1.token, "tok-a");
        assert!(pool.get(Some("srv-zzz")).is_none());

        // No server ever saw another server's token.
        assert!(
            a.foreign_tokens.lock().unwrap().is_empty(),
            "{:?}",
            a.foreign_tokens.lock().unwrap()
        );
        assert!(
            b.foreign_tokens.lock().unwrap().is_empty(),
            "{:?}",
            b.foreign_tokens.lock().unwrap()
        );
        a.task.abort();
        b.task.abort();
    }
}
