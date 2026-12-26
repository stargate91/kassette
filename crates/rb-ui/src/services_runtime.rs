use crate::jobs::{
    BgJobMsg, DbWriter, DiscordCmd, LbCmd, LbUiStatus, ScrobbleCmd, send_discord_cmd, send_lb_cmd,
    send_lb_transition, send_scrobble_cmd, send_scrobble_transition, spawn_discord_worker,
    spawn_listenbrainz_worker, spawn_scrobble_worker,
};
use crate::lastfm_ui::LastfmUiStatus;
use crate::modals::prefs::{LastfmPrefActions, PresencePrefActions};
use crossbeam_channel::Sender;
use rb_core::{PlaybackState, Track, TrackId};
use rb_services::acoustid::AcoustIdConfig;
use rb_services::discord_rpc::{DiscordRpcConfig, activity_from_track};
use rb_services::discogs::DiscogsConfig;
use rb_services::lastfm::LastfmConfig;
use rb_services::listenbrainz::ListenBrainzConfig;
use rb_services::scrobble::{self, ScrobbleRules, ScrobbleTracker};
use std::path::PathBuf;
use std::thread::JoinHandle;
use tracing::{error, warn};

/// Owns external metadata/scrobble/presence configurations, trackers, UI status, and worker handles.
pub(crate) struct ExternalServices {
    pub(crate) lastfm: LastfmConfig,
    pub(crate) lastfm_status: LastfmUiStatus,
    pub(crate) scrobble_tracker: ScrobbleTracker,
    pub(crate) scrobble_tx: Option<Sender<ScrobbleCmd>>,
    scrobble_join: Option<JoinHandle<()>>,

    pub(crate) listenbrainz: ListenBrainzConfig,
    pub(crate) lb_status: LbUiStatus,
    pub(crate) lb_tracker: ScrobbleTracker,
    pub(crate) lb_tx: Option<Sender<LbCmd>>,
    lb_join: Option<JoinHandle<()>>,

    pub(crate) discord_rpc: DiscordRpcConfig,
    pub(crate) discord_tx: Option<Sender<DiscordCmd>>,
    discord_join: Option<JoinHandle<()>>,
    last_discord_sig: Option<(Option<TrackId>, PlaybackState, Option<String>, u64)>,

    pub(crate) acoustid: AcoustIdConfig,
    pub(crate) discogs: DiscogsConfig,
}

impl ExternalServices {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn start(
        db_path: PathBuf,
        db_writer: DbWriter,
        bg_tx: Sender<BgJobMsg>,
        lastfm: LastfmConfig,
        listenbrainz: ListenBrainzConfig,
        discord_rpc: DiscordRpcConfig,
        acoustid: AcoustIdConfig,
        discogs: DiscogsConfig,
    ) -> Self {
        let (scrobble_tx, scrobble_join) =
            spawn_scrobble_worker(db_path.clone(), db_writer.clone(), lastfm.clone(), bg_tx.clone());
        let (lb_tx, lb_join) =
            spawn_listenbrainz_worker(db_path, db_writer, listenbrainz.clone(), bg_tx);
        let (discord_tx, discord_join) = spawn_discord_worker(discord_rpc.clone());
        Self {
            lastfm,
            lastfm_status: LastfmUiStatus::default(),
            scrobble_tracker: ScrobbleTracker::default(),
            scrobble_tx: Some(scrobble_tx),
            scrobble_join: Some(scrobble_join),
            listenbrainz,
            lb_status: LbUiStatus::default(),
            lb_tracker: ScrobbleTracker::default(),
            lb_tx: Some(lb_tx),
            lb_join: Some(lb_join),
            discord_rpc,
            discord_tx: Some(discord_tx),
            discord_join: Some(discord_join),
            last_discord_sig: None,
            acoustid,
            discogs,
        }
    }

    #[cfg(test)]
    pub(crate) fn headless_for_test() -> Self {
        Self {
            lastfm: LastfmConfig::default(),
            lastfm_status: LastfmUiStatus::default(),
            scrobble_tracker: ScrobbleTracker::default(),
            scrobble_tx: None,
            scrobble_join: None,
            listenbrainz: ListenBrainzConfig::default(),
            lb_status: LbUiStatus::default(),
            lb_tracker: ScrobbleTracker::default(),
            lb_tx: None,
            lb_join: None,
            discord_rpc: DiscordRpcConfig::default(),
            discord_tx: None,
            discord_join: None,
            last_discord_sig: None,
            acoustid: AcoustIdConfig::default(),
            discogs: DiscogsConfig::default(),
        }
    }

    pub(crate) fn shutdown(&mut self) {
        if let Some(ref tx) = self.scrobble_tx {
            let _ = tx.send(ScrobbleCmd::Shutdown);
        }
        self.scrobble_tx.take();
        if let Some(j) = self.scrobble_join.take()
            && j.join().is_err()
        {
            error!("Last.fm scrobble worker thread panicked during shutdown");
        }
        if let Some(ref tx) = self.lb_tx {
            let _ = tx.send(LbCmd::Shutdown);
        }
        self.lb_tx.take();
        if let Some(j) = self.lb_join.take()
            && j.join().is_err()
        {
            error!("ListenBrainz worker thread panicked during shutdown");
        }
        if let Some(ref tx) = self.discord_tx {
            let _ = tx.send(DiscordCmd::Shutdown);
        }
        self.discord_tx.take();
        if let Some(j) = self.discord_join.take()
            && j.join().is_err()
        {
            error!("Discord RPC worker thread panicked during shutdown");
        }
    }

    pub(crate) fn lb_scrobble_rules(&self) -> ScrobbleRules {
        ScrobbleRules {
            enabled: self.listenbrainz.enabled,
            send_now_playing: self.listenbrainz.send_now_playing,
            scrobble_radio: self.listenbrainz.scrobble_radio,
            threshold_pct: self.listenbrainz.threshold_pct,
        }
    }

    pub(crate) fn tick_scrobblers(&mut self, state: PlaybackState, abx_active: bool) {
        if let Some(item) = self.scrobble_tracker.tick(state, abx_active, &self.lastfm) {
            send_scrobble_cmd(self.scrobble_tx.as_ref(), ScrobbleCmd::EnqueueAndFlush(item));
        }
        if let Some(item) = self
            .lb_tracker
            .tick_enabled(state, abx_active, self.listenbrainz.enabled)
        {
            send_lb_cmd(self.lb_tx.as_ref(), LbCmd::EnqueueAndFlush(item));
        }
    }

    pub(crate) fn on_track_started(&mut self, track: &Track) {
        let lb_rules = self.lb_scrobble_rules();
        let tr = self.scrobble_tracker.on_track_started(track, &self.lastfm);
        send_scrobble_transition(self.scrobble_tx.as_ref(), tr);
        let lb_tr = self
            .lb_tracker
            .on_track_started_rules(track, lb_rules, false);
        send_lb_transition(self.lb_tx.as_ref(), lb_tr);
    }

    pub(crate) fn on_stream_metadata(&mut self, track: &Track) {
        let lb_rules = self.lb_scrobble_rules();
        let tr = self.scrobble_tracker.on_stream_metadata(track, &self.lastfm);
        send_scrobble_transition(self.scrobble_tx.as_ref(), tr);
        let lb_tr = self
            .lb_tracker
            .on_stream_metadata_rules(track, lb_rules, false);
        send_lb_transition(self.lb_tx.as_ref(), lb_tr);
    }

    pub(crate) fn finalize_scrobble_sessions(&mut self) {
        if let Some(item) = self.scrobble_tracker.on_stop_or_clear(&self.lastfm) {
            send_scrobble_cmd(self.scrobble_tx.as_ref(), ScrobbleCmd::EnqueueAndFlush(item));
        }
        if let Some(item) = self
            .lb_tracker
            .on_stop_or_clear_enabled(self.listenbrainz.enabled)
        {
            send_lb_cmd(self.lb_tx.as_ref(), LbCmd::EnqueueAndFlush(item));
        }
    }

    pub(crate) fn sync_discord_presence(
        &mut self,
        track: Option<(TrackId, &Track)>,
        state: PlaybackState,
        pos_ms: u64,
        abx_active: bool,
        force: bool,
    ) {
        if !self.discord_rpc.enabled || abx_active || state == PlaybackState::Stopped {
            if self.last_discord_sig.take().is_some() {
                send_discord_cmd(self.discord_tx.as_ref(), DiscordCmd::SetActivity(None));
            }
            return;
        }
        let Some((tid, t)) = track else {
            return;
        };
        let title_key = t.tags.get_first("TITLE").map(str::to_string);
        let pos_bucket = pos_ms / 1000;
        let changed = match &self.last_discord_sig {
            Some((p_tid, p_st, p_title, p_pos)) => {
                force
                    || *p_tid != Some(tid)
                    || *p_st != state
                    || *p_title != title_key
                    || pos_bucket.abs_diff(*p_pos) >= 4
            }
            None => true,
        };
        if !changed {
            return;
        }
        let act = activity_from_track(t, pos_ms, state, &self.discord_rpc);
        self.last_discord_sig = Some((Some(tid), state, title_key, pos_bucket));
        send_discord_cmd(self.discord_tx.as_ref(), DiscordCmd::SetActivity(act));
    }

    pub(crate) fn is_track_loved(&self, tid: TrackId) -> bool {
        self.lastfm_status
            .loved_cache
            .is_some_and(|(id, loved)| id == tid && loved)
    }

    pub(crate) fn send_love(&self, track_id: TrackId, track: &Track, loved: bool) -> Result<(), &'static str> {
        let Some(meta) = scrobble::extract_scrobble_meta(track) else {
            return Err("Cannot love track on Last.fm: missing ARTIST or TITLE tag.");
        };
        send_scrobble_cmd(
            self.scrobble_tx.as_ref(),
            ScrobbleCmd::SetLove {
                track_id,
                artist: meta.artist,
                track: meta.track,
                loved,
            },
        );
        Ok(())
    }

    pub(crate) fn apply_lastfm_pref_actions(
        &mut self,
        actions: LastfmPrefActions,
        log: &mut dyn FnMut(String),
    ) {
        if actions.cfg_changed {
            send_scrobble_cmd(
                self.scrobble_tx.as_ref(),
                ScrobbleCmd::UpdateConfig(self.lastfm.clone()),
            );
        }
        if actions.start_auth
            && let Some((api_key, api_secret)) = self.lastfm.resolve_api_pair()
        {
            match self.scrobble_tx.as_ref() {
                Some(tx) => match tx.send(ScrobbleCmd::StartAuth {
                    api_key,
                    api_secret,
                }) {
                    Ok(()) => self.lastfm_status.begin_auth(),
                    Err(e) => {
                        warn!("Last.fm worker command channel closed: {e}");
                        self.lastfm_status.cancel_auth();
                        log(format!("Last.fm auth unavailable (worker closed): {e}"));
                    }
                },
                None => {
                    self.lastfm_status.cancel_auth();
                    log("Last.fm auth unavailable: background scrobble worker is not running.".into());
                }
            }
        }
        if actions.poll_auth {
            send_scrobble_cmd(self.scrobble_tx.as_ref(), ScrobbleCmd::PollAuthOnce);
        }
        if actions.cancel_auth {
            self.lastfm_status.cancel_auth();
            send_scrobble_cmd(self.scrobble_tx.as_ref(), ScrobbleCmd::CancelAuth);
        }
        if actions.flush_now {
            send_scrobble_cmd(self.scrobble_tx.as_ref(), ScrobbleCmd::FlushNow);
        }
    }

    pub(crate) fn apply_presence_pref_actions(&self, actions: PresencePrefActions) -> bool {
        if actions.lb_changed {
            send_lb_cmd(self.lb_tx.as_ref(), LbCmd::UpdateConfig(self.listenbrainz.clone()));
        }
        if actions.lb_validate {
            send_lb_cmd(
                self.lb_tx.as_ref(),
                LbCmd::ValidateToken(self.listenbrainz.clone()),
            );
        }
        if actions.lb_flush {
            send_lb_cmd(self.lb_tx.as_ref(), LbCmd::FlushNow);
        }
        if actions.discord_changed {
            send_discord_cmd(
                self.discord_tx.as_ref(),
                DiscordCmd::UpdateConfig(self.discord_rpc.clone()),
            );
            return true;
        }
        false
    }
}

