use rb_core::TrackId;

#[derive(Debug, Clone, Default)]
pub(crate) struct LastfmUiStatus {
    pub(crate) pending_count: usize,
    pub(crate) last_scrobbled: Option<String>,
    pub(crate) recent_events: Vec<String>,
    pub(crate) last_error: Option<String>,
    pub(crate) auth_invalid: bool,
    pub(crate) auth_pending_url: Option<String>,
    pub(crate) auth_in_progress: bool,
    pub(crate) loved_cache: Option<(TrackId, bool)>,
}

impl LastfmUiStatus {
    pub(crate) fn begin_auth(&mut self) {
        self.auth_in_progress = true;
        self.last_error = None;
    }

    pub(crate) fn on_auth_started(&mut self, auth_url: String) {
        self.auth_pending_url = Some(auth_url);
        self.auth_in_progress = true;
        self.last_error = None;
    }

    pub(crate) fn on_auth_completed(&mut self) {
        self.auth_in_progress = false;
        self.auth_pending_url = None;
        self.auth_invalid = false;
        self.last_error = None;
    }

    pub(crate) fn on_auth_failed(&mut self, err: String) {
        self.auth_in_progress = false;
        self.auth_pending_url = None;
        self.last_error = Some(err);
    }

    pub(crate) fn cancel_auth(&mut self) {
        self.auth_in_progress = false;
        self.auth_pending_url = None;
    }

    pub(crate) fn on_love_done(&mut self, track_id: TrackId, loved: bool, label: &str) -> String {
        self.loved_cache = Some((track_id, loved));
        let verb = if loved { "Loved" } else { "Unloved" };
        let entry = format!("{verb}: {label}");
        self.recent_events.insert(0, entry.clone());
        self.recent_events.truncate(6);
        entry
    }

    pub(crate) fn on_status_update(
        &mut self,
        pending_count: usize,
        last_scrobbled: Option<String>,
        last_error: Option<String>,
        auth_invalid: bool,
    ) {
        self.pending_count = pending_count;
        if let Some(ref lbl) = last_scrobbled
            && self.last_scrobbled.as_ref() != Some(lbl)
        {
            self.recent_events.insert(0, format!("Scrobbled: {lbl}"));
            self.recent_events.truncate(6);
        }
        if last_scrobbled.is_some() {
            self.last_scrobbled = last_scrobbled;
        }
        self.last_error = last_error;
        self.auth_invalid = auth_invalid;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lastfm_ui_status_transitions_truncate_history_and_clear_auth() {
        let mut st = LastfmUiStatus::default();
        st.begin_auth();
        assert!(st.auth_in_progress);
        st.on_auth_started("https://example.com".into());
        assert_eq!(st.auth_pending_url.as_deref(), Some("https://example.com"));
        st.auth_invalid = true;
        st.on_auth_completed();
        assert!(!st.auth_in_progress);
        assert!(!st.auth_invalid);
        assert!(st.auth_pending_url.is_none());

        for i in 0..8 {
            st.on_love_done(TrackId(i), true, &format!("A - T{i}"));
        }
        assert_eq!(st.recent_events.len(), 6);
        assert_eq!(st.recent_events[0], "Loved: A - T7");
    }
}

