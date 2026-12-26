use crossbeam_channel::{Receiver, Sender, unbounded};
use eframe::egui::{Color32, ColorImage, Context, TextureHandle, TextureOptions};
use rb_core::{PlaybackOrder, PlaybackState, Track, TrackId};
use rb_services::http_control::{
    HttpControlConfig, HttpControlServer, RemoteCommand, RemoteSnapshot, RemoteTrackItem,
};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

pub(crate) struct RemoteRuntime {
    pub(crate) cfg: HttpControlConfig,
    pub(crate) snapshot: Arc<RwLock<RemoteSnapshot>>,
    pub(crate) cmd_tx: Sender<RemoteCommand>,
    pub(crate) cmd_rx: Receiver<RemoteCommand>,
    pub(crate) server: Option<HttpControlServer>,
    pub(crate) last_error: Option<String>,
    pub(crate) last_sync: Instant,
    pub(crate) cached_art_tid: Option<TrackId>,
    pub(crate) cached_art: Option<(Vec<u8>, &'static str)>,
    pub(crate) qr_url: String,
    pub(crate) qr_tex: Option<TextureHandle>,
}

impl RemoteRuntime {
    pub(crate) fn new(initial_cfg: HttpControlConfig) -> Self {
        let (cmd_tx, cmd_rx) = unbounded();
        let snapshot = Arc::new(RwLock::new(RemoteSnapshot::default()));
        let mut rt = Self {
            cfg: initial_cfg.clone(),
            snapshot,
            cmd_tx,
            cmd_rx,
            server: None,
            last_error: None,
            last_sync: Instant::now() - Duration::from_secs(5),
            cached_art_tid: None,
            cached_art: None,
            qr_url: String::new(),
            qr_tex: None,
        };
        if initial_cfg.enabled {
            rt.restart();
        }
        rt
    }

    pub(crate) fn active_url(&self) -> Option<&str> {
        self.server.as_ref().map(|s| s.active_url.as_str())
    }

    pub(crate) fn restart(&mut self) {
        self.server = None;
        self.last_error = None;
        self.qr_tex = None;
        self.qr_url.clear();
        if !self.cfg.enabled {
            return;
        }
        match HttpControlServer::start(
            self.cfg.clone(),
            Arc::clone(&self.snapshot),
            self.cmd_tx.clone(),
        ) {
            Ok(srv) => {
                self.qr_url = srv.active_url.clone();
                self.server = Some(srv);
            }
            Err(e) => {
                self.last_error = Some(e);
            }
        }
    }

    pub(crate) fn ensure_qr_texture(&mut self, ctx: &Context) -> Option<&TextureHandle> {
        let url = self.server.as_ref().map(|s| s.active_url.as_str())?;
        if self.qr_tex.is_some() && self.qr_url == url {
            return self.qr_tex.as_ref();
        }
        let code = qrcode::QrCode::new(url.as_bytes()).ok()?;
        let modules = code.width();
        let quiet = 2_usize;
        let total = modules + quiet * 2;
        let scale = 4_usize;
        let px_dim = total * scale;
        let mut pixels = vec![Color32::WHITE; px_dim * px_dim];
        for my in 0..modules {
            for mx in 0..modules {
                if code[(mx, my)] == qrcode::Color::Dark {
                    let gx = (mx + quiet) * scale;
                    let gy = (my + quiet) * scale;
                    for dy in 0..scale {
                        for dx in 0..scale {
                            pixels[(gy + dy) * px_dim + (gx + dx)] = Color32::BLACK;
                        }
                    }
                }
            }
        }
        let img = ColorImage::new([px_dim, px_dim], pixels);
        self.qr_url = url.to_string();
        self.qr_tex = Some(ctx.load_texture("kassette_remote_qr", img, TextureOptions::NEAREST));
        self.qr_tex.as_ref()
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn sync_snapshot_throttled(
        &mut self,
        state: PlaybackState,
        playing_tid: Option<TrackId>,
        playing_track: Option<&Track>,
        position_ms: u64,
        volume: f32,
        muted: bool,
        order: PlaybackOrder,
        auto_dj: bool,
        queue_ids: &[TrackId],
        visible_ids: &[TrackId],
        catalog: &crate::library_catalog::LibraryCatalog,
    ) {
        if self.server.is_none() || self.last_sync.elapsed() < Duration::from_millis(250) {
            return;
        }
        self.last_sync = Instant::now();

        if playing_tid != self.cached_art_tid {
            self.cached_art_tid = playing_tid;
            self.cached_art = playing_track
                .filter(|t| !t.is_stream())
                .and_then(|t| rb_library::cover_art::extract_album_art(&t.path))
                .map(|bytes| {
                    let mime = if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
                        "image/png"
                    } else {
                        "image/jpeg"
                    };
                    (bytes, mime)
                });
        }

        let to_item = |row: usize, tid: TrackId| -> Option<RemoteTrackItem> {
            let t = catalog.get(tid)?;
            Some(RemoteTrackItem {
                row,
                id: tid.0,
                title: rb_titlefmt::resolve_field("title", t).text,
                artist: rb_titlefmt::resolve_field("artist", t).text,
                album: rb_titlefmt::resolve_field("album", t).text,
                duration_ms: t.effective_duration_ms(),
            })
        };

        let (title, artist, album, duration_ms) = if let Some(t) = playing_track {
            (
                rb_titlefmt::resolve_field("title", t).text,
                rb_titlefmt::resolve_field("artist", t).text,
                rb_titlefmt::resolve_field("album", t).text,
                t.effective_duration_ms(),
            )
        } else {
            (String::new(), String::new(), String::new(), 0)
        };

        let queue: Vec<RemoteTrackItem> = queue_ids
            .iter()
            .enumerate()
            .filter_map(|(i, &tid)| to_item(i, tid))
            .collect();
        let playlist: Vec<RemoteTrackItem> = visible_ids
            .iter()
            .take(150)
            .enumerate()
            .filter_map(|(row, &tid)| to_item(row, tid))
            .collect();

        if let Ok(mut guard) = self.snapshot.write() {
            guard.state = match state {
                PlaybackState::Playing => "Playing".into(),
                PlaybackState::Paused => "Paused".into(),
                PlaybackState::Stopped => "Stopped".into(),
            };
            guard.track_id = playing_tid.map(|id| id.0);
            guard.title = title;
            guard.artist = artist;
            guard.album = album;
            guard.position_ms = position_ms;
            guard.duration_ms = duration_ms;
            guard.volume = volume;
            guard.muted = muted;
            guard.order = format!("{order:?}");
            guard.auto_dj = auto_dj;
            guard.queue = queue;
            guard.playlist = playlist;
            guard.art_bytes = self.cached_art.clone();
        }
    }
}

