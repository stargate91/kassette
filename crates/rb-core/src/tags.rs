use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Case-insensitive multi-value metadata tag store (foobar2000 style).
/// Keys are normalized to ASCII uppercase.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TagMap {
    fields: BTreeMap<String, Vec<String>>,
}

impl TagMap {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn normalize_key(key: &str) -> String {
        key.trim().to_ascii_uppercase()
    }

    fn normalize_key_cow(key: &str) -> std::borrow::Cow<'_, str> {
        let trimmed = key.trim();
        if trimmed.bytes().all(|b| !b.is_ascii_lowercase()) {
            std::borrow::Cow::Borrowed(trimmed)
        } else {
            std::borrow::Cow::Owned(trimmed.to_ascii_uppercase())
        }
    }

    pub fn is_multi_value_key(key: &str) -> bool {
        let k = Self::normalize_key_cow(key);
        matches!(
            k.as_ref(),
            "ARTIST"
                | "ALBUM ARTIST"
                | "ALBUMARTIST"
                | "GENRE"
                | "COMPOSER"
                | "PERFORMER"
                | "CONDUCTOR"
                | "PRODUCER"
                | "REMIXER"
                | "STYLE"
                | "MOOD"
                | "MUSICBRAINZ_ARTISTID"
                | "MUSICBRAINZ_ALBUMARTISTID"
                | "ISRC"
        )
    }

    pub fn split_multi_value_iter(raw: &str) -> impl Iterator<Item = &str> {
        raw.split([';', '\0'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    pub fn split_multi_value(raw: &str) -> Vec<String> {
        Self::split_multi_value_iter(raw)
            .map(str::to_string)
            .collect()
    }

    pub fn add(&mut self, key: impl AsRef<str>, value: impl Into<String>) {
        let val = value.into();
        if val.is_empty() {
            return;
        }
        let k = Self::normalize_key(key.as_ref());
        self.fields.entry(k).or_default().push(val);
    }

    /// Adds tag value(s), splitting `;`/`\0` for multi-value keys (such as ARTIST/GENRE) without duplicates.
    pub fn add_multi(&mut self, key: impl AsRef<str>, value: &str) {
        let k = Self::normalize_key_cow(key.as_ref());
        if Self::is_multi_value_key(&k) {
            let mut parts = Self::split_multi_value_iter(value).peekable();
            if parts.peek().is_none() {
                return;
            }
            let entry = if let Some(v) = self.fields.get_mut(k.as_ref()) {
                v
            } else {
                self.fields.entry(k.into_owned()).or_default()
            };
            for part in parts {
                if !entry.iter().any(|existing| existing == part) {
                    entry.push(part.to_string());
                }
            }
        } else {
            self.add(k.as_ref(), value);
        }
    }

    pub fn set_single(&mut self, key: impl AsRef<str>, value: impl Into<String>) {
        let k = Self::normalize_key(key.as_ref());
        let val = value.into();
        if val.is_empty() {
            self.fields.remove(&k);
        } else {
            self.fields.insert(k, vec![val]);
        }
    }

    /// Replaces tag key from an edited UI string, splitting `;`/`\0` for multi-value keys.
    pub fn set_multi(&mut self, key: impl AsRef<str>, raw_value: &str) {
        let k = Self::normalize_key(key.as_ref());
        let trimmed = raw_value.trim();
        if trimmed.is_empty() {
            self.fields.remove(&k);
            return;
        }
        if Self::is_multi_value_key(&k) {
            let mut deduped = Vec::new();
            for part in Self::split_multi_value(trimmed) {
                if !deduped.contains(&part) {
                    deduped.push(part);
                }
            }
            if deduped.is_empty() {
                self.fields.remove(&k);
            } else {
                self.fields.insert(k, deduped);
            }
        } else {
            self.fields.insert(k, vec![trimmed.to_string()]);
        }
    }

    pub fn get_first(&self, key: &str) -> Option<&str> {
        let k = Self::normalize_key_cow(key);
        self.fields
            .get(k.as_ref())
            .and_then(|vals| vals.first())
            .map(String::as_str)
    }

    pub fn get_all(&self, key: &str) -> &[String] {
        let k = Self::normalize_key_cow(key);
        self.fields.get(k.as_ref()).map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn joined(&self, key: &str, sep: &str) -> Option<String> {
        let vals = self.get_all(key);
        if vals.is_empty() {
            None
        } else {
            Some(vals.join(sep))
        }
    }

    pub fn joined_cow(&self, key: &str, sep: &str) -> Option<std::borrow::Cow<'_, str>> {
        let vals = self.get_all(key);
        match vals {
            [] => None,
            [single] => Some(std::borrow::Cow::Borrowed(single.as_str())),
            _ => Some(std::borrow::Cow::Owned(vals.join(sep))),
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &[String])> {
        self.fields.iter().map(|(k, v)| (k.as_str(), v.as_slice()))
    }

    pub fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::borrow::Cow;

    #[test]
    fn tag_map_add_multi_deduplicates_and_joined_cow_borrows_single() {
        let mut tags = TagMap::new();
        tags.add_multi("ARTIST", "  ; ");
        assert!(tags.is_empty());

        tags.add_multi("artist", "Aphex Twin; ");
        assert!(matches!(tags.joined_cow("ARTIST", ", "), Some(Cow::Borrowed("Aphex Twin"))));

        tags.add_multi("ARTIST", "Aphex Twin; Squarepusher");
        assert_eq!(tags.get_all("ARTIST"), &["Aphex Twin", "Squarepusher"]);
        assert!(matches!(
            tags.joined_cow("ARTIST", ", "),
            Some(Cow::Owned(ref s)) if s == "Aphex Twin, Squarepusher"
        ));
    }
}

