# Kassette

A fast, bit-perfect desktop audio player and music library manager built in Rust.

Kassette pairs the power-user depth of classic desktop players (title formatting, facets, autoplaylists, DSP chains, ABX blind testing, dynamic range analysis) with a modern, GPU-rendered dockable interface, adaptive theming, and lock-free real-time audio.

---

## Highlights

- **Lock-free audio pipeline**: Decoders run off the audio callback thread and feed a lock-free `rtrb` ring buffer into hardware output.
- **Bit-perfect WASAPI Exclusive (Windows) + CPAL Shared**: Automatic native sample-rate switching, zero unnecessary resampling, and automatic 16-bit dither bypass when the signal path is bit-perfect.
- **Broad codec support**: Native decoding via Symphonia (FLAC, MP3, Ogg/Vorbis, AAC/ALAC/M4A, WAV, AIFF, MKV/MKA, WebM), Monkey's Audio (APE), WavPack (WV), Musepack (MPC), and Opus, plus FFmpeg fallback for exotic containers and live HTTP/HTTPS streams.
- **Gapless + Equal-Power Crossfade**: Pre-opens the next track off-thread so track transitions never stall, with configurable crossfades that can automatically skip same-album transitions.
- **Modular 6-stage DSP Rack**: Reorderable processing chain with a 10-band Graphic EQ, arbitrary-band Parametric EQ (with AutoEQ / Peace `.txt` import), BS2B headphone crossfeed, digital silence skipping, channel downmix/swap, and a `-0.5 dBFS` soft peak limiter.
- **Title Formatting & Query Engine**: foobar2000-style formatting (`%artist%`, `[%album% - ]`, `$if2(...)`, `$swapprefix(...)`, `$rgb(...)`) and boolean query filters (`%artist% IS ...`, `HAS`) driving playlist columns, autoplaylists, facets, and library search.
- **Dockable Workspace + Mini-Deck**: `egui_tiles` layout with 4 presets, 12 panes, Album/Artist Cover Grids, Facets, Theater/Fullscreen artwork mode with Ken Burns motion, and a compact spinning-reel Mini-Deck mode.

---

## Architecture

Kassette is organized as a Cargo workspace with strict boundaries between audio, storage, external integrations, and UI:

```text
apps/kassette      Desktop binary, single-instance IPC, portable mode, logging
crates/rb-core     Domain types (Track, TagMap, Playlist, ReplayGain, PlaybackOrder)
crates/rb-titlefmt Title formatting parser, evaluator, and query filter engine
crates/rb-library  SQLite database, migrations, tag I/O, CUE/M3U, file ops, FS watcher
crates/rb-audio    Decoder backends, lock-free engine, DSP rack, WASAPI/CPAL, DR & RG
crates/rb-services Last.fm scrobbler, MusicBrainz, AcoustID, LRCLIB, Radio Browser, Insights
crates/rb-ui       egui/eframe application, dockable panes, themes, visualizers, modals
```

---

## Audio & DSP Features

- **Signal Path Inspector**: Live view of source format, resampling state, ReplayGain, active DSP stages, dithering (TPDF / noise-shaped), output mode, and underrun count.
- **ReplayGain**: Track and Album playback modes with preamp and peak-clipping protection, plus built-in EBU R128 loudness scanning that writes standard ReplayGain tags back to disk and SQLite.
- **Audio Analysis & Tools**:
  - **Dynamic Range (DR) Meter**: Computes per-track and album DR reports.
  - **ABX Blind Comparator**: Randomized A/B/X switching with binomial p-value calculation.
  - **Waveform Seekbar**: Background-computed peak waveforms cached in SQLite.
  - **Visualizers**: 5 Spectrum modes (Segmented Bars, Smooth Curve, Mirrored Bars, Glow Bars, Radial Ring) plus Digital/Analog VU meters and oscilloscope.
  - **Batch Format Converter**: Parallel track and CUE-range conversion.

---

## Library, Metadata & Services

- **SQLite Library & Live Watcher**: Multi-value tags (`;` / null-separated), CUE sub-tracks, incremental filesystem watching, and non-destructive history preservation when library roots change.
- **Batch Tag & Artwork Management**: Multi-track tag editing, custom tag fields, cover embedding/export, M3U/M3U8/PLS playlist import and export, and template-based file rename/move operations.
- **MusicBrainz & AcoustID**: Release lookup with Cover Art Archive downloads, canonical MBID/ISRC linking, and Chromaprint (`fpcalc`) acoustic fingerprinting.
- **Last.fm Scrobbling**: Browser-based auth flow, Now Playing updates, Love/Unlove toggle, path ignore patterns, live radio ICY segment scrobbling, and an offline SQLite queue with 14-day pruning and exponential backoff retries.
- **Lyrics & Radio**: Embedded and `.lrc` lyrics loading, online LRCLIB lookup with click-to-seek synced lines, and Radio Browser station search.
- **Listening Insights**: Time-windowed listening analytics (All Time, 7 Days, 30 Days, This Year) tracking completion rate, skips, audio quality distribution, top albums/artists/genres, and forgotten favorites.

---

## Themes, Layouts & Desktop Integration

- **6 Built-in Themes**: Kassette Midnight, Nordic Slate, Warm Analog, Catppuccin Mocha, Paper Light, and Classic Foobar.
- **Adaptive Visuals**: Accent colors extracted from the playing album art or backdrop, optional blurred workspace backdrops, artist portrait/fanart slideshows, and audio-reactive glow.
- **Power-User Controls**: Command Palette (`Ctrl+K`), customizable keyboard shortcuts, system tray integration, OS media keys, and single-instance file/URL forwarding.

---

## Building & Running

### Prerequisites

- **Rust**: `1.95` or newer (Edition `2024`, see [Cargo.toml](Cargo.toml))
- **Optional external tools**:
  - `ffmpeg` on `PATH` for fallback container decoding, live HTTP radio streams, and format conversion
  - `fpcalc` (Chromaprint) on `PATH` or configured in Preferences for AcoustID fingerprinting

### Build & Run

```sh
cargo run --release -p kassette
```

### Run Tests & Lints

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

### Portable Mode & CLI Usage

Pass file or playlist paths on the command line to enqueue/play them (or forward them to an already running instance over local IPC):

```sh
kassette /path/to/album_or_track.flac
```

Run in Portable Mode (stores `library.db`, logs, and UI state next to the executable) either by passing `--portable` or placing an empty `portable` or `portable.txt` file beside the binary:

```sh
kassette --portable
```

### Optional Build-Time API Keys

Default Last.fm API credentials can be baked in at compile time (users can also supply their own keys in Preferences):

```sh
KASSETTE_LASTFM_API_KEY="your_key" KASSETTE_LASTFM_API_SECRET="your_secret" cargo build --release -p kassette
```

---

## License

Dual-licensed under either of:

- MIT License ([LICENSE-MIT](LICENSE-MIT))
- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))

at your option.
