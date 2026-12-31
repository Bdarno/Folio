# Folio · 素笺

**English** · [简体中文](README.md)

**Bring your Kindle Voyage back to the quiet texture and tactile joy of a fine paper book.**

*A lightweight, pure-Rust native e-ink reading environment built specifically for Kindle Voyage (7th gen, 300 ppi).*

[![Device](https://img.shields.io/badge/device-Kindle%20Voyage%20(7th%20gen)-111111)](https://bdarno.github.io/Folio/)
[![Core](https://img.shields.io/badge/core-Pure%20Rust%20%C2%B7%20Zero%20C%20Deps-orange)](Cargo.toml)
[![Binary](https://img.shields.io/badge/ARMv7%20static-2.4%20MB-2b2b2b)](Makefile)
[![License](https://img.shields.io/badge/license-Apache--2.0%20%2F%20MIT-blue)](LICENSE-MIT)
[![Site](https://img.shields.io/badge/website-bdarno.github.io%2FFolio-000000)](https://bdarno.github.io/Folio/)

> **[Visit the website & interactive preview →](https://bdarno.github.io/Folio/)**  
> Verified on real **Kindle Voyage (firmware `5.13.6`)** hardware: zero changes to stock system partitions, single **2.4 MB** static binary, **18–40 MB** RAM footprint, **~1 s** instant return to stock Kindle home, and optional one-tap handoff to **VoyagerOS (Android 8.1)**.

---

## Screenshots

| Paper Typesetting · CJK/Latin | Bookshelf · Cover Wall / List | Reader Menu · Live Preview |
| :---: | :---: | :---: |
| <img src="docs/assets/img/screen_reader.png" width="240" alt="Reader preview" /> | <img src="docs/assets/img/screen_home.png" width="240" alt="Bookshelf preview" /> | <img src="docs/assets/img/screen_menu.png" width="240" alt="Menu preview" /> |

| Visual Font Picker | Wireless Companion (QR Sync) | Full-Screen Ink Wallpaper |
| :---: | :---: | :---: |
| <img src="docs/assets/img/screen_fonts.png" width="240" alt="Font picker preview" /> | <img src="docs/assets/img/screen_transfer.png" width="240" alt="Wireless companion preview" /> | <img src="docs/assets/img/screen_wallpaper.png" width="240" alt="Sleep wallpaper preview" /> |

---

## Key Features

### 1. Pure Rust, Zero C Dependencies, Built for Kindle Voyage
- **Single Static Binary**: Cross-compiled to `armv7-unknown-linux-musleabihf` (`2.4 MB`, stripped, zero C runtime deps).
- **Direct E-Ink Driving**: Speaks directly to `/dev/fb0` and `mxcfb` ioctls with flashless GC16 partial updates, selectable `REAGL / GL16 / DU` waveforms, and configurable full-refresh intervals.
- **Native Voyage Hardware**: Full support for `fsr_keypad` PagePress (short / long / double press, **accidental-press lock**, and **3-level sensitivity**), TI DRV2667 piezo haptics (**Off / Soft / Crisp** validated waveforms), left-edge swipe frontlight control, interactive frontlight slider, auto-brightness toggle, and Hall lid (`SW_LID`) auto sleep/wake.
- **Instant Stock Return (~1 s)**: Suspends `awesome` / `pillow` / `volumd` and grabs evdev nodes exclusively (`EVIOCGRAB`), exiting cleanly back to stock Kindle without restarting `lab126_gui`.

### 2. Editorial Typesetting, Anthologies & Deep Search
- **Low-Memory Rasterization**: On-demand glyph rasterization with `ttf-parser` + `ab_glyph_rasterizer` (18–40 MB RSS on real hardware).
- **Multilingual & Rich Formatting**: Optical CJK–Latin spacing, punctuation compression & hanging, kinsoku line breaking, native bold/italic/code/blockquote/list/table/footnote/image rendering, 3 presets (*Classic / Crisp / Large*), ink gamma tuning, and per-book reading profiles.
- **3-Level Collapsible TOC & Anthologies**: Deep support for EPUB `#fragment` splitting, MOBI 6 `<a filepos=...>` & KF8 `#id` anchor TOCs, nested FB2 `<section>` volumes, PDF `/Outlines`, auxiliary-matter filter (`Hide Aux` / `Main Only`), sticky breadcrumbs, and 2-line opening previews.
- **Built-in Full-Book Search**: On-screen keyboard + mined CJK/Latin keyword chips + figure/table index (`Figures`), exact block-level jump, and jump-back history.
- **Academic PDF & Manga Engine**: Two-column de-interleaving, header/footer & page-number stripping, Abstract styling, inline JPEG & FlateDecode (`DeviceGray`/`DeviceRGB`, TIFF/PNG predictors) figures; full-bleed comic canvas with automatic double-page spread splitting, `RTL` manga page direction, and white-margin auto-crop.
- **Library Experience & Fast-Open Cache**: 3×2 hardcover cover wall toggle, format filters (*All / Books / PDF / Comics*), highlights scope filter (*This Book / All Books*), and gzipped book parse cache (`.json.gz`) for instant reopening of large books.

### 3. Complete System Controls & Bilingual UI
- **Built-in Wi-Fi Manager**: Radio toggle, `wpa_cli` scanning, saved profile management (*Connect / Forget*), and full on-screen password keyboard (`Shift` + password symbols + show/hide toggle).
- **One-Tap Eco / Flight Mode**: Disables Wi-Fi, enables auto-Wi-Fi-off during reading, sets 5-min auto-sleep, caps frontlight, and restores your previous settings when toggled off.
- **Timezone Calibration**: Live `UTC-12..UTC+14` offset adjustment fixing `UTC+0` clock drift on jailbroken Kindles.
- **System Tools & Maintenance**: Battery/Wi-Fi/free-storage/cache stats, one-tap **Clear Book Cache** (never touches books, progress, or notes), and **2-step Safe Reboot Kindle**.
- **Full Bilingual UI**: Switch instantaneously between **简体中文** and **English** from **Menu → System → Lang** or **System Tools** across every screen and standby dashboard.

### 4. Wireless Companion, Offline Dictionaries & Dual-Boot Friendly
- **Zero-Config LAN Companion**: Scan the QR code on your phone to upload books/fonts/wallpapers/dicts, search the current book, annotate highlights, export Markdown, and manage touch calibration on port `8088`.
- **Offline StarDict Engine**: Pure-Rust `.ifo / .idx / .idx.gz / .dict / .dict.dz` lookup (RFC 1952 random-access chunk decompression) directly from paragraph selection.
- **On-Device File Manager**: 5-tab manager (*Books / Fonts / Walls / Dicts / Logs*) with read-only protection for stock `/mnt/us/documents/`.
- **Coexists with VoyagerOS / Readom**: Everything lives under `/mnt/us/`. Launch `/mnt/us/documents/VoyagerOS.sh` (Android 8.1) directly from the bookshelf dock or reader menu.

---

## Supported Formats

| Category | Formats | Notes |
| --- | --- | --- |
| eBooks | `.epub`, `.pdf`, `.cbz`, `.fb2`, `.fb2.zip`, `.mobi`, `.azw3`, `.azw`, `.txt`, `.md`, `.markdown`, `.html`, `.htm` | Magic-byte detection; academic PDF reflow + two-column + outlines + inline figures; CBZ natural ordering, spread split & manga RTL; smart UTF-8/UTF-16/GB18030 TXT decoding; DRM and encrypted PDFs are not supported |
| Fonts | `.ttf`, `.otf`, `.ttc` | Place in `folio/fonts/` or upload via Wi-Fi Sync; `fallback/` holds lazy glyph fallback fonts |
| Wallpapers | `.png`, `.jpg`, `.jpeg` | Opaque images render full-screen; transparent PNGs composite over the current reading page |
| Dictionaries | `.ifo`, `.idx`, `.idx.gz`, `.dict`, `.dict.dz` | Standard StarDict format under `folio/dicts/` |

> **Note**: This open-source repository does not bundle copyrighted books, third-party fonts, or large dictionary databases. For CJK reading we recommend open-source fonts such as [LxgwNeoZhiSong](https://github.com/lxgw/LxgwNeoZhiSong), [LxgwNeoXiHei](https://github.com/lxgw/LxgwNeoXiHei), and [LxgwWenKai](https://github.com/lxgw/LxgwWenKai) placed in `folio/fonts/`.

---

## Getting Started

### Install on Kindle Voyage

1. Jailbreak your Kindle Voyage and install Universal Hotfix (for `.sh` launch) or **KUAL**.
2. Build the release package (see below) to produce `dist/kindle/`:
   - **Direct Library Launch (recommended)**: Copy `dist/kindle/Folio.sh` to `/mnt/us/documents/` and `dist/kindle/folio/` to `/mnt/us/folio/`.
   - **KUAL Extension**: Copy `dist/kindle/extensions/folio/` to `/mnt/us/extensions/folio/`.
3. Safely eject, unplug, and tap **Folio · 素笺** in your library (or **KUAL → Folio · 素笺**).

> For full deployment steps, `--probe` diagnostics, touch calibration, shortcuts, and VoyagerOS tuning, see **[docs/DEPLOY_VOYAGE.md](docs/DEPLOY_VOYAGE.md)**.

### Local Development & Cross-Compilation

```sh
# 1. Run formatting, 3-target clippy (-D warnings), and all unit tests
make check

# 2. Launch the interactive desktop simulator window
make window

# 3. Render a headless single-page PNG preview
make sim

# 4. Cross-compile & package for Kindle Voyage (ARMv7 static musl)
rustup target add armv7-unknown-linux-musleabihf
cargo install cargo-zigbuild
make package-kindle
```

---

## Project Layout

```text
.
├── src/
│   ├── main.rs            # CLI entry (sim / window / kindle / --probe / --serve)
│   ├── app.rs             # State machine, gestures, PagePress lock, Eco mode & handoff
│   ├── ui.rs              # Bilingual e-ink views (Home/Menu/TOC/Search/Wi-Fi/SystemTools)
│   ├── layout.rs          # CJK/Latin typesetting, punctuation compression & rich blocks
│   ├── font.rs            # ttf-parser on-demand rasterizer & lazy fallback chain
│   ├── canvas.rs          # 16-level grayscale canvas, Atkinson dithering & turn animations
│   ├── book.rs            # Unified book model, 3-level TOC tree, search & gzip cache
│   ├── pdf/               # Pure-Rust academic PDF reflow, outlines & figure extraction
│   ├── mobi/              # Pure-Rust MOBI/AZW3/KF8, anchor TOCs & HUFF/CDIC decoding
│   ├── fb2.rs / txt.rs    # FB2 nested sections & smart-encoding/chaptered TXT parser
│   ├── dict.rs            # Pure-Rust StarDict offline dictionary engine
│   ├── screensaver.rs     # Wallpaper compositing, book cover & bilingual daily dashboard
│   ├── storage.rs         # Persistent state, i18n, live timezone & cache maintenance
│   ├── transfer/          # LAN HTTP companion, file manager & wpa_cli Wi-Fi backend
│   └── hal/               # Kindle (/dev/fb0, mxcfb, evdev, DRV2667), window & sim backends
├── scripts/               # Direct launch & KUAL extension scripts
├── folio/wallpapers/      # 3 bundled 1072×1448 grayscale ink wallpapers
├── samples/               # Copyright-free TXT sample
├── docs/                  # GitHub Pages site & Kindle Voyage deployment guide
└── .github/workflows/     # CI checks & GitHub Pages deployment
```

---

## Credits & License

- Dual-boot coexistence and hardware safety inspired by [Readom](https://github.com/hbyxabc/readom) and [VoyagerOS](https://github.com/ShawnZhou1993/VoyagerOS).
- Fast framework suspend/resume approach inspired by [KOReader](https://github.com/koreader/koreader).
- E-ink framebuffer refresh conventions informed by open-source community references (including FBInk).
- Screenshots rendered with [LxgwNeoZhiSong](https://github.com/lxgw/LxgwNeoZhiSong) and [LxgwNeoXiHei](https://github.com/lxgw/LxgwNeoXiHei) (OFL 1.1).

Dual-licensed under **[Apache-2.0](LICENSE-APACHE) OR [MIT](LICENSE-MIT)**.  
Independent community project, unaffiliated with Amazon or Tencent. Jailbreaking and dual-booting carry inherent risk—please back up important data before modifying your device.
