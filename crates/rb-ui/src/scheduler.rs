use rb_core::{Track, TrackId};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

pub(crate) fn track_album_key(track: &Track) -> String {
    let art = track
        .tags
        .get_first("ALBUM ARTIST")
        .or_else(|| track.tags.get_first("ARTIST"))
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let alb = track
        .tags
        .get_first("ALBUM")
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    format!("{art}::{alb}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SleepTrigger {
    #[default]
    AfterMinutes,
    EndOfTrack,
    EndOfAlbum,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SleepAction {
    #[default]
    StopPlayback,
    PausePlayback,
    QuitApp,
}

#[derive(Debug, Clone)]
pub struct ActiveSleepTimer {
    pub trigger: SleepTrigger,
    pub action: SleepAction,
    pub fade_secs: u32,
    pub deadline: Option<Instant>,
    pub initial_track_id: Option<TrackId>,
    pub initial_album_key: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SleepTickOutcome {
    pub attenuation: f32,
    pub triggered: Option<SleepAction>,
}

/// Manages scheduled sleep/stop/fade timers without modifying the user's saved volume slider.
#[derive(Default)]
pub struct SleepTimerState {
    pub active: Option<ActiveSleepTimer>,
}

impl SleepTimerState {
    pub fn start_minutes(
        &mut self,
        minutes: u32,
        fade_secs: u32,
        action: SleepAction,
        now: Instant,
    ) {
        let mins = minutes.max(1);
        self.active = Some(ActiveSleepTimer {
            trigger: SleepTrigger::AfterMinutes,
            action,
            fade_secs,
            deadline: Some(now + Duration::from_secs(mins as u64 * 60)),
            initial_track_id: None,
            initial_album_key: None,
        });
    }

    pub fn start_end_of_track(
        &mut self,
        track_id: Option<TrackId>,
        fade_secs: u32,
        action: SleepAction,
    ) {
        self.active = Some(ActiveSleepTimer {
            trigger: SleepTrigger::EndOfTrack,
            action,
            fade_secs,
            deadline: None,
            initial_track_id: track_id,
            initial_album_key: None,
        });
    }

    pub fn start_end_of_album(
        &mut self,
        album_key: Option<String>,
        fade_secs: u32,
        action: SleepAction,
    ) {
        self.active = Some(ActiveSleepTimer {
            trigger: SleepTrigger::EndOfAlbum,
            action,
            fade_secs,
            deadline: None,
            initial_track_id: None,
            initial_album_key: album_key,
        });
    }

    pub fn cancel(&mut self) {
        self.active = None;
    }

    pub fn is_active(&self) -> bool {
        self.active.is_some()
    }

    pub fn remaining_secs(&self, now: Instant) -> Option<u64> {
        let active = self.active.as_ref()?;
        active
            .deadline
            .map(|d| d.saturating_duration_since(now).as_secs())
    }

    pub fn tick(
        &mut self,
        now: Instant,
        is_playing: bool,
        current_track_id: Option<TrackId>,
        remaining_track_ms: Option<u64>,
        current_album_key: Option<&str>,
    ) -> SleepTickOutcome {
        let Some(active) = self.active.as_ref() else {
            return SleepTickOutcome {
                attenuation: 1.0,
                triggered: None,
            };
        };

        let fade_ms = active.fade_secs as u64 * 1000;
        match active.trigger {
            SleepTrigger::AfterMinutes => {
                let Some(deadline) = active.deadline else {
                    self.active = None;
                    return SleepTickOutcome {
                        attenuation: 1.0,
                        triggered: None,
                    };
                };
                if now >= deadline {
                    let act = active.action;
                    self.active = None;
                    return SleepTickOutcome {
                        attenuation: 1.0,
                        triggered: Some(act),
                    };
                }
                let rem_ms = deadline.saturating_duration_since(now).as_millis() as u64;
                let atten = if fade_ms > 0 && rem_ms < fade_ms {
                    (rem_ms as f32 / fade_ms as f32).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                SleepTickOutcome {
                    attenuation: atten,
                    triggered: None,
                }
            }
            SleepTrigger::EndOfTrack => {
                if !is_playing || current_track_id != active.initial_track_id {
                    let act = active.action;
                    self.active = None;
                    return SleepTickOutcome {
                        attenuation: 1.0,
                        triggered: Some(act),
                    };
                }
                if let Some(rem_ms) = remaining_track_ms {
                    if rem_ms <= 320 {
                        let act = active.action;
                        self.active = None;
                        return SleepTickOutcome {
                            attenuation: 1.0,
                            triggered: Some(act),
                        };
                    }
                    let atten = if fade_ms > 0 && rem_ms < fade_ms {
                        (rem_ms as f32 / fade_ms as f32).clamp(0.0, 1.0)
                    } else {
                        1.0
                    };
                    SleepTickOutcome {
                        attenuation: atten,
                        triggered: None,
                    }
                } else {
                    SleepTickOutcome {
                        attenuation: 1.0,
                        triggered: None,
                    }
                }
            }
            SleepTrigger::EndOfAlbum => {
                let album_changed = match (&active.initial_album_key, current_album_key) {
                    (Some(init), Some(cur)) => init != cur,
                    (Some(_), None) => true,
                    _ => current_track_id.is_none(),
                };
                if !is_playing || album_changed {
                    let act = active.action;
                    self.active = None;
                    return SleepTickOutcome {
                        attenuation: 1.0,
                        triggered: Some(act),
                    };
                }
                SleepTickOutcome {
                    attenuation: 1.0,
                    triggered: None,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minute_timer_fades_smoothly_and_triggers_at_deadline() {
        let mut timer = SleepTimerState::default();
        let t0 = Instant::now();
        timer.start_minutes(1, 20, SleepAction::StopPlayback, t0);

        let early = timer.tick(t0 + Duration::from_secs(10), true, Some(TrackId(1)), None, None);
        assert!((early.attenuation - 1.0).abs() < 1e-4);
        assert!(early.triggered.is_none());

        let half_fade = timer.tick(t0 + Duration::from_secs(50), true, Some(TrackId(1)), None, None);
        assert!((half_fade.attenuation - 0.5).abs() < 0.05);
        assert!(half_fade.triggered.is_none());

        let done = timer.tick(t0 + Duration::from_secs(60), true, Some(TrackId(1)), None, None);
        assert_eq!(done.triggered, Some(SleepAction::StopPlayback));
        assert!(!timer.is_active());
    }

    #[test]
    fn end_of_album_triggers_only_when_album_changes_or_playback_stops() {
        let mut timer = SleepTimerState::default();
        let t0 = Instant::now();
        timer.start_end_of_album(
            Some("burial::untrue".into()),
            10,
            SleepAction::PausePlayback,
        );

        let same_album = timer.tick(
            t0,
            true,
            Some(TrackId(2)),
            Some(120_000),
            Some("burial::untrue"),
        );
        assert!(same_album.triggered.is_none());

        let next_album = timer.tick(
            t0,
            true,
            Some(TrackId(9)),
            Some(200_000),
            Some("floating points::crush"),
        );
        assert_eq!(next_album.triggered, Some(SleepAction::PausePlayback));
        assert!(!timer.is_active());
    }
}

