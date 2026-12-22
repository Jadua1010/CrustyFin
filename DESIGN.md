# Jadua Media — Native Jellyfin Desktop Player Specification & Design Guidelines

> **Client:** Jadua Media — Native Jellyfin and Seerr Desktop Client
> **Philosophy:** Blistering speed, keyboard/controller-first spatial navigation, zero-copy MPV playback engine, aggressive local caching, and playful neo-minimalist visual precision.  
> **Aesthetic System:** Neo-Minimalist High-Contrast Dark Mode (`#0D0D0F` / `#17171A`) with Lime Chartreuse (`#A3E635`) and Tangerine Orange (`#F97316`) accents.

---

## 1. Visual Vibe & Aesthetic System

### 1.1 Atmosphere & Philosophy
Jadua Media is built for dedicated media playback on desktop. It eliminates web-player lag and bloated Electron interfaces by combining:
- A high-contrast near-black canvas (`#0D0D0F`).
- Card surfaces with dark charcoal backgrounds (`#17171A`) and `24px` (`rounded-3xl`) corner radii.
- Crisp `1px` translucent borders (`border border-white/10`).
- Tactile, GPU-accelerated micro-interactions (`hover:scale-[1.01]`).

### 1.2 Color Calibration for Jellyfin Playback

| Token | Hex / Value | Semantic Role in Jellyfin Player |
|---|---|---|
| `--color-canvas` | `#0D0D0F` | Deep dark void base canvas (pure near-black, zero OLED smearing) |
| `--color-surface` | `#17171A` | Charcoal card surfaces, modals, player OSD panels (`rounded-3xl` / 24px) |
| `--color-surface-hover` | `#222226` | Card hover & active focused elevated surface |
| `--color-border-subtle` | `rgba(255, 255, 255, 0.10)` | Crisp `border border-white/10` card outlines and divider rules |
| `--color-accent-lime` | `#A3E635` / `#BEF264` | **"Direct Stream / Watched"** — Direct play indicator, watched checkmark badge, volume/progress seekbar fill |
| `--color-accent-orange`| `#F97316` / `#FB923C` | **"In-Progress / Resume"** — Time left badge (`14m left`), resume prompt, favorites highlight |
| `--color-neutral-bright`| `#FFFFFF` | Primary titles, hero "Play with MPV" button, active navigation pills |
| `--color-text-muted` | `#71717A` (`zinc-500`) | Secondary labels, audio/video specs, timestamp numbers |
| `--color-text-subtle` | `#A1A1AA` (`zinc-400`) | Overview synopsis, season metadata, profile handles |

### 1.3 Typography System
- **Section Headers & Titles:** Bold, condensed uppercase sans-serif (`font-black tracking-wider uppercase`).
- **Media Titles:** Heavy geometric sans-serif (`font-extrabold text-2xl sm:text-3xl`).
- **Badges & Numbers:** Monospace tabular numbers for runtimes, progress percentages, and chapter timecodes.

---

## 2. Jellyfin Desktop Layout Architecture

```
+----+-----------------------------------------------------------------------------+
|    | [ Discover ] [ Movies ] [ TV Shows ] [ Live TV ]  (O)    10.0.0.5  Bogdan (2) |
|    +-----------------------------------------------------------------------------+
|    | FEATURED SPOTLIGHT BANNER                                                   |
| [H]| +-------------------------------------------------------------------------+ |
|    | | [DIRECT STREAM] [RESUME 14M LEFT] [4K HDR] [FLAC 5.1]                   | |
| [M]| | CYBERPUNK: EDGERUNNERS • S01 E04                                        | |
|    | | LUCKY YOU                                                               | |
| [T]| | [ ▶ Play with MPV ] [ + Watchlist ] [ ⓘ Details ]                       | |
|    | +-------------------------------------------------------------------------+ |
| [F]| CONTINUE WATCHING                                                           |
|    | +----------------+ +----------------+ +----------------+ +----------------+ |
| [S]| | Edgerunners    | | Severance      | | Dune: Part Two | | Arcane         | |
|    | | [=== 58% ===]  | | [=== 62% ===]  | | [=== 42% ===]  | | [=== 28% ===]  | |
| [+] | +----------------+ +----------------+ +----------------+ +----------------+ |
|    | MEDIA LIBRARY                                                               |
|    | [Blade Runner] [Interstellar] [The Last of Us] [Alien] [Shogun] [Oppenheimer]|
+----+-----------------------------------------------------------------------------+
```

### 2.1 Leftmost Floating Dock / Icon Sidebar
1. **Top Monogram:** High-contrast white rounded pill containing the Jadua Media mark.
2. **Media Navigation Stack:**
   - **Home (⌂):** Combined library spotlight & in-progress shelf.
   - **Movies (🎬):** Dedicated movies library.
   - **TV Shows (📺):** Episodic series, seasons, and unwatched episodes.
   - **Favorites (♥):** Pinned and starred media.
   - **Settings (⚙):** MPV engine preferences, hardware decoders, cache buffer size.
3. **Bottom Action Button (+):** Add server, switch Jellyfin instances, or switch user profiles.

### 2.2 Top Navigation & Server Connectivity
- **Left Library Filter Pills:** `Discover`, `Movies`, `TV Shows`, `Live TV`, and search icon button.
- **Right Status Section:** Live server endpoint indicator (`10.0.0.5:8096`), controller gamepad indicator, and user profile badge.

### 2.3 Hero Spotlight Media Banner
- Cinematic wide backdrop with gradient edge fade.
- High-contrast badges:
  - Lime Green `#A3E635` Direct Stream badge.
  - Tangerine Orange `#F97316` Resume badge with remaining runtime.
  - Neutral White resolution and codec pills (`4K HDR`, `TrueHD Atmos`, `TV-MA`).
- Direct action button: `▶ Play with MPV` triggering zero-latency native player launch.

### 2.4 Continue Watching Shelf
- Self-contained `rounded-3xl` cards (`#17171A`) with 16:9 episode thumbnails.
- Embedded progress bar with `#A3E635` Lime accent fill.
- Micro status pills: remaining minutes in Orange, percentage watched in dark frosted pill.

### 2.5 Media Library Catalog Grid
- Poster cards with `2/3` aspect ratio and `rounded-2xl` art frames.
- Watched checkmark badges in Lime `#A3E635` and favorite hearts in Orange `#F97316`.
- Instant spatial focus ring for gamepad/keyboard navigation.

### 2.6 Dedicated MPV Engine Player Overlay
- Zero-copy hardware video decoder (`D3D11VA` / `NVDEC` / `VAAPI`).
- Real-time pre-buffered RAM cache status bar.
- Streamlined transport controls: 10-second jumps, chapter seekbar with cached chunk indicators, audio stream switcher (TrueHD Atmos, EAC-3 5.1), and subtitle switcher (ASS / SDH).
- Fullscreen toggle and keyboard shortcuts HUD.

---

## 3. Motion Philosophy & Emil Kowalski Principles

- **0ms High-Frequency Navigation:** Keyboard arrow and controller D-pad focus shifts happen instantly with zero lag.
- **GPU-Only Transforms:** Transitions use hardware-accelerated `transform` and `opacity` exclusively.
- **Tactile Hover:** Subtitle scale `hover:scale-[1.01]` to `hover:scale-[1.02]`.
- **Spring Entrance:** Modals and player overlay use smooth damped springs (`stiffness: 260, damping: 24`).
