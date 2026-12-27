# Kassette

A fast, bit-perfect desktop audio and media player built in Rust.

Kassette brings classic desktop power-user depth (title formatting, faceted browsing, autoplaylists, a reorderable DSP rack, spectrogram transcode detection, and SQLite-backed library history) together with a custom GPU-rendered workspace, lock-free audio pipeline, and native `libmpv` / `yt-dlp` integration.

---

## Core Architecture

Kassette is structured as a Cargo workspace with strict boundaries between real-time audio, storage, external integrations, and UI:

```text
apps/kassette       Desktop entry point, single-instance IPC, portable mode, rolling logs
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
- **7 Built-in Themes & Adaptive Visuals**: `Graphite Black`, `Kassette Midnight`, `Nordic Slate`, `Warm Analog`, `Catppuccin Mocha`, `Paper Light`, and `Classic Foobar`, with cover-derived accent extraction, blurred workspace backdrops, artist slideshows, and audio-reactive glow.
- **9 Visualizer Modes**:
  - *Spectrum*: Segmented Bars, Smooth Curve, Mirrored Bars, Glow Bars, Radial Ring, and Live Waterfall (with 16 / 18.5 / 20 kHz cutoff guides)
  - *Meters*: Analog VU Needles and Digital Peak/RMS + Oscilloscope
  - *Phase*: Goniometer Phase Scope with live stereo correlation meter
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
- **Sibling UI crate**: `rack-ui` checked out at `../rack-ui` (referenced by [Cargo.toml](Cargo.toml))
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
