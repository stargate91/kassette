# Kassette

**A fast, bit-perfect desktop audio and media player built in Rust.**

Kassette brings classic desktop power-user depth — title formatting, faceted browsing, 100k+ track SQLite libraries, live autoplaylists, a reorderable DSP rack, and spectrogram transcode detection — together with a custom GPU-rendered workspace, lock-free audio pipeline, fullscreen Theater Mode, and native `libmpv` / `yt-dlp` integration.

<p align="center">
  <img src="docs/screenshots/workspace-tree-playlist.jpg" alt="Kassette Workspace — Compact Top Dock, 128k+ Track Folder Tree & Glass Playlist" width="100%" />
</p>

---

## Visual Tour

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/artist-grid-hero.jpg" alt="Artist Grid & Artist Hero Banner" width="100%" />
      <br />
      <sub><b>Artist Grid &amp; Hero Banner</b> — 19k+ artists, 2×2 album fallback collages, companion portraits, and cover-derived adaptive accents</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/spectrum-visualizer.jpg" alt="Segmented Bars Spectrum & Adaptive Accent" width="100%" />
      <br />
      <sub><b>Live Spectrum &amp; Adaptive Accent</b> — Translucent segmented spectrum analyzer synchronized with cover-extracted accent colors</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/theater-cinema.jpg" alt="Fullscreen Theater Mode — Cinema Stage" width="100%" />
      <br />
      <sub><b>Theater Mode (Cinema)</b> — Face-aware artist photography with soft vignette scrim, cover art card, and auto-hiding HUD</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/theater-backdrop-accent.jpg" alt="Fullscreen Theater Mode — Full Backdrop" width="100%" />
      <br />
      <sub><b>Theater Mode (Backdrop)</b> — Full-viewport artwork &amp; blurred ambient backdrops with zero UI clutter</sub>
    </td>
  </tr>
</table>

---

## Core Architecture

Kassette is structured as a Cargo workspace with strict boundaries between real-time audio, storage, external integrations, and UI:

```text
apps/kassette       Desktop entry point, single-instance IPC, portable mode, rolling logs
crates/rack-ui      Shared egui theme, embedded typography, frameless window chrome, and widgets
crates/rb-core      Domain types (Track, TagMap, Playlist, ReplayGain, PlaybackOrder)
crates/rb-titlefmt  foobar2000-style title formatting parser, evaluator, and query engine
crates/rb-library   SQLite store, migrations, tag/artwork I/O, CUE/M3U, file ops, FS watcher
crates/rb-audio     Decoder backends, lock-free engine, DSP rack, WASAPI/CPAL, spectrogram, RG
crates/rb-services  Last.fm scrobbler, Discord RPC, MusicBrainz/Deezer art, LRCLIB, yt-dlp, radio
crates/rb-ui        egui/eframe workspace, dockable panes, visualizers, Theater mode, modals
```

---

## Audio Engine & Signal Integrity

- **Lock-free real-time pipeline**: Decoders run off the audio callback thread and stream into a lock-free `rtrb` ring buffer feeding hardware output.
- **Bit-perfect WASAPI Exclusive (Windows) & CPAL Shared**: Automatic native sample-rate switching in Exclusive mode, zero unnecessary resampling, and automatic 16-bit dither bypass whenever the signal path is bit-perfect.
- **Broad codec support**: Native decoding via Symphonia (FLAC, MP3, Ogg/Vorbis, AAC/ALAC/M4A, WAV, AIFF, MKV/MKA, WebM), plus dedicated backends for Opus (`opus-decoder`), Monkey's Audio (`ape-decoder`), WavPack (`oxideav-wavpack`), and Musepack (`musepack-rs`), with FFmpeg fallback for exotic containers and live streams.
- **Gapless & Equal-Power Crossfade**: Off-thread track pre-opening keeps transitions glitch-free, with configurable crossfade curves and optional same-album bypass.
- **Reorderable 6-Stage DSP Rack**:
  - 10-band Graphic EQ with presets
  - Arbitrary-band Parametric EQ (`Peaking`, `LowShelf`, `HighShelf`) with AutoEQ `.txt` import
  - BS2B headphone crossfeed
  - Digital silence skipper
  - Channel downmix / L-R swap
  - `-0.5 dBFS` soft peak limiter
- **Signal Path Inspector & Dither**: Live signal chain readout showing source/output rates, resampling state, active DSP stages, TPDF / noise-shaped dithering, bit-perfect status, and callback/underrun telemetry.
- **Spectrogram & Transcode Detector**: Streaming STFT spectrogram viewer with frequency cutoff estimation, transcode verdict classification (`LikelyLossless`, `FakeHiRes`, `SuspectedTranscode`, `Inconclusive`, `NativeLossy`), codec cutoff guide overlays, click-to-seek, and PNG export.
- **EBU R128 ReplayGain & Waveform Seekbar**: Background Track and Album loudness scanning (written to both file tags and SQLite) alongside cached peak waveforms in the seekbar.

---

## Workspace, Visualizers & Theater Mode

- **Dockable `egui_tiles` Layout**: 7 panes (`Playlist`, `Library`, `Artwork`, `Visualizer`, `Lyrics`, `Radio Browser`, `Console`) with 4 built-in layout presets (`Default Split`, `Modern Cover Grid`, `Facets & Lyrics`, `Compact`), frameless custom titlebar, and Standard or Compact player dock (top or bottom).
- **7 Built-in Themes & Adaptive Visuals**: `Graphite Black`, `Kassette Midnight`, `Nordic Slate`, `Warm Analog`, `Catppuccin Mocha`, `Paper Light`, and `Classic Foobar`, with cover-derived adaptive accent extraction, blurred/ambient workspace backdrops, artist slideshows, and optional alternating row striping.
- **6 Visualizer Modes**:
  - *Spectrum*: Segmented Bars, Smooth Curve, Mirrored Bars, Glow Bars, and Live Waterfall (with 16 / 18.5 / 20 kHz cutoff guides)
  - *Meters*: Digital Peak/RMS + Oscilloscope
- **Fullscreen Theater Mode**: Dedicated `Cinema`, `Focus`, and `Lyrics` stages plus full-viewport video playback, featuring Ken Burns artist photography, face-aware framing (`rustface`), crossfaded cover/backdrop transitions, ambient bottom spectrum aura, and an auto-hiding transport HUD.

---

## Library, Media & Online Services

- **Title Formatting & Boolean Query Engine**: `rb-titlefmt` drives playlist columns, sorting, multi-column Facets, library search, and live Autoplaylists (`%artist%`, `[%album% - ]`, `$if2(...)`, `$swapprefix(...)`, `$rgb(...)`, `IS`, `HAS`, etc.).
- **SQLite Library & Live Watcher**: Multi-value tags, CUE sheet sub-tracks, M3U/M3U8/PLS import and export, incremental filesystem watching, and non-destructive metadata/history retention when library roots change.
- **Tag & 5-Slot Artwork Editor**: Multi-track batch tag editing, custom tag fields, and 5-slot embedded/companion picture management (`Front Cover`, `Back Cover`, `Artist`, `Disc`, `Icon`).
- **Artist Artwork Pipeline**: Local `artist_art` index and folder companion discovery paired with MusicBrainz/Deezer artist photo lookup, face-aware focus detection, and batch fetching.
- **YouTube & Local Video Playback (`yt-dlp` + `libmpv`)**: Paste or drop YouTube/video URLs to resolve metadata, stream Audio-Only through the lock-free audio engine or Video+Audio through an embedded OpenGL `libmpv` renderer, or download clips permanently into your library.
- **External Services & Desktop Integration**:
  - **Last.fm**: Browser auth, Now Playing, Love/Unlove, path ignore rules, live radio ICY segment scrobbling, and a persistent offline SQLite retry queue
  - **Discord Rich Presence**: Live track/artist/album/YouTube status and timestamps over local Discord IPC
  - **Lyrics & Radio**: Embedded and `.lrc` lyrics, LRCLIB auto-fetch with click-to-seek synced lines, and Radio Browser station discovery
  - **Desktop Controls**: System tray icon, OS media keys (`souvlaki`), drag-and-drop from Explorer/browsers, customizable shortcuts, sleep timer, and single-instance IPC forwarding
- **Built-in Tool Installer**: One-click download and update management for `ffmpeg`/`ffprobe`, `yt-dlp`, and `libmpv` directly from Preferences.

---

## Building & Running

### Prerequisites

- **Rust**: `1.95` or newer (Edition `2024`, see [Cargo.toml](Cargo.toml))
- **Optional media tools** (can be installed via `Preferences -> External Tools` or placed on `PATH`):
  - `ffmpeg` / `ffprobe` for fallback container decoding and live HTTP streams
  - `yt-dlp` (plus a JS runtime such as `deno` or `node`) for YouTube resolution and downloads
  - `libmpv` (`libmpv-2.dll` / `libmpv.so`) for embedded video playback

### Build & Run

```sh
cargo run --release -p kassette
```

### Tests

```sh
cargo test --workspace -- --test-threads=1
```

*(Single-threaded execution avoids Windows WASAPI device contention across parallel audio E2E tests.)*

### CLI, Single-Instance IPC & Portable Mode

Pass audio files, folders, or playlists on startup to enqueue and play them (or forward them to an already running instance):

```sh
kassette /path/to/album_or_track.flac
```

Run in Portable Mode (keeps `library.db`, `artist_art/`, `tools/`, logs, and UI state alongside the executable) by passing `--portable` or placing an empty `portable` / `portable.txt` marker file next to the binary:

```sh
kassette --portable
```

### Optional Build-Time API Keys

Default Last.fm API credentials can be embedded at compile time (or configured at runtime in Preferences):

```sh
KASSETTE_LASTFM_API_KEY="your_key" KASSETTE_LASTFM_API_SECRET="your_secret" cargo build --release -p kassette
```

---

## License

Dual-licensed under either:

- MIT License ([LICENSE-MIT](LICENSE-MIT))
- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))

at your option.
