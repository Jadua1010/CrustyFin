use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use gpui::{
    AnyElement, App, Bounds, DefiniteLength, Element, ElementId, Entity, Global, GlobalElementId,
    ImageCacheError, InspectorElementId, IntoElement, LayoutId, Length, Pixels, RenderImage,
    Resource, RetainAllImageCache, SharedString, SharedUri, Style, Window, px,
};
use image::{Frame, ImageBuffer, Rgba};
use smallvec::SmallVec;

static CROP_CACHE: LazyLock<Mutex<HashMap<(usize, u32), Arc<RenderImage>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

const MAX_CACHED_COVER_IMAGES: usize = 256;
const MAX_CACHED_CROPPED_IMAGES: usize = 256;

struct SharedCoverCache {
    cache: Entity<RetainAllImageCache>,
    lru: RefCell<CoverImageLru>,
}

#[derive(Default)]
struct CoverImageLru {
    clock: u64,
    entries: HashMap<String, u64>,
}

impl CoverImageLru {
    fn touch(&mut self, uri: &str) -> Option<String> {
        self.clock = self.clock.wrapping_add(1);
        if let Some(last_used) = self.entries.get_mut(uri) {
            *last_used = self.clock;
            return None;
        }

        let evicted = (self.entries.len() >= MAX_CACHED_COVER_IMAGES)
            .then(|| {
                self.entries
                    .iter()
                    .min_by_key(|(_, last_used)| *last_used)
                    .map(|(uri, _)| uri.clone())
            })
            .flatten();
        if let Some(uri) = &evicted {
            self.entries.remove(uri);
        }
        self.entries.insert(uri.to_owned(), self.clock);
        evicted
    }

    fn remove(&mut self, uri: &str) {
        self.entries.remove(uri);
    }
}

impl Global for SharedCoverCache {}

pub(crate) fn load_cached_uri(
    uri: &SharedUri,
    window: &mut Window,
    cx: &mut App,
) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
    if cx.try_global::<SharedCoverCache>().is_none() {
        let e = RetainAllImageCache::new(cx);
        cx.set_global(SharedCoverCache {
            cache: e,
            lru: RefCell::default(),
        });
    }
    let (cache_entity, evicted_uri) = {
        let cache = cx.global::<SharedCoverCache>();
        (
            cache.cache.clone(),
            cache.lru.borrow_mut().touch(uri.as_ref()),
        )
    };
    let res = Resource::Uri(uri.clone());
    cache_entity.update(cx, |cache, cx| {
        if let Some(uri) = evicted_uri {
            cache.remove(&Resource::Uri(SharedUri::from(uri)), window, cx);
        }
        cache.load(&res, window, cx)
    })
}

/// Forget cached results (typically failures) for `uris` so they are fetched again on next paint.
pub fn evict_cover_uris(uris: &[Resource], window: &mut Window, cx: &mut App) {
    if let Some(g) = cx.try_global::<SharedCoverCache>() {
        for resource in uris {
            if let Resource::Uri(uri) = resource {
                g.lru.borrow_mut().remove(uri.as_ref());
            }
        }
        let cache_entity = g.cache.clone();
        cache_entity.update(cx, |cache, cx| {
            for res in uris {
                cache.remove(res, window, cx);
            }
        });
    }
}

fn crop_cover_image(src: &Arc<RenderImage>, target_aspect: f32) -> Arc<RenderImage> {
    let sz = src.size(0);
    let sw = u32::from(sz.width);
    let sh = u32::from(sz.height);
    if sw == 0 || sh == 0 || target_aspect <= 0.01 {
        return src.clone();
    }

    let src_ratio = sw as f32 / sh as f32;
    if (src_ratio - target_aspect).abs() <= 0.015 {
        return src.clone();
    }

    let ratio_bucket = (target_aspect * 1000.0).round() as u32;
    let key = (src.id.0, ratio_bucket);
    {
        let cache = CROP_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(hit) = cache.get(&key) {
            return hit.clone();
        }
    }

    let (crop_x, crop_y, crop_w, crop_h) = if src_ratio > target_aspect {
        let cw = ((sh as f32 * target_aspect).round() as u32).clamp(1, sw);
        let cx = (sw - cw) / 2;
        (cx, 0, cw, sh)
    } else {
        let ch = ((sw as f32 / target_aspect).round() as u32).clamp(1, sh);
        // Slightly bias upper-center for portraits so heads aren't cropped
        let cy = if (target_aspect - 1.0).abs() < 0.08 {
            ((sh - ch) as f32 * 0.22).round() as u32
        } else {
            (sh - ch) / 2
        };
        (0, cy.min(sh - ch), sw, ch)
    };

    let Some(raw) = src.as_bytes(0) else {
        return src.clone();
    };
    let expected_len = (sw as usize) * (sh as usize) * 4;
    if raw.len() < expected_len {
        return src.clone();
    }

    let mut out = vec![0u8; (crop_w as usize) * (crop_h as usize) * 4];
    let src_stride = (sw as usize) * 4;
    let dst_stride = (crop_w as usize) * 4;
    for row in 0..crop_h as usize {
        let src_start = (crop_y as usize + row) * src_stride + (crop_x as usize) * 4;
        let dst_start = row * dst_stride;
        out[dst_start..dst_start + dst_stride]
            .copy_from_slice(&raw[src_start..src_start + dst_stride]);
    }

    let Some(buf) = ImageBuffer::<Rgba<u8>, Vec<u8>>::from_raw(crop_w, crop_h, out) else {
        return src.clone();
    };
    let cropped = Arc::new(RenderImage::new(SmallVec::from_elem(Frame::new(buf), 1)));

    let mut cache = CROP_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if cache.len() >= MAX_CACHED_CROPPED_IMAGES {
        if let Some(oldest) = cache.keys().next().copied() {
            cache.remove(&oldest);
        }
    }
    cache.insert(key, cropped.clone());
    cropped
}

pub struct CoverImage {
    id: ElementId,
    uri: Option<SharedUri>,
    fallback_uri: Option<SharedUri>,
    corner_radius: Pixels,
    grayscale: bool,
    fallback: Option<Box<dyn Fn() -> AnyElement + 'static>>,
}

impl CoverImage {
    pub fn new(id: impl Into<ElementId>, uri: impl Into<SharedUri>) -> Self {
        let u: SharedUri = uri.into();
        let uri_opt = if u.as_ref().is_empty() { None } else { Some(u) };
        Self {
            id: id.into(),
            uri: uri_opt,
            fallback_uri: None,
            corner_radius: px(0.),
            grayscale: false,
            fallback: None,
        }
    }

    pub fn circle(id: impl Into<ElementId>, uri: impl Into<SharedUri>) -> Self {
        Self::new(id, uri).rounded(px(9999.))
    }

    pub fn rounded(mut self, radius: Pixels) -> Self {
        self.corner_radius = radius;
        self
    }

    pub fn with_fallback_uri(mut self, uri: impl Into<SharedUri>) -> Self {
        let u: SharedUri = uri.into();
        if !u.as_ref().is_empty() {
            self.fallback_uri = Some(u);
        }
        self
    }

    pub fn with_fallback(mut self, f: impl Fn() -> AnyElement + 'static) -> Self {
        self.fallback = Some(Box::new(f));
        self
    }
}

impl IntoElement for CoverImage {
    type Element = Self;
    fn into_element(self) -> Self::Element {
        self
    }
}

pub struct CoverLayoutState {
    replacement: Option<AnyElement>,
}

impl Element for CoverImage {
    type RequestLayoutState = CoverLayoutState;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let primary_res = self
            .uri
            .as_ref()
            .and_then(|u| load_cached_uri(u, window, cx));
        let fallback_res = match (&self.uri, &primary_res) {
            (None, _) | (Some(_), Some(Err(_))) => self
                .fallback_uri
                .as_ref()
                .and_then(|u| load_cached_uri(u, window, cx)),
            _ => None,
        };

        let failed = match (&self.uri, &primary_res, &fallback_res) {
            (None, _, Some(Ok(_))) => false,
            (None, _, Some(Err(_))) => true,
            (None, _, None) => self.fallback_uri.is_none(),
            (Some(_), Some(Ok(_)), _) => false,
            (Some(_), _, Some(Ok(_))) => false,
            (Some(_), Some(Err(_)), None) if self.fallback_uri.is_none() => true,
            (Some(_), Some(Err(_)), Some(Err(_))) => true,
            _ => false,
        };

        let mut replacement = None;
        let mut replacement_id = None;
        if failed && let Some(fb) = &self.fallback {
            let mut el = fb();
            replacement_id = Some(el.request_layout(window, cx));
            replacement = Some(el);
        }

        let mut style = Style::default();
        style.size.width = Length::Definite(DefiniteLength::Fraction(1.0));
        style.size.height = Length::Definite(DefiniteLength::Fraction(1.0));
        let layout_id = window.request_layout(style, replacement_id, cx);
        (layout_id, CoverLayoutState { replacement })
    }

    fn prepaint(
        &mut self,
        _global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        layout_state: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(rep) = &mut layout_state.replacement {
            rep.prepaint(window, cx);
        }
    }

    fn paint(
        &mut self,
        _global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout_state: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let data_opt = match self
            .uri
            .as_ref()
            .and_then(|u| load_cached_uri(u, window, cx))
        {
            Some(Ok(data)) => Some(data),
            Some(Err(_)) => self
                .fallback_uri
                .as_ref()
                .and_then(|u| load_cached_uri(u, window, cx))
                .and_then(|r| r.ok()),
            None if self.uri.is_none() => self
                .fallback_uri
                .as_ref()
                .and_then(|u| load_cached_uri(u, window, cx))
                .and_then(|r| r.ok()),
            None => None,
        };

        if let Some(data) = data_opt {
            let bw: f32 = bounds.size.width.into();
            let bh: f32 = bounds.size.height.into();
            if bw > 1.0 && bh > 1.0 {
                let target_aspect = bw / bh;
                let cropped = crop_cover_image(&data, target_aspect);
                let corner_radii =
                    gpui::Corners::all(self.corner_radius).clamp_radii_for_quad_size(bounds.size);
                let _ = window.paint_image(bounds, corner_radii, cropped, 0, self.grayscale);
            }
        } else if let Some(rep) = &mut layout_state.replacement {
            rep.paint(window, cx);
        }
    }
}

pub fn cover_img(id: impl Into<SharedString>, uri: impl Into<SharedUri>) -> CoverImage {
    CoverImage::new(ElementId::Name(id.into()), uri)
}

pub fn circle_avatar_img(id: impl Into<SharedString>, uri: impl Into<SharedUri>) -> CoverImage {
    CoverImage::circle(ElementId::Name(id.into()), uri)
}

#[cfg(test)]
mod tests {
    use super::{CoverImageLru, MAX_CACHED_COVER_IMAGES};

    #[test]
    fn cover_cache_evicts_the_least_recently_used_uri() {
        let mut lru = CoverImageLru::default();
        for i in 0..MAX_CACHED_COVER_IMAGES {
            assert!(lru.touch(&format!("cover-{i}")).is_none());
        }

        assert!(lru.touch("cover-0").is_none());
        assert_eq!(lru.touch("cover-new").as_deref(), Some("cover-1"));
        assert_eq!(lru.entries.len(), MAX_CACHED_COVER_IMAGES);
    }
}
