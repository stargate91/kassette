use rb_core::{TagMap, Track, TrackId};
use std::collections::BTreeSet;

#[derive(Clone)]
pub(crate) struct TagFieldEntry {
    pub(crate) key: String,
    pub(crate) label: String,
    pub(crate) value: String,
    pub(crate) mixed: bool,
    pub(crate) changed: bool,
    pub(crate) is_custom: bool,
    pub(crate) removed: bool,
}

#[derive(Clone)]
pub(crate) struct TagEditDraft {
    pub(crate) track_ids: Vec<TrackId>,
    pub(crate) fields: Vec<TagFieldEntry>,
    pub(crate) new_key: String,
    pub(crate) new_value: String,
    pub(crate) dirty: bool,
}

impl TagEditDraft {
    pub(crate) fn from_tracks(tracks: &[Track]) -> Self {
        const STANDARD: &[(&str, &str)] = &[
            ("TITLE", "modals.properties.field_title"),
            ("ARTIST", "modals.properties.field_artist"),
            ("ALBUM", "modals.properties.field_album"),
            ("ALBUM ARTIST", "modals.properties.field_album_artist"),
            ("DATE", "modals.properties.field_date"),
            ("TRACKNUMBER", "modals.properties.field_tracknumber"),
            ("DISCNUMBER", "modals.properties.field_discnumber"),
            ("GENRE", "modals.properties.field_genre"),
            ("BPM", "modals.properties.field_bpm"),
            ("COMMENT", "modals.properties.field_comment"),
            ("COMPOSER", "modals.properties.field_composer"),
            ("PUBLISHER", "modals.properties.field_publisher"),
            ("LYRICS", "modals.properties.field_lyrics"),
        ];

        let mut fields = Vec::new();
        let mut seen = BTreeSet::new();

        for &(key, label_key) in STANDARD {
            seen.insert(key.to_string());
            fields.push(Self::build_entry(key, crate::i18n::t(label_key), false, tracks));
        }

        let mut extra_keys = BTreeSet::new();
        for t in tracks {
            for (k, _) in t.tags.iter() {
                if !seen.contains(k) && !k.starts_with("REPLAYGAIN_") {
                    extra_keys.insert(k.to_string());
                }
            }
        }
        for key in extra_keys {
            fields.push(Self::build_entry(&key, &key, true, tracks));
        }

        Self {
            track_ids: tracks.iter().map(|t| t.id).collect(),
            fields,
            new_key: String::new(),
            new_value: String::new(),
            dirty: false,
        }
    }

    fn build_entry(key: &str, label: &str, is_custom: bool, tracks: &[Track]) -> TagFieldEntry {
        let mut first_val: Option<String> = None;
        let mut mixed = false;
        for (i, t) in tracks.iter().enumerate() {
            let sep = if TagMap::is_multi_value_key(key) {
                "; "
            } else {
                ", "
            };
            let v = t.tags.joined(key, sep).unwrap_or_default();
            if i == 0 {
                first_val = Some(v);
            } else if first_val.as_deref() != Some(v.as_str()) {
                mixed = true;
                break;
            }
        }
        TagFieldEntry {
            key: key.to_string(),
            label: label.to_string(),
            value: if mixed {
                String::new()
            } else {
                first_val.unwrap_or_default()
            },
            mixed,
            changed: false,
            is_custom,
            removed: false,
        }
    }

    pub(crate) fn add_custom_field(&mut self) {
        let key = TagMap::normalize_key(&self.new_key);
        if key.is_empty() {
            return;
        }
        if let Some(existing) = self.fields.iter_mut().find(|f| f.key == key) {
            existing.value = self.new_value.clone();
            existing.mixed = false;
            existing.changed = true;
            existing.removed = false;
        } else {
            self.fields.push(TagFieldEntry {
                label: key.clone(),
                key,
                value: self.new_value.clone(),
                mixed: false,
                changed: true,
                is_custom: true,
                removed: false,
            });
        }
        self.new_key.clear();
        self.new_value.clear();
        self.dirty = true;
    }

    pub(crate) fn apply_to_tag_map(&self, tags: &mut TagMap) {
        for f in &self.fields {
            if f.removed {
                tags.set_multi(&f.key, "");
            } else if f.changed {
                tags.set_multi(&f.key, f.value.trim());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rb_core::{AudioProperties, ReplayGainInfo};
    use std::path::PathBuf;

    #[test]
    fn tag_edit_draft_preserves_and_updates_multi_value_tags() {
        let mut tags = TagMap::new();
        tags.set_multi("ARTIST", "Artist1; Artist2");
        tags.set_single("ALBUM", "Split EP");
        let t = Track {
            id: TrackId(10),
            path: PathBuf::from("/music/10.flac"),
            subsong_index: None,
            start_ms: None,
            end_ms: None,
            file_size: 100,
            modified_unix_secs: 0,
            added_unix_secs: 0,
            last_played_unix_secs: None,
            audio: AudioProperties::default(),
            replay_gain: ReplayGainInfo::default(),
            tags,
            rating: None,
            play_count: 0,
            in_library: true,
        };

        let mut draft = TagEditDraft::from_tracks(std::slice::from_ref(&t));
        let artist_entry = draft.fields.iter_mut().find(|f| f.key == "ARTIST").unwrap();
        assert_eq!(artist_entry.value, "Artist1; Artist2");
        artist_entry.value = "Artist1; Artist2; Artist3".into();
        artist_entry.changed = true;
        let mut updated = t.tags;
        draft.apply_to_tag_map(&mut updated);
        assert_eq!(updated.get_all("ARTIST"), ["Artist1", "Artist2", "Artist3"]);
    }

    #[test]
    fn batch_tag_draft_overwrites_only_modified_field_across_tracks() {
        let make_track = |id: i64, title: &str, genre: &str| {
            let mut tags = TagMap::new();
            tags.set_single("TITLE", title.to_string());
            tags.set_single("GENRE", genre.to_string());
            Track {
                id: TrackId(id),
                path: PathBuf::from(format!("/music/{id}.flac")),
                subsong_index: None,
                start_ms: None,
                end_ms: None,
                file_size: 100,
                modified_unix_secs: 0,
                added_unix_secs: 0,
                last_played_unix_secs: None,
                audio: AudioProperties::default(),
                replay_gain: ReplayGainInfo::default(),
                tags,
                rating: None,
                play_count: 0,
                in_library: true,
            }
        };

        let mut tracks = vec![
            make_track(1, "Track A", "House"),
            make_track(2, "Track B", "Techno"),
            make_track(3, "Track C", "Ambient"),
        ];
        let mut draft = TagEditDraft::from_tracks(&tracks);
        let genre = draft.fields.iter().find(|f| f.key == "GENRE").unwrap();
        assert!(genre.mixed);
        assert_eq!(genre.value, "");

        let genre_mut = draft.fields.iter_mut().find(|f| f.key == "GENRE").unwrap();
        genre_mut.value = "Electronic".into();
        genre_mut.mixed = false;
        genre_mut.changed = true;

        for t in &mut tracks {
            draft.apply_to_tag_map(&mut t.tags);
        }

        assert_eq!(tracks[0].tags.get_first("GENRE"), Some("Electronic"));
        assert_eq!(tracks[1].tags.get_first("GENRE"), Some("Electronic"));
        assert_eq!(tracks[2].tags.get_first("GENRE"), Some("Electronic"));
        assert_eq!(tracks[0].tags.get_first("TITLE"), Some("Track A"));
        assert_eq!(tracks[1].tags.get_first("TITLE"), Some("Track B"));
        assert_eq!(tracks[2].tags.get_first("TITLE"), Some("Track C"));
    }
}
