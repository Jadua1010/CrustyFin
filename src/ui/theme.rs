#![allow(dead_code)]

use crate::i18n::{tr, trf};
use chrono::{DateTime, Local};
use gpui::{BoxShadow, Div, Hsla, Pixels, RenderImage, Styled, div, point, px, rgb, rgba};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, LazyLock, Mutex, RwLock};

use crate::backend::models::{
    ColorSchemeMode, ThemePreferences, ThemePresetDef, built_in_theme_presets,
};

#[derive(Debug, Clone, Copy)]
pub struct ResolvedTheme {
    pub is_light: bool,
    pub contrast_pct: u8,
    pub glass_opacity_pct: u8,
    pub interface_font: &'static str,

    pub canvas: Hsla,
    pub surface: Hsla,
    pub surface_recessed: Hsla,
    pub surface_alt: Hsla,
    pub search_input_bg: Hsla,
    pub footer_hint_bg: Hsla,
    pub details_card_bg: Hsla,
    pub cast_card_bg: Hsla,
    pub nav_pill_bg: Hsla,
    pub nav_header_bg: Hsla,
    pub nav_scrolled: Hsla,
    pub popover_bg: Hsla,
    pub overlay_backdrop: Hsla,
    pub overlay_heavy: Hsla,
    pub card_placeholder: Hsla,
    pub badge_surface: Hsla,

    pub text_primary: Hsla,
    pub text_secondary: Hsla,
    pub text_muted: Hsla,
    pub text_subtle: Hsla,
    pub text_faint: Hsla,

    pub border_subtle: Hsla,
    pub border_faint: Hsla,
    pub border_medium: Hsla,
    pub border_strong: Hsla,

    pub pill_surface: Hsla,
    pub pill_hover: Hsla,
    pub input_selection: Hsla,

    pub accent: Hsla,
    pub accent_hover: Hsla,
    pub on_accent: Hsla,
    pub hover_glow: Hsla,
    pub accent_tint: Hsla,
    pub accent_border: Hsla,

    pub emerald: Hsla,
    pub emerald_light: Hsla,
    pub emerald_tint: Hsla,
    pub emerald_border: Hsla,
    pub red: Hsla,
    pub red_light: Hsla,
    pub red_tint: Hsla,
    pub red_border: Hsla,
    pub amber: Hsla,
    pub amber_light: Hsla,
    pub amber_tint: Hsla,
    pub amber_border: Hsla,
    pub blue_light: Hsla,
    pub blue_tint: Hsla,
    pub blue_border: Hsla,
    pub rose: Hsla,
    pub rose_tint: Hsla,
    pub rose_border: Hsla,
}

fn mix_rgb_u32(a: u32, b: u32, t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    let ar = ((a >> 16) & 0xFF) as f32;
    let ag = ((a >> 8) & 0xFF) as f32;
    let ab = (a & 0xFF) as f32;
    let br = ((b >> 16) & 0xFF) as f32;
    let bg = ((b >> 8) & 0xFF) as f32;
    let bb = (b & 0xFF) as f32;
    let rr = (ar + (br - ar) * t).round().clamp(0.0, 255.0) as u32;
    let rg = (ag + (bg - ag) * t).round().clamp(0.0, 255.0) as u32;
    let rb = (ab + (bb - ab) * t).round().clamp(0.0, 255.0) as u32;
    (rr << 16) | (rg << 8) | rb
}

fn rgb_with_alpha(hex: u32, alpha: f32) -> Hsla {
    let mut c: Hsla = rgb(hex).into();
    c.a = alpha.clamp(0.0, 1.0);
    c
}

fn relative_luminance_u32(hex: u32) -> f32 {
    let r = ((hex >> 16) & 0xFF) as f32 / 255.0;
    let g = ((hex >> 8) & 0xFF) as f32 / 255.0;
    let b = (hex & 0xFF) as f32 / 255.0;
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

pub fn scale_glass_alpha(base_at_default_85: f32, glass_pct: u8) -> f32 {
    let g = (glass_pct as f32 / 100.0).clamp(0.35, 1.0);
    if (g - 0.85).abs() <= 0.002 {
        return base_at_default_85.clamp(0.0, 1.0);
    }
    if g < 0.85 {
        let u = ((g - 0.35) / 0.50).clamp(0.0, 1.0);
        let floor_a = (base_at_default_85 * 0.42).max(0.14);
        (floor_a + (base_at_default_85 - floor_a) * u).clamp(0.0, 1.0)
    } else {
        let u = ((g - 0.85) / 0.15).clamp(0.0, 1.0);
        (base_at_default_85 + (1.0 - base_at_default_85) * u).clamp(0.0, 1.0)
    }
}

fn resolve_preset_colors(prefs: &ThemePreferences, is_light: bool) -> (u32, u32, u32, u32, bool) {
    if let Some(custom) = prefs.custom_themes.iter().find(|c| c.id == prefs.theme_id) {
        let t = (custom.tint_strength as f32 / 100.0).clamp(0.0, 0.60);
        if is_light {
            let lt = (t * 0.60).clamp(0.0, 0.35);
            let canvas = mix_rgb_u32(0xF4F4F6, custom.tint_rgb, lt);
            let surface = mix_rgb_u32(0xFFFFFF, custom.tint_rgb, lt * 0.45);
            let recessed = mix_rgb_u32(0xECECEF, custom.tint_rgb, lt * 0.85);
            return (canvas, surface, recessed, custom.accent_rgb, false);
        } else {
            let canvas = mix_rgb_u32(0x0D0D0F, custom.tint_rgb, t * 0.85);
            let surface = mix_rgb_u32(0x17171A, custom.tint_rgb, t);
            let recessed = mix_rgb_u32(0x121215, custom.tint_rgb, t * 0.90);
            return (canvas, surface, recessed, custom.accent_rgb, false);
        }
    }

    let preset: &ThemePresetDef = built_in_theme_presets()
        .iter()
        .find(|p| p.id == prefs.theme_id)
        .unwrap_or(&built_in_theme_presets()[0]);

    if is_light {
        (
            preset.light_canvas_rgb,
            preset.light_surface_rgb,
            preset.light_recessed_rgb,
            preset.light_accent_rgb,
            preset.is_monochrome_default,
        )
    } else {
        (
            preset.dark_canvas_rgb,
            preset.dark_surface_rgb,
            preset.dark_recessed_rgb,
            preset.dark_accent_rgb,
            preset.is_monochrome_default,
        )
    }
}

impl ResolvedTheme {
    pub fn default_dark() -> Self {
        Self::from_prefs(&ThemePreferences::default(), false)
    }

    pub fn from_prefs(prefs: &ThemePreferences, system_is_light: bool) -> Self {
        let norm = prefs.normalized();
        let is_light = match norm.color_scheme {
            ColorSchemeMode::System => system_is_light,
            ColorSchemeMode::Light => true,
            ColorSchemeMode::Dark => false,
        };
        let (canvas_hex, surface_hex, recessed_hex, accent_hex, is_mono_default) =
            resolve_preset_colors(&norm, is_light);

        let contrast_f = (norm.contrast_pct as f32 / 100.0).clamp(0.50, 1.25);
        let glass_pct = norm.glass_opacity_pct;

        let exact_default_dark = !is_light
            && is_mono_default
            && norm.contrast_pct == 100
            && norm.glass_opacity_pct == 85;

        if exact_default_dark {
            return Self {
                is_light: false,
                contrast_pct: 100,
                glass_opacity_pct: 85,
                interface_font: norm.interface_font.font_family(),
                canvas: rgb(0x0D0D0F).into(),
                surface: rgb(0x17171A).into(),
                surface_recessed: rgb(0x121215).into(),
                surface_alt: rgb(0x141417).into(),
                search_input_bg: rgb(0x121214).into(),
                footer_hint_bg: rgb(0x101012).into(),
                details_card_bg: rgba(0x141416D9).into(),
                cast_card_bg: rgb(0x141417).into(),
                nav_pill_bg: rgba(0x0F0F13CC).into(),
                nav_header_bg: rgba(0x0D0D0F66).into(),
                nav_scrolled: rgba(0x0D0D0FEC).into(),
                popover_bg: rgb_with_alpha(0x16161B, 0.96),
                overlay_backdrop: rgba(0x000000DB).into(),
                overlay_heavy: rgba(0x000000E6).into(),
                card_placeholder: rgb(0x18181D).into(),
                badge_surface: rgb(0x1E2028).into(),

                text_primary: rgb(0xFFFFFF).into(),
                text_secondary: rgba(0xFFFFFFBD).into(),
                text_muted: rgba(0xFFFFFF85).into(),
                text_subtle: rgba(0xFFFFFF5C).into(),
                text_faint: rgba(0xFFFFFF38).into(),

                border_subtle: rgba(0xFFFFFF1A).into(),
                border_faint: rgba(0xFFFFFF12).into(),
                border_medium: rgba(0xFFFFFF29).into(),
                border_strong: rgba(0xFFFFFF40).into(),

                pill_surface: rgba(0xFFFFFF0D).into(),
                pill_hover: rgba(0xFFFFFF1A).into(),
                input_selection: rgba(0xFFFFFF38).into(),

                accent: rgb(0xFFFFFF).into(),
                accent_hover: rgb(0xF6F6FB).into(),
                on_accent: rgb(0x000000).into(),
                hover_glow: rgb(0xFFFFFF).into(),
                accent_tint: rgba(0xFFFFFF1A).into(),
                accent_border: rgba(0xFFFFFF40).into(),

                emerald: rgb(0x10B981).into(),
                emerald_light: rgb(0x34D399).into(),
                emerald_tint: rgba(0x10B9811F).into(),
                emerald_border: rgba(0x10B9814D).into(),
                red: rgb(0xEF4444).into(),
                red_light: rgb(0xF87171).into(),
                red_tint: rgba(0xEF44441F).into(),
                red_border: rgba(0xEF44444D).into(),
                amber: rgb(0xF59E0B).into(),
                amber_light: rgb(0xFBBF24).into(),
                amber_tint: rgba(0xF59E0B1F).into(),
                amber_border: rgba(0xF59E0B4D).into(),
                blue_light: rgb(0x60A5FA).into(),
                blue_tint: rgba(0x3B82F61F).into(),
                blue_border: rgba(0x3B82F64D).into(),
                rose: rgb(0xF43F5E).into(),
                rose_tint: rgba(0xF43F5E24).into(),
                rose_border: rgba(0xF43F5E59).into(),
            };
        }

        let ink_rgb: u32 = if is_light { 0x111216 } else { 0xFFFFFF };
        let scale_a = |base: f32, max_a: f32| -> f32 { (base * contrast_f).clamp(0.03, max_a) };

        let (surface_alt_hex, search_hex, footer_hex, placeholder_hex, popover_hex, badge_hex) =
            if is_light {
                (
                    mix_rgb_u32(surface_hex, recessed_hex, 0.45),
                    mix_rgb_u32(surface_hex, recessed_hex, 0.55),
                    mix_rgb_u32(recessed_hex, canvas_hex, 0.50),
                    mix_rgb_u32(recessed_hex, 0xDCE0E8, 0.35),
                    surface_hex,
                    mix_rgb_u32(recessed_hex, 0xD4D7E0, 0.28),
                )
            } else {
                (
                    mix_rgb_u32(surface_hex, recessed_hex, 0.60),
                    mix_rgb_u32(recessed_hex, canvas_hex, 0.25),
                    mix_rgb_u32(canvas_hex, recessed_hex, 0.40),
                    mix_rgb_u32(surface_hex, 0xFFFFFF, 0.025),
                    mix_rgb_u32(surface_hex, canvas_hex, 0.15),
                    mix_rgb_u32(surface_hex, 0x262936, 0.28),
                )
            };

        let on_accent_hex = if relative_luminance_u32(accent_hex) > 0.52 {
            0x0B0C10
        } else {
            0xFFFFFF
        };
        let accent_hover_hex = if relative_luminance_u32(accent_hex) > 0.52 {
            mix_rgb_u32(accent_hex, 0x000000, 0.08)
        } else {
            mix_rgb_u32(accent_hex, 0xFFFFFF, 0.14)
        };

        let backdrop_a = scale_glass_alpha(if is_light { 0.58 } else { 0.859 }, glass_pct);
        let heavy_a = scale_glass_alpha(if is_light { 0.72 } else { 0.902 }, glass_pct);
        let details_a = scale_glass_alpha(if is_light { 0.88 } else { 0.85 }, glass_pct);
        let nav_pill_a = scale_glass_alpha(if is_light { 0.84 } else { 0.80 }, glass_pct);
        let nav_hdr_a = scale_glass_alpha(if is_light { 0.72 } else { 0.40 }, glass_pct);
        let nav_scroll_a = scale_glass_alpha(if is_light { 0.90 } else { 0.925 }, glass_pct);
        let pop_a = scale_glass_alpha(0.96, glass_pct);

        let (text_sec_a, text_mut_a, text_sub_a, text_fnt_a) = if is_light {
            (0.80, 0.62, 0.46, 0.28)
        } else {
            (0.741, 0.522, 0.361, 0.220)
        };
        let (b_faint_a, b_subtle_a, b_med_a, b_strong_a, pill_s_a, pill_h_a) = if is_light {
            (0.08, 0.12, 0.19, 0.30, 0.055, 0.105)
        } else {
            (0.071, 0.102, 0.161, 0.251, 0.051, 0.102)
        };

        let (em_light, red_l, amb_l, blue_l) = if is_light {
            (0x059669, 0xDC2626, 0xB45309, 0x2563EB)
        } else {
            (0x34D399, 0xF87171, 0xFBBF24, 0x60A5FA)
        };

        Self {
            is_light,
            contrast_pct: norm.contrast_pct,
            glass_opacity_pct: glass_pct,
            interface_font: norm.interface_font.font_family(),
            canvas: rgb(canvas_hex).into(),
            surface: rgb(surface_hex).into(),
            surface_recessed: rgb(recessed_hex).into(),
            surface_alt: rgb(surface_alt_hex).into(),
            search_input_bg: rgb(search_hex).into(),
            footer_hint_bg: rgb(footer_hex).into(),
            details_card_bg: rgb_with_alpha(
                if is_light {
                    surface_hex
                } else {
                    surface_alt_hex
                },
                details_a,
            ),
            cast_card_bg: rgb(surface_alt_hex).into(),
            nav_pill_bg: rgb_with_alpha(
                if is_light { surface_hex } else { recessed_hex },
                nav_pill_a,
            ),
            nav_header_bg: rgb_with_alpha(canvas_hex, nav_hdr_a),
            nav_scrolled: rgb_with_alpha(
                if is_light { surface_hex } else { canvas_hex },
                nav_scroll_a,
            ),
            popover_bg: rgb_with_alpha(popover_hex, pop_a),
            overlay_backdrop: rgb_with_alpha(0x06070A, backdrop_a),
            overlay_heavy: rgb_with_alpha(0x06070A, heavy_a),
            card_placeholder: rgb(placeholder_hex).into(),
            badge_surface: rgb(badge_hex).into(),

            text_primary: rgb(ink_rgb).into(),
            text_secondary: rgb_with_alpha(ink_rgb, scale_a(text_sec_a, 0.96)),
            text_muted: rgb_with_alpha(ink_rgb, scale_a(text_mut_a, 0.88)),
            text_subtle: rgb_with_alpha(ink_rgb, scale_a(text_sub_a, 0.72)),
            text_faint: rgb_with_alpha(ink_rgb, scale_a(text_fnt_a, 0.50)),

            border_subtle: rgb_with_alpha(ink_rgb, scale_a(b_subtle_a, 0.34)),
            border_faint: rgb_with_alpha(ink_rgb, scale_a(b_faint_a, 0.24)),
            border_medium: rgb_with_alpha(ink_rgb, scale_a(b_med_a, 0.45)),
            border_strong: rgb_with_alpha(ink_rgb, scale_a(b_strong_a, 0.62)),

            pill_surface: rgb_with_alpha(ink_rgb, scale_a(pill_s_a, 0.16)),
            pill_hover: rgb_with_alpha(ink_rgb, scale_a(pill_h_a, 0.24)),
            input_selection: if is_mono_default {
                rgb_with_alpha(ink_rgb, 0.22)
            } else {
                rgb_with_alpha(accent_hex, 0.32)
            },

            accent: rgb(accent_hex).into(),
            accent_hover: rgb(accent_hover_hex).into(),
            on_accent: rgb(on_accent_hex).into(),
            hover_glow: if is_light && is_mono_default {
                rgb(0x18181D).into()
            } else {
                rgb(accent_hex).into()
            },
            accent_tint: rgb_with_alpha(accent_hex, 0.16),
            accent_border: rgb_with_alpha(accent_hex, 0.42),

            emerald: rgb(0x10B981).into(),
            emerald_light: rgb(em_light).into(),
            emerald_tint: rgba(if is_light { 0x10B98126 } else { 0x10B9811F }).into(),
            emerald_border: rgba(if is_light { 0x05966959 } else { 0x10B9814D }).into(),
            red: rgb(0xEF4444).into(),
            red_light: rgb(red_l).into(),
            red_tint: rgba(if is_light { 0xEF444424 } else { 0xEF44441F }).into(),
            red_border: rgba(if is_light { 0xDC262655 } else { 0xEF44444D }).into(),
            amber: rgb(0xF59E0B).into(),
            amber_light: rgb(amb_l).into(),
            amber_tint: rgba(if is_light { 0xF59E0B24 } else { 0xF59E0B1F }).into(),
            amber_border: rgba(if is_light { 0xB4530955 } else { 0xF59E0B4D }).into(),
            blue_light: rgb(blue_l).into(),
            blue_tint: rgba(if is_light { 0x3B82F624 } else { 0x3B82F61F }).into(),
            blue_border: rgba(if is_light { 0x2563EB55 } else { 0x3B82F64D }).into(),
            rose: rgb(0xF43F5E).into(),
            rose_tint: rgba(if is_light { 0xF43F5E2A } else { 0xF43F5E24 }).into(),
            rose_border: rgba(if is_light { 0xE11D4859 } else { 0xF43F5E59 }).into(),
        }
    }
}

static ACTIVE_THEME: LazyLock<RwLock<ResolvedTheme>> =
    LazyLock::new(|| RwLock::new(ResolvedTheme::default_dark()));

pub fn active_theme() -> ResolvedTheme {
    ACTIVE_THEME
        .read()
        .map(|g| *g)
        .unwrap_or_else(|_| ResolvedTheme::default_dark())
}

pub fn apply_theme_preferences(prefs: &ThemePreferences, system_is_light: bool) -> ResolvedTheme {
    let resolved = ResolvedTheme::from_prefs(prefs, system_is_light);
    if let Ok(mut w) = ACTIVE_THEME.write() {
        *w = resolved;
    }
    resolved
}

pub fn is_light_mode() -> bool {
    active_theme().is_light
}

pub fn interface_font() -> &'static str {
    active_theme().interface_font
}

static ACTIVE_FONT_SCALE_BITS: AtomicU32 = AtomicU32::new(1.0_f32.to_bits());

pub fn set_active_font_scale(factor: f32) {
    let clamped = if factor.is_finite() {
        factor.clamp(0.80, 1.75)
    } else {
        1.0
    };
    ACTIVE_FONT_SCALE_BITS.store(clamped.to_bits(), Ordering::Relaxed);
}

pub fn active_font_scale() -> f32 {
    f32::from_bits(ACTIVE_FONT_SCALE_BITS.load(Ordering::Relaxed))
}

/// Scales a base font pixel size using the independent font-scale preference.
pub fn ft(base_px: f32) -> f32 {
    (base_px * active_font_scale()).round()
}

/// Scales a base line height using the independent font-scale preference.
pub fn flh(base_lh: f32) -> f32 {
    (base_lh * active_font_scale()).round()
}

pub mod colors {
    pub use super::with_alpha;
    use super::*;

    pub fn canvas() -> Hsla {
        active_theme().canvas
    }

    pub fn surface() -> Hsla {
        active_theme().surface
    }

    pub fn modal_wizard() -> Hsla {
        active_theme().surface_recessed
    }

    pub fn modal_dashboard() -> Hsla {
        active_theme().surface
    }

    pub fn modal_dashboard_header() -> Hsla {
        active_theme().surface_recessed
    }

    pub fn modal_edit_images() -> Hsla {
        active_theme().surface
    }

    pub fn modal_media_info() -> Hsla {
        active_theme().surface
    }

    pub fn search_input_bg() -> Hsla {
        active_theme().search_input_bg
    }

    pub fn footer_hint_bg() -> Hsla {
        active_theme().footer_hint_bg
    }

    pub fn details_card_bg() -> Hsla {
        active_theme().details_card_bg
    }

    pub fn cast_card_bg() -> Hsla {
        active_theme().cast_card_bg
    }

    pub fn nav_pill_bg() -> Hsla {
        active_theme().nav_pill_bg
    }

    pub fn nav_header_bg() -> Hsla {
        active_theme().nav_header_bg
    }

    pub fn overlay_backdrop() -> Hsla {
        active_theme().overlay_backdrop
    }

    pub fn overlay_heavy() -> Hsla {
        active_theme().overlay_heavy
    }

    pub fn card_placeholder() -> Hsla {
        active_theme().card_placeholder
    }

    pub fn badge_surface() -> Hsla {
        active_theme().badge_surface
    }

    pub fn white() -> Hsla {
        rgb(0xFFFFFF).into()
    }

    pub fn black() -> Hsla {
        rgb(0x000000).into()
    }

    pub fn accent() -> Hsla {
        active_theme().accent
    }

    pub fn accent_hover() -> Hsla {
        active_theme().accent_hover
    }

    pub fn on_accent() -> Hsla {
        active_theme().on_accent
    }

    pub fn hover_glow() -> Hsla {
        active_theme().hover_glow
    }

    pub fn accent_tint() -> Hsla {
        active_theme().accent_tint
    }

    pub fn accent_border() -> Hsla {
        active_theme().accent_border
    }

    pub fn emerald() -> Hsla {
        active_theme().emerald
    }

    pub fn emerald_light() -> Hsla {
        active_theme().emerald_light
    }

    pub fn cyan() -> Hsla {
        rgb(0x06B6D4).into()
    }

    pub fn cyan_light() -> Hsla {
        rgb(0x22D3EE).into()
    }

    pub fn amber() -> Hsla {
        active_theme().amber
    }

    pub fn amber_light() -> Hsla {
        active_theme().amber_light
    }

    pub fn rose() -> Hsla {
        active_theme().rose
    }

    pub fn red() -> Hsla {
        active_theme().red
    }

    pub fn red_light() -> Hsla {
        active_theme().red_light
    }

    pub fn indigo_pill() -> Hsla {
        rgb(0x5C5BF5).into()
    }

    pub fn cream_badge() -> Hsla {
        rgb(0xEDE4D3).into()
    }

    pub fn blue_light() -> Hsla {
        active_theme().blue_light
    }

    pub fn purple_light() -> Hsla {
        rgb(0xC084FC).into()
    }

    pub fn text_primary() -> Hsla {
        active_theme().text_primary
    }

    pub fn text_secondary() -> Hsla {
        active_theme().text_secondary
    }

    pub fn text_muted() -> Hsla {
        active_theme().text_muted
    }

    pub fn text_subtle() -> Hsla {
        active_theme().text_subtle
    }

    pub fn text_faint() -> Hsla {
        active_theme().text_faint
    }

    pub fn border_subtle() -> Hsla {
        active_theme().border_subtle
    }

    pub fn border_faint() -> Hsla {
        active_theme().border_faint
    }

    pub fn border_medium() -> Hsla {
        active_theme().border_medium
    }

    pub fn border_strong() -> Hsla {
        active_theme().border_strong
    }

    pub fn pill_surface() -> Hsla {
        active_theme().pill_surface
    }

    pub fn pill_hover() -> Hsla {
        active_theme().pill_hover
    }

    pub fn popover_bg() -> Hsla {
        active_theme().popover_bg
    }

    pub fn nav_scrolled() -> Hsla {
        active_theme().nav_scrolled
    }

    pub fn input_selection() -> Hsla {
        active_theme().input_selection
    }

    pub fn ink_alpha(alpha: f32) -> Hsla {
        let t = active_theme();
        with_alpha(t.text_primary, alpha)
    }

    pub fn canvas_alpha(alpha: f32) -> Hsla {
        with_alpha(active_theme().canvas, alpha)
    }

    pub fn media_scrim(alpha: f32) -> Hsla {
        let base = if active_theme().is_light {
            rgb(0x0D0D0F).into()
        } else {
            active_theme().canvas
        };
        with_alpha(base, alpha)
    }

    pub fn emerald_tint() -> Hsla {
        active_theme().emerald_tint
    }

    pub fn emerald_border() -> Hsla {
        active_theme().emerald_border
    }

    pub fn red_tint() -> Hsla {
        active_theme().red_tint
    }

    pub fn red_border() -> Hsla {
        active_theme().red_border
    }

    pub fn amber_tint() -> Hsla {
        active_theme().amber_tint
    }

    pub fn amber_border() -> Hsla {
        active_theme().amber_border
    }

    pub fn blue_tint() -> Hsla {
        active_theme().blue_tint
    }

    pub fn blue_border() -> Hsla {
        active_theme().blue_border
    }

    pub fn rose_tint() -> Hsla {
        active_theme().rose_tint
    }

    pub fn rose_border() -> Hsla {
        active_theme().rose_border
    }
}

pub mod radii {
    use super::*;
    pub fn wizard() -> Pixels {
        px(28.)
    }
    pub fn details_card() -> Pixels {
        px(22.)
    }
    pub fn media_card() -> Pixels {
        px(20.)
    }
    pub fn modal() -> Pixels {
        px(16.)
    }
    pub fn control() -> Pixels {
        px(12.)
    }
    pub fn small() -> Pixels {
        px(8.)
    }
    pub fn pill() -> Pixels {
        px(9999.)
    }
}

pub const FONT_SANS: &str = "Outfit";
pub const FONT_MONO: &str = "JetBrains Mono";

pub fn lerp_f32(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t.clamp(0.0, 1.0)
}

pub fn lerp_hsla(a: Hsla, b: Hsla, t: f32) -> Hsla {
    let t = t.clamp(0.0, 1.0);
    let mut c_a = a;
    let c_b = b;
    c_a.h = lerp_f32(c_a.h, c_b.h, t);
    c_a.s = lerp_f32(c_a.s, c_b.s, t);
    c_a.l = lerp_f32(c_a.l, c_b.l, t);
    c_a.a = lerp_f32(c_a.a, c_b.a, t);
    c_a
}

pub fn with_alpha(mut c: Hsla, a: f32) -> Hsla {
    c.a = a.clamp(0.0, 1.0);
    c
}

/// Blends cleanly from a near-neutral dark color into `target` using `target`'s hue
/// so fade-in transitions never swing through unrelated hues.
pub fn blend_from_neutral(target: Hsla, neutral: Hsla, t: f32) -> Hsla {
    let t = t.clamp(0.0, 1.0);
    if t <= 0.001 {
        return neutral;
    }
    Hsla {
        h: target.h,
        s: lerp_f32(0.0, target.s, t),
        l: lerp_f32(neutral.l, target.l, t),
        a: lerp_f32(neutral.a, target.a, t),
    }
}

#[derive(Debug, Clone, Copy)]
pub struct AmbientPagePalette {
    pub hero_base: Hsla,
    pub page_mid: Hsla,
    pub page_deep: Hsla,
    pub card_bg: Hsla,
    pub card_placeholder: Hsla,
    pub nav_scrolled: Hsla,
    pub is_tinted: bool,
}

impl AmbientPagePalette {
    pub fn neutral() -> Self {
        let th = active_theme();
        Self {
            hero_base: th.canvas,
            page_mid: if th.is_light {
                th.canvas
            } else {
                rgb(0x0B0B0D).into()
            },
            page_deep: th.canvas,
            card_bg: th.details_card_bg,
            card_placeholder: th.card_placeholder,
            nav_scrolled: th.nav_scrolled,
            is_tinted: false,
        }
    }

    /// Adapts an extracted backdrop ambient palette to match the user's current
    /// Dark/Light scheme and glass opacity setting.
    pub fn adapt_to_active_theme(&self) -> Self {
        if !self.is_tinted {
            return Self::neutral();
        }
        let th = active_theme();
        let g = th.glass_opacity_pct;
        if th.is_light {
            let h = self.hero_base.h;
            let s = (self.hero_base.s * 0.55).clamp(0.10, 0.28);
            return Self {
                hero_base: Hsla {
                    h,
                    s,
                    l: 0.91,
                    a: 1.0,
                },
                page_mid: Hsla {
                    h,
                    s: (s * 0.72).clamp(0.06, 0.22),
                    l: 0.945,
                    a: 1.0,
                },
                page_deep: Hsla {
                    h,
                    s: (s * 0.55).clamp(0.05, 0.16),
                    l: 0.965,
                    a: 1.0,
                },
                card_bg: Hsla {
                    h,
                    s: (s * 0.65).clamp(0.06, 0.20),
                    l: 0.985,
                    a: scale_glass_alpha(0.86, g),
                },
                card_placeholder: Hsla {
                    h,
                    s: (s * 0.60).clamp(0.05, 0.18),
                    l: 0.90,
                    a: 1.0,
                },
                nav_scrolled: Hsla {
                    h,
                    s: (s * 0.62).clamp(0.06, 0.20),
                    l: 0.965,
                    a: scale_glass_alpha(0.92, g),
                },
                is_tinted: true,
            };
        }

        Self {
            card_bg: with_alpha(self.card_bg, scale_glass_alpha(0.74, g)),
            nav_scrolled: with_alpha(self.nav_scrolled, scale_glass_alpha(0.93, g)),
            ..*self
        }
    }

    pub fn blend_from_neutral(&self, t: f32) -> Self {
        let base = Self::neutral();
        if !self.is_tinted || t <= 0.001 {
            return base;
        }
        let adapted = self.adapt_to_active_theme();
        if t >= 0.999 {
            return adapted;
        }
        Self {
            hero_base: blend_from_neutral(adapted.hero_base, base.hero_base, t),
            page_mid: blend_from_neutral(adapted.page_mid, base.page_mid, t),
            page_deep: blend_from_neutral(adapted.page_deep, base.page_deep, t),
            card_bg: blend_from_neutral(adapted.card_bg, base.card_bg, t),
            card_placeholder: blend_from_neutral(
                adapted.card_placeholder,
                base.card_placeholder,
                t,
            ),
            nav_scrolled: blend_from_neutral(adapted.nav_scrolled, base.nav_scrolled, t),
            is_tinted: true,
        }
    }

    /// Elevated floating popover / menu background following this page's ambient palette.
    pub fn popover_bg(&self) -> Hsla {
        let th = active_theme();
        if !self.is_tinted {
            return th.popover_bg;
        }
        let adapted = self.adapt_to_active_theme();
        let mut c = lerp_hsla(adapted.hero_base, adapted.card_bg, 0.70);
        if th.is_light {
            c.l = (c.l + 0.015).clamp(0.92, 0.99);
            c.a = scale_glass_alpha(0.96, th.glass_opacity_pct);
        } else {
            c.l = (c.l + 0.024).clamp(0.11, 0.21);
            c.a = scale_glass_alpha(0.96, th.glass_opacity_pct);
        }
        c
    }

    /// Ambient-matched border for floating menus and dropdown panels.
    pub fn popover_border(&self) -> Hsla {
        let th = active_theme();
        if !self.is_tinted {
            return th.border_strong;
        }
        let adapted = self.adapt_to_active_theme();
        let target_ink = if th.is_light {
            rgb(0x111216).into()
        } else {
            colors::white()
        };
        let mut b = lerp_hsla(adapted.card_placeholder, target_ink, 0.20);
        b.a = if th.is_light { 0.26 } else { 0.42 };
        b
    }
}

static AMBIENT_PALETTE_CACHE: LazyLock<Mutex<HashMap<String, AmbientPagePalette>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn get_cached_ambient_palette(uri: &str) -> Option<AmbientPagePalette> {
    AMBIENT_PALETTE_CACHE
        .lock()
        .ok()
        .and_then(|g| g.get(uri).copied())
}

pub fn extract_and_cache_ambient_palette(
    uri: &str,
    image: &Arc<RenderImage>,
) -> AmbientPagePalette {
    if let Some(hit) = get_cached_ambient_palette(uri) {
        return hit;
    }
    let sz = image.size(0);
    let pal = image
        .as_bytes(0)
        .map(|bgra| extract_ambient_palette_from_bgra(bgra, sz.width.0 as u32, sz.height.0 as u32))
        .unwrap_or_else(AmbientPagePalette::neutral);
    if let Ok(mut cache) = AMBIENT_PALETTE_CACHE.lock() {
        if cache.len() >= 192 {
            cache.clear();
        }
        cache.insert(uri.to_string(), pal);
    }
    pal
}

#[inline]
fn rgb_to_hsl(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    let d = max - min;
    if d <= 1e-5 {
        return (0.0, 0.0, l);
    }
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let mut h = if (max - r).abs() < 1e-6 {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if (max - g).abs() < 1e-6 {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h /= 6.0;
    (h.clamp(0.0, 1.0), s.clamp(0.0, 1.0), l.clamp(0.0, 1.0))
}

#[derive(Clone, Copy, Default)]
struct HueBucket {
    weight: f32,
    r_sum: f32,
    g_sum: f32,
    b_sum: f32,
}

/// Extracts a rich, dark cinematic ambient palette from a decoded GPUI BGRA image buffer.
pub fn extract_ambient_palette_from_bgra(
    bgra: &[u8],
    width: u32,
    height: u32,
) -> AmbientPagePalette {
    let w = width as usize;
    let h = height as usize;
    if w == 0 || h == 0 || bgra.len() < w * h * 4 {
        return AmbientPagePalette::neutral();
    }

    const BUCKETS: usize = 24;
    let mut bins = [HueBucket::default(); BUCKETS];
    let mut chromatic_total = 0.0f32;
    let mut total_weight = 0.0f32;

    let step_x = (w / 48).max(1);
    let step_y = (h / 27).max(1);

    for y in (0..h).step_by(step_y) {
        let y_frac = y as f32 / h as f32;
        let row_w = if y_frac > 0.35 { 1.25 } else { 0.95 };
        let row_off = y * w * 4;
        for x in (0..w).step_by(step_x) {
            let idx = row_off + x * 4;
            let a = bgra[idx + 3];
            if a < 128 {
                continue;
            }
            let b = bgra[idx] as f32 / 255.0;
            let g = bgra[idx + 1] as f32 / 255.0;
            let r = bgra[idx + 2] as f32 / 255.0;

            let (hue, sat, lum) = rgb_to_hsl(r, g, b);
            // Ignore pure clipped highlights and near-black shadow floor
            if lum < 0.035 || lum > 0.94 {
                continue;
            }

            let lum_pref = 1.0 - ((lum - 0.36).abs() * 1.15).clamp(0.0, 0.72);
            let sample_w = row_w * lum_pref;
            total_weight += sample_w;

            if sat >= 0.08 {
                let chroma_boost = 0.35 + sat.powf(1.1) * 3.2;
                let cw = sample_w * chroma_boost;
                let bi = ((hue * BUCKETS as f32).floor() as usize).min(BUCKETS - 1);
                bins[bi].weight += cw;
                bins[bi].r_sum += r * cw;
                bins[bi].g_sum += g * cw;
                bins[bi].b_sum += b * cw;
                chromatic_total += cw;
            }
        }
    }

    if total_weight <= 0.001 || chromatic_total < total_weight * 0.14 {
        return AmbientPagePalette::neutral();
    }

    // Score each bucket with neighbor smoothing to avoid 360-deg wrap boundary jitter
    let mut best_i = 0usize;
    let mut best_score = -1.0f32;
    for i in 0..BUCKETS {
        let prev = (i + BUCKETS - 1) % BUCKETS;
        let next = (i + 1) % BUCKETS;
        let smoothed = bins[i].weight + 0.35 * (bins[prev].weight + bins[next].weight);
        if smoothed > best_score {
            best_score = smoothed;
            best_i = i;
        }
    }

    let prev = (best_i + BUCKETS - 1) % BUCKETS;
    let next = (best_i + 1) % BUCKETS;
    let mut w_sum = bins[best_i].weight;
    let mut r_sum = bins[best_i].r_sum;
    let mut g_sum = bins[best_i].g_sum;
    let mut b_sum = bins[best_i].b_sum;
    for nb in [prev, next] {
        let nw = bins[nb].weight * 0.35;
        if bins[nb].weight > 0.0 {
            w_sum += nw;
            r_sum += bins[nb].r_sum * 0.35;
            g_sum += bins[nb].g_sum * 0.35;
            b_sum += bins[nb].b_sum * 0.35;
        }
    }

    if w_sum <= 1e-5 {
        return AmbientPagePalette::neutral();
    }

    let (h_dom, s_dom, _) = rgb_to_hsl(
        (r_sum / w_sum).clamp(0.0, 1.0),
        (g_sum / w_sum).clamp(0.0, 1.0),
        (b_sum / w_sum).clamp(0.0, 1.0),
    );
    if s_dom < 0.06 {
        return AmbientPagePalette::neutral();
    }

    // Rich dark moody theater tones matching reference screenshots (never neon, high contrast for white text)
    let s_ambient = (s_dom * 0.78).clamp(0.20, 0.58);
    // Cool hues (blue/violet ~ 0.55..0.80) stay perceptually darker at same L than warm yellow/green
    let cool_boost = if (0.55..=0.80).contains(&h_dom) {
        0.022
    } else if (0.14..=0.42).contains(&h_dom) {
        -0.004
    } else {
        0.008
    };
    let hero_l = (0.095 + cool_boost + (s_ambient - 0.25).max(0.0) * 0.032).clamp(0.085, 0.132);
    let mid_l = (hero_l * 0.76).clamp(0.060, 0.098);
    let deep_l = (hero_l * 0.52).clamp(0.042, 0.068);

    AmbientPagePalette {
        hero_base: Hsla {
            h: h_dom,
            s: s_ambient,
            l: hero_l,
            a: 1.0,
        },
        page_mid: Hsla {
            h: h_dom,
            s: (s_ambient * 0.88).clamp(0.14, 0.52),
            l: mid_l,
            a: 1.0,
        },
        page_deep: Hsla {
            h: h_dom,
            s: (s_ambient * 0.74).clamp(0.10, 0.44),
            l: deep_l,
            a: 1.0,
        },
        card_bg: Hsla {
            h: h_dom,
            s: (s_ambient * 0.62).clamp(0.10, 0.38),
            l: (hero_l + 0.046).clamp(0.11, 0.18),
            a: 0.74,
        },
        card_placeholder: Hsla {
            h: h_dom,
            s: (s_ambient * 0.56).clamp(0.08, 0.34),
            l: (hero_l + 0.056).clamp(0.12, 0.19),
            a: 1.0,
        },
        nav_scrolled: Hsla {
            h: h_dom,
            s: (s_ambient * 0.90).clamp(0.15, 0.52),
            l: (hero_l * 0.90).clamp(0.068, 0.115),
            a: 0.93,
        },
        is_tinted: true,
    }
}

/// Builds a layered outer luminous glow shadow scaled smoothly by `t` (`0.0..=1.0`).
pub fn hover_glow(color: Hsla, t: f32, intensity: f32) -> Vec<BoxShadow> {
    let t = t.clamp(0.0, 1.0);
    if t <= 0.01 {
        return Vec::new();
    }
    let mut outer = color;
    outer.a = (0.14 * intensity * t).clamp(0.0, 0.45);
    let mut inner = color;
    inner.a = (0.24 * intensity * t).clamp(0.0, 0.55);
    vec![
        BoxShadow {
            color: outer,
            offset: point(px(0.), px(2.0 * t)),
            blur_radius: px(16.0 * t),
            spread_radius: px(1.5 * t),
        },
        BoxShadow {
            color: inner,
            offset: point(px(0.), px(0.)),
            blur_radius: px(6.0 * t),
            spread_radius: px(0.5 * t),
        },
    ]
}

/// Floating background + border + glow layer placed inside a fixed-size `relative()` button
/// so hover expansion never alters layout box bounds or shifts neighboring elements.
pub fn hover_pill_layer(
    hover_t: f32,
    grow_px: f32,
    radius: Pixels,
    bg: Hsla,
    border: Hsla,
    glow_color: Hsla,
    glow_intensity: f32,
) -> Div {
    let grow = lerp_f32(0.0, grow_px, hover_t);
    div()
        .absolute()
        .top(px(-grow))
        .bottom(px(-grow))
        .left(px(-grow))
        .right(px(-grow))
        .rounded(radius)
        .bg(bg)
        .border_1()
        .border_color(border)
        .shadow(hover_glow(glow_color, hover_t, glow_intensity))
}

#[derive(Debug, Clone, Copy)]
pub struct DisplayMetrics {
    pub vw: f32,
    pub vh: f32,
    pub scale: f32,
    pub text_scale: f32,
    pub page_pad_x: f32,
    pub section_gap: f32,
    pub nav_height: f32,
    pub nav_pill_h: f32,
    pub hero_height: f32,
    pub details_hero_height: f32,
    pub cw_card_w: f32,
    pub cw_card_h: f32,
    pub rec_card_w: f32,
    pub rec_card_h: f32,
    /// Home's card size setting as a factor (1.0 = usual size).
    pub home_card_factor: f32,
    pub poster_cols: u16,
    pub poster_card_h: f32,
    pub wide_cols: u16,
    pub wide_card_h: f32,
    pub btn_h: f32,
    pub btn_px: f32,
    pub circle_btn: f32,
    pub section_title_px: f32,
    pub card_title_px: f32,
    pub card_sub_px: f32,
}

impl DisplayMetrics {
    pub fn s(&self, base_px: f32) -> f32 {
        (base_px * self.scale).round()
    }

    pub fn t(&self, base_px: f32) -> f32 {
        (base_px * self.text_scale).round()
    }

    pub fn lh(&self, base_lh: f32) -> f32 {
        (base_lh * self.text_scale).round()
    }

    pub fn compute_for(
        vw: f32,
        vh: f32,
        home_prefs: &crate::backend::models::UserHomePreferences,
    ) -> Self {
        let norm = home_prefs.normalized();
        let scale = norm.ui_scale.factor(vw).clamp(0.80, 1.45);
        let font_scale = norm.font_scale.factor().clamp(0.80, 1.50);
        let text_scale = (scale * font_scale).clamp(0.80, 1.75);
        let home_hero_factor = (norm.home_hero_height_pct as f32) / 100.0;
        let details_hero_factor = (norm.details_hero_height_pct as f32) / 100.0;

        let page_pad_x = (32.0 * scale).clamp(20.0, 56.0);
        let section_gap = (28.0 * scale).round();
        // An app-drawn title bar sits on the top nav's background, so the nav grows by its height.
        let nav_height =
            (68.0 * scale).round() + crate::ui::widgets::window_frame::title_bar_height();
        let nav_pill_h = (34.0 * scale).round();

        // Hero banner fills most of the viewport while keeping the first slider peeking clearly
        let hero_peek = (205.0 * scale).clamp(155.0, 290.0);
        let base_hero_height = (vh - hero_peek).max(460.0);
        let hero_height = (base_hero_height * home_hero_factor).max(290.0).round();

        let details_peek = (172.0 * scale).clamp(135.0, 240.0);
        let base_details_hero = (vh - details_peek).max(480.0);
        let details_hero_height = (base_details_hero * details_hero_factor).max(300.0).round();

        // Continue Watching and poster grids scale proportionally so changing resolution scale
        // visibly adjusts card count, size, typography, and spacing.
        let usable_w = (vw - page_pad_x * 2.0).max(720.0);
        let cw_gap = (18.0 * scale).round();
        let cw_visible = (usable_w / (385.0 * scale)).clamp(2.2, 5.4);
        // Home's rows can be made smaller (more cards on screen) or larger than usual.
        let home_card_factor = norm.home_card_size_pct as f32 / 100.0;
        let cw_card_w = (((usable_w - cw_gap * (cw_visible - 1.0)) / cw_visible)
            .clamp(250.0, 620.0)
            * home_card_factor)
            .max(140.0)
            .round();
        let cw_card_h = (cw_card_w * 9.0 / 16.0).round();

        let target_poster_w = (225.0 * scale).clamp(160.0, 360.0);
        let poster_cols = (usable_w / target_poster_w).floor().clamp(3.0, 8.0) as u16;
        let poster_gap = (18.0 * scale).round();
        let grid_col_w =
            ((usable_w - poster_gap * (poster_cols as f32 - 1.0)) / poster_cols as f32).max(120.0);
        let poster_card_h = (grid_col_w * 1.5).round();

        let rec_visible = (poster_cols as f32 - 0.35).max(2.6);
        let rec_card_w = (((usable_w - poster_gap * (rec_visible.floor())) / rec_visible)
            .clamp(165.0, 390.0)
            * home_card_factor)
            .max(90.0)
            .round();
        let rec_card_h = (rec_card_w * 1.5).round();

        let wide_cols = (usable_w / (345.0 * scale).clamp(240.0, 520.0))
            .floor()
            .clamp(2.0, 6.0) as u16;
        let wide_col_w =
            ((usable_w - poster_gap * (wide_cols as f32 - 1.0)) / wide_cols as f32).max(180.0);
        let wide_card_h = (wide_col_w * (9.0 / 16.0)).round();

        Self {
            vw,
            vh,
            scale,
            text_scale,
            page_pad_x: page_pad_x.round(),
            section_gap,
            nav_height,
            nav_pill_h,
            hero_height,
            details_hero_height,
            cw_card_w,
            cw_card_h,
            rec_card_w,
            rec_card_h,
            home_card_factor,
            poster_cols,
            poster_card_h,
            wide_cols,
            wide_card_h,
            btn_h: (40.0 * scale).round(),
            btn_px: (24.0 * scale).round(),
            circle_btn: (40.0 * scale).round(),
            section_title_px: (20.0 * text_scale).round(),
            card_title_px: (14.0 * text_scale).round(),
            card_sub_px: (11.5 * text_scale).round(),
        }
    }
}

pub fn format_runtime_hm(duration_minutes: i64) -> String {
    if duration_minutes <= 0 {
        return String::new();
    }
    let hours = duration_minutes / 60;
    let mins = duration_minutes % 60;
    if hours > 0 {
        trf("{}h {}m", &[&hours, &mins])
    } else {
        trf("{}m", &[&mins])
    }
}

pub fn format_duration_colon(total_seconds: i64) -> String {
    if total_seconds <= 0 {
        return "0:00".to_string();
    }
    let hours = total_seconds / 3600;
    let mins = (total_seconds % 3600) / 60;
    let secs = total_seconds % 60;
    if hours > 0 {
        format!("{}:{:02}:{:02}", hours, mins, secs)
    } else {
        format!("{}:{:02}", mins, secs)
    }
}

pub fn format_end_time(remaining_seconds: i64) -> String {
    if remaining_seconds <= 0 {
        return String::new();
    }
    let end = Local::now() + chrono::Duration::seconds(remaining_seconds);
    end.format(tr("Ends at %-I:%M %P")).to_string()
}

pub fn format_ticks_hms(ticks: i64) -> String {
    let total_secs = (ticks / 10_000_000).max(0);
    format_duration_colon(total_secs)
}

pub fn format_bytes(bytes: Option<i64>) -> String {
    let Some(b) = bytes else {
        return tr("Unknown").to_string();
    };
    if b <= 0 {
        return "0 B".to_string();
    }
    let gb = b as f64 / (1024.0 * 1024.0 * 1024.0);
    if gb >= 1.0 {
        return trf("{} GB", &[&format!("{gb:.2}")]);
    }
    let mb = b as f64 / (1024.0 * 1024.0);
    if mb >= 1.0 {
        return trf("{} MB", &[&format!("{mb:.1}")]);
    }
    let kb = b as f64 / 1024.0;
    trf("{} KB", &[&format!("{kb:.0}")])
}

pub fn format_kbps(bitrate: Option<i64>) -> String {
    let Some(bps) = bitrate else {
        return "—".to_string();
    };
    if bps <= 0 {
        return "—".to_string();
    }
    let mbps = bps as f64 / 1_000_000.0;
    if mbps >= 1.0 {
        trf("{} Mbps", &[&format!("{mbps:.1}")])
    } else {
        trf("{} kbps", &[&(bps / 1000)])
    }
}

pub fn format_relative_iso(iso: &str) -> String {
    let Ok(dt) = DateTime::parse_from_rfc3339(iso) else {
        return iso.to_string();
    };
    let local: DateTime<Local> = dt.with_timezone(&Local);
    let diff = Local::now().signed_duration_since(local);
    if diff.num_seconds() < 60 {
        tr("Just now").to_string()
    } else if diff.num_minutes() < 60 {
        trf("{}m ago", &[&diff.num_minutes()])
    } else if diff.num_hours() < 24 {
        trf("{}h ago", &[&diff.num_hours()])
    } else if diff.num_days() < 30 {
        trf("{}d ago", &[&diff.num_days()])
    } else {
        local.format("%b %d, %Y").to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metrics_at_scale(vw: f32, vh: f32, ui_scale: UiScaleMode) -> DisplayMetrics {
        let prefs = crate::backend::models::UserHomePreferences {
            ui_scale,
            ..Default::default()
        };
        DisplayMetrics::compute_for(vw, vh, &prefs)
    }
    use crate::backend::models::{CustomThemeSpec, InterfaceFontMode, UiScaleMode};

    #[test]
    fn display_metrics_scales_hero_cards_and_targets_across_presets() {
        let m_compact = metrics_at_scale(1920.0, 1080.0, UiScaleMode::Compact);
        let m_std = metrics_at_scale(1920.0, 1080.0, UiScaleMode::Standard);
        let m_large = metrics_at_scale(1920.0, 1080.0, UiScaleMode::Large);
        let m_xl = metrics_at_scale(1920.0, 1080.0, UiScaleMode::ExtraLarge);
        let desktop_900 = metrics_at_scale(1440.0, 900.0, UiScaleMode::Auto);

        assert!(desktop_900.hero_height > 660.0 && desktop_900.hero_height < 740.0);
        assert!(m_std.rec_card_w >= 210.0);
        assert!(m_std.cw_card_w >= 340.0);

        // Each UI scale step produces a clear monotonic progression across UI metrics
        assert!(m_compact.btn_h < m_std.btn_h);
        assert!(m_std.btn_h < m_large.btn_h);
        assert!(m_large.btn_h < m_xl.btn_h);
        assert!(m_compact.nav_pill_h < m_std.nav_pill_h && m_std.nav_pill_h < m_xl.nav_pill_h);
        assert!(
            m_compact.card_title_px < m_std.card_title_px
                && m_std.card_title_px < m_xl.card_title_px
        );
        assert!(m_compact.cw_card_w < m_std.cw_card_w && m_std.cw_card_w < m_xl.cw_card_w);
        assert!(m_compact.poster_cols > m_xl.poster_cols);
    }

    #[test]
    fn hero_and_details_height_sliders_scale_independently() {
        let mut prefs = crate::backend::models::UserHomePreferences::default();
        let full = DisplayMetrics::compute_for(1920.0, 1080.0, &prefs);

        prefs.home_hero_height_pct = 55;
        let compact_home = DisplayMetrics::compute_for(1920.0, 1080.0, &prefs);
        assert!(compact_home.hero_height < full.hero_height - 300.0);
        assert_eq!(compact_home.details_hero_height, full.details_hero_height);

        prefs.home_hero_height_pct = 100;
        prefs.details_hero_height_pct = 50;
        let compact_details = DisplayMetrics::compute_for(1920.0, 1080.0, &prefs);
        assert_eq!(compact_details.hero_height, full.hero_height);
        assert!(compact_details.details_hero_height < full.details_hero_height - 350.0);
        assert!(compact_details.details_hero_height < 480.0);
    }

    #[test]
    fn home_card_size_changes_only_homes_row_cards() {
        let mut prefs = crate::backend::models::UserHomePreferences::default();
        let usual = DisplayMetrics::compute_for(1440.0, 900.0, &prefs);

        prefs.home_card_size_pct = 60;
        let small = DisplayMetrics::compute_for(1440.0, 900.0, &prefs);
        // About 60% as wide, so well over half as many again fit across the screen.
        assert!(small.rec_card_w <= (usual.rec_card_w * 0.62).round());
        assert!(small.cw_card_w <= (usual.cw_card_w * 0.62).round());
        assert_eq!(small.rec_card_h, (small.rec_card_w * 1.5).round());
        assert_eq!(small.cw_card_h, (small.cw_card_w * 9.0 / 16.0).round());
        // Library grids, the hero and type keep their size.
        assert_eq!(small.poster_cols, usual.poster_cols);
        assert_eq!(small.poster_card_h, usual.poster_card_h);
        assert_eq!(small.hero_height, usual.hero_height);
        assert_eq!(small.card_title_px, usual.card_title_px);

        prefs.home_card_size_pct = 130;
        let big = DisplayMetrics::compute_for(1440.0, 900.0, &prefs);
        assert!(big.rec_card_w > usual.rec_card_w && big.cw_card_w > usual.cw_card_w);

        prefs.home_card_size_pct = 50;
        let tiny = DisplayMetrics::compute_for(800.0, 600.0, &prefs);
        assert!(tiny.rec_card_w >= 90.0 && tiny.cw_card_w >= 140.0);
    }

    #[test]
    fn font_scale_scales_typography_without_changing_layout_dimensions() {
        let base_prefs = crate::backend::models::UserHomePreferences::default();
        let base = DisplayMetrics::compute_for(1920.0, 1080.0, &base_prefs);

        let mut big_font_prefs = base_prefs.clone();
        big_font_prefs.font_scale = crate::backend::models::FontScaleMode::Large;
        let big = DisplayMetrics::compute_for(1920.0, 1080.0, &big_font_prefs);

        assert_eq!(big.cw_card_w, base.cw_card_w);
        assert_eq!(big.poster_cols, base.poster_cols);
        assert_eq!(big.nav_height, base.nav_height);
        assert_eq!(big.hero_height, base.hero_height);
        assert!(big.section_title_px > base.section_title_px);
        assert!(big.card_title_px > base.card_title_px);
        assert!(big.t(14.0) > base.t(14.0));
        assert_eq!(big.s(14.0), base.s(14.0));
    }

    #[test]
    fn hover_glow_scales_smoothly_and_is_empty_at_rest() {
        assert!(hover_glow(colors::white(), 0.0, 1.0).is_empty());
        assert!(hover_glow(colors::white(), 0.005, 1.0).is_empty());

        let mid = hover_glow(colors::white(), 0.5, 1.0);
        let full = hover_glow(colors::white(), 1.0, 1.0);
        assert_eq!(mid.len(), 2);
        assert_eq!(full.len(), 2);
        assert!(f32::from(full[0].blur_radius) > f32::from(mid[0].blur_radius));
        assert!(full[0].color.a > mid[0].color.a);
    }

    #[test]
    fn ambient_palette_extracts_warm_amber_olive_and_neutral() {
        // Warm amber BGRA frame (Griselda style: R=215, G=120, B=24 -> [B, G, R, A])
        let mut amber = vec![0u8; 48 * 27 * 4];
        for px in amber.as_chunks_mut::<4>().0 {
            px.copy_from_slice(&[24, 120, 215, 255]);
        }
        let p_amber = extract_ambient_palette_from_bgra(&amber, 48, 27);
        assert!(p_amber.is_tinted);
        assert!(p_amber.hero_base.h < 0.14); // Orange/amber hue
        assert!(p_amber.page_deep.l < p_amber.hero_base.l);
        assert!(p_amber.hero_base.l <= 0.14);

        // Dark forest olive BGRA frame (MobLand style: R=44, G=56, B=34)
        let mut olive = vec![0u8; 48 * 27 * 4];
        for px in olive.as_chunks_mut::<4>().0 {
            px.copy_from_slice(&[34, 56, 44, 255]);
        }
        let p_olive = extract_ambient_palette_from_bgra(&olive, 48, 27);
        assert!(p_olive.is_tinted);
        assert!(p_olive.hero_base.h > 0.18 && p_olive.hero_base.h < 0.42);
        assert!(p_olive.hero_base.s >= 0.18 && p_olive.hero_base.s <= 0.58);

        // Grayscale / monochrome frame -> neutral fallback
        let mut gray = vec![0u8; 48 * 27 * 4];
        for px in gray.as_chunks_mut::<4>().0 {
            px.copy_from_slice(&[90, 90, 90, 255]);
        }
        let p_gray = extract_ambient_palette_from_bgra(&gray, 48, 27);
        assert!(!p_gray.is_tinted);

        // Blending from neutral stays on target hue without green/purple swing
        let mid = blend_from_neutral(p_amber.hero_base, colors::canvas(), 0.5);
        assert!((mid.h - p_amber.hero_base.h).abs() < 1e-4);

        // Popover background follows page hue and stays slightly lifted & opaque
        let pop_olive = p_olive.popover_bg();
        assert!((pop_olive.h - p_olive.hero_base.h).abs() < 1e-4);
        assert!(pop_olive.l > p_olive.hero_base.l);
        assert!(pop_olive.a >= 0.94);
    }

    #[test]
    fn resolved_theme_default_crustyfin_matches_original_palette_exact() {
        let prefs = ThemePreferences::default().normalized();
        let resolved = ResolvedTheme::from_prefs(&prefs, false);
        assert!(!resolved.is_light);
        assert_eq!(resolved.canvas, Hsla::from(gpui::rgb(0x0D0D0F)));
        assert_eq!(resolved.surface, Hsla::from(gpui::rgb(0x17171A)));
        assert_eq!(resolved.surface_recessed, Hsla::from(gpui::rgb(0x121215)));
        assert_eq!(resolved.accent, Hsla::from(gpui::rgb(0xFFFFFF)));
        assert_eq!(resolved.on_accent, Hsla::from(gpui::rgb(0x000000)));
        assert_eq!(resolved.interface_font, "Outfit");
    }

    #[test]
    fn resolved_theme_handles_system_light_presets_custom_contrast_and_glass() {
        let mut prefs = ThemePreferences {
            color_scheme: ColorSchemeMode::System,
            theme_id: "ocean".to_string(),
            contrast_pct: 120,
            glass_opacity_pct: 50,
            inherit_details_backdrop: false,
            interface_font: InterfaceFontMode::JetBrainsMono,
            custom_themes: vec![CustomThemeSpec {
                id: "custom-rose".to_string(),
                name: "Rose".to_string(),
                accent_rgb: 0xF43F5E,
                tint_rgb: 0x1D1418,
                tint_strength: 40,
            }],
        };

        let light = ResolvedTheme::from_prefs(&prefs, true);
        assert!(light.is_light);
        assert!(light.canvas.l > 0.85);
        assert!(light.text_primary.l < 0.25);
        assert_eq!(light.interface_font, "JetBrains Mono");

        let dark = ResolvedTheme::from_prefs(&prefs, false);
        assert!(!dark.is_light);
        assert!(dark.canvas.l < 0.20);
        assert!(dark.text_primary.l > 0.85);

        prefs.theme_id = "custom-rose".to_string();
        let custom_dark = ResolvedTheme::from_prefs(&prefs, false);
        assert_eq!(custom_dark.accent, Hsla::from(gpui::rgb(0xF43F5E)));

        let low_glass = scale_glass_alpha(0.85, 35);
        let high_glass = scale_glass_alpha(0.85, 100);
        assert!(low_glass < 0.85 && high_glass > 0.85);
    }
}
