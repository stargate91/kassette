use serde::de::{MapAccess, Visitor};
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::borrow::{Borrow, Cow};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::ops::Deref;
use std::sync::{Arc, OnceLock};

const MAX_INTERNED_VALUE_LEN: usize = 128;

const STANDARD_TAG_KEYS: &[&str] = &[
    "TITLE",
    "ARTIST",
    "ALBUM",
    "ALBUM ARTIST",
    "ALBUMARTIST",
    "GENRE",
    "DATE",
    "YEAR",
    "TRACKNUMBER",
    "TOTALTRACKS",
    "TRACKTOTAL",
    "DISCNUMBER",
    "TOTALDISCS",
    "DISCTOTAL",
    "DISCSUBTITLE",
    "COMPOSER",
    "PERFORMER",
    "CONDUCTOR",
    "PRODUCER",
    "REMIXER",
    "COMMENT",
    "DESCRIPTION",
    "LYRICS",
    "UNSYNCEDLYRICS",
    "STYLE",
    "MOOD",
    "PUBLISHER",
    "LABEL",
    "ORGANIZATION",
    "ISRC",
    "BARCODE",
    "CATALOGNUMBER",
    "COMPILATION",
    "REPLAYGAIN_TRACK_GAIN",
    "REPLAYGAIN_TRACK_PEAK",
    "REPLAYGAIN_ALBUM_GAIN",
    "REPLAYGAIN_ALBUM_PEAK",
    "MUSICBRAINZ_ARTISTID",
    "MUSICBRAINZ_ALBUMARTISTID",
    "MUSICBRAINZ_ALBUMID",
    "MUSICBRAINZ_TRACKID",
    "MUSICBRAINZ_RELEASEGROUPID",
];

fn standard_key_table() -> &'static HashMap<&'static str, TagStr> {
    static TABLE: OnceLock<HashMap<&'static str, TagStr>> = OnceLock::new();
    TABLE.get_or_init(|| {
        STANDARD_TAG_KEYS
            .iter()
            .map(|&k| (k, TagStr(Arc::from(k))))
            .collect()
    })
}

/// Shared immutable UTF-8 string backing tag keys and values (`Arc<str>`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct TagStr(Arc<str>);

impl TagStr {
    pub fn new(s: &str) -> Self {
        Self(Arc::from(s))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Deref for TagStr {
    type Target = str;

    fn deref(&self) -> &str {
        &self.0
    }
}

impl AsRef<str> for TagStr {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl Borrow<str> for TagStr {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for TagStr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl PartialEq<str> for TagStr {
    fn eq(&self, other: &str) -> bool {
        self.0.as_ref() == other
    }
}

impl PartialEq<&str> for TagStr {
    fn eq(&self, other: &&str) -> bool {
        self.0.as_ref() == *other
    }
}

impl PartialEq<String> for TagStr {
    fn eq(&self, other: &String) -> bool {
        self.0.as_ref() == other.as_str()
    }
}

impl PartialEq<TagStr> for &str {
    fn eq(&self, other: &TagStr) -> bool {
        *self == other.as_str()
    }
}

impl PartialEq<TagStr> for String {
    fn eq(&self, other: &TagStr) -> bool {
        self.as_str() == other.as_str()
    }
}

impl From<&str> for TagStr {
    fn from(s: &str) -> Self {
        Self::new(s)
    }
}

impl From<String> for TagStr {
    fn from(s: String) -> Self {
        Self(Arc::from(s.into_boxed_str()))
    }
}

impl From<Arc<str>> for TagStr {
    fn from(s: Arc<str>) -> Self {
        Self(s)
    }
}

impl From<TagStr> for String {
    fn from(s: TagStr) -> Self {
        s.0.as_ref().to_owned()
    }
}

impl Serialize for TagStr {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for TagStr {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Ok(Self::from(s))
    }
}

/// Returns a globally shared `TagStr` for normalized standard tag keys, or allocates once for custom keys.
pub fn intern_tag_key(raw: &str) -> TagStr {
    let norm = TagMap::normalize_key_cow(raw);
    if let Some(shared) = standard_key_table().get(norm.as_ref()) {
        return shared.clone();
    }
    TagStr::new(norm.as_ref())
}

/// Per-batch string pool used when loading large track collections from SQLite so identical
/// artists, albums, genres, dates, and custom keys share a single `Arc<str>` across tracks.
#[derive(Default)]
pub struct TagInterner {
    custom_keys: HashSet<TagStr>,
    values: HashSet<TagStr>,
}

impl TagInterner {
    pub fn with_capacity(values_cap: usize) -> Self {
        Self {
            custom_keys: HashSet::with_capacity(64),
            values: HashSet::with_capacity(values_cap),
        }
    }

    pub fn intern_key(&mut self, raw: &str) -> TagStr {
        let norm = TagMap::normalize_key_cow(raw);
        if let Some(shared) = standard_key_table().get(norm.as_ref()) {
            return shared.clone();
        }
        if let Some(existing) = self.custom_keys.get(norm.as_ref()) {
            return existing.clone();
        }
        let s = TagStr::new(norm.as_ref());
        self.custom_keys.insert(s.clone());
        s
    }

    pub fn intern_value(&mut self, raw: &str) -> TagStr {
        if raw.len() > MAX_INTERNED_VALUE_LEN {
            return TagStr::new(raw);
        }
        if let Some(existing) = self.values.get(raw) {
            return existing.clone();
        }
        let s = TagStr::new(raw);
        self.values.insert(s.clone());
        s
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum TagValues {
    One(TagStr),
    Many(Box<[TagStr]>),
}

impl TagValues {
    fn as_slice(&self) -> &[TagStr] {
        match self {
            Self::One(s) => std::slice::from_ref(s),
            Self::Many(slice) => slice,
        }
    }

    fn push_unique(&mut self, val: TagStr) {
        if self.as_slice().iter().any(|x| x.as_str() == val.as_str()) {
            return;
        }
        match self {
            Self::One(first) => {
                let next = [first.clone(), val];
                *self = Self::Many(Vec::from(next).into_boxed_slice());
            }
            Self::Many(slice) => {
                let mut next = Vec::with_capacity(slice.len() + 1);
                next.extend_from_slice(slice);
                next.push(val);
                *slice = next.into_boxed_slice();
            }
        }
    }
}

/// Case-insensitive multi-value metadata tag store (foobar2000 style).
///
/// Backed by a sorted flat `Vec` with inline single-value storage and shared `Arc<str>` strings
/// so large track collections avoid per-track `BTreeMap` nodes and duplicate key/value allocations.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TagMap {
    fields: Vec<(TagStr, TagValues)>,
}

impl TagMap {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn normalize_key(key: &str) -> String {
        key.trim().to_ascii_uppercase()
    }

    fn normalize_key_cow(key: &str) -> Cow<'_, str> {
        let trimmed = key.trim();
        if trimmed.bytes().all(|b| !b.is_ascii_lowercase()) {
            Cow::Borrowed(trimmed)
        } else {
            Cow::Owned(trimmed.to_ascii_uppercase())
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

    /// Shrinks internal storage to match populated entries after batch loading.
    pub fn compact(&mut self) {
        self.fields.shrink_to_fit();
    }

    fn find_slot(&self, normalized_key: &str) -> Result<usize, usize> {
        self.fields
            .binary_search_by(|(ek, _)| ek.as_str().cmp(normalized_key))
    }

    fn insert_or_append_value(&mut self, key: TagStr, val: TagStr) {
        match self.find_slot(key.as_str()) {
            Ok(idx) => self.fields[idx].1.push_unique(val),
            Err(idx) => self.fields.insert(idx, (key, TagValues::One(val))),
        }
    }

    fn set_slot(&mut self, key: TagStr, vals: TagValues) {
        match self.find_slot(key.as_str()) {
            Ok(idx) => self.fields[idx].1 = vals,
            Err(idx) => self.fields.insert(idx, (key, vals)),
        }
    }

    fn remove_slot(&mut self, normalized_key: &str) {
        if let Ok(idx) = self.find_slot(normalized_key) {
            self.fields.remove(idx);
        }
    }

    pub fn add(&mut self, key: impl AsRef<str>, value: impl Into<String>) {
        let val = value.into();
        if val.is_empty() {
            return;
        }
        let k = intern_tag_key(key.as_ref());
        let v = TagStr::from(val);
        match self.find_slot(k.as_str()) {
            Ok(idx) => match &mut self.fields[idx].1 {
                TagValues::One(first) => {
                    let next = [first.clone(), v];
                    self.fields[idx].1 = TagValues::Many(Vec::from(next).into_boxed_slice());
                }
                TagValues::Many(slice) => {
                    let mut next = Vec::with_capacity(slice.len() + 1);
                    next.extend_from_slice(slice);
                    next.push(v);
                    *slice = next.into_boxed_slice();
                }
            },
            Err(idx) => self.fields.insert(idx, (k, TagValues::One(v))),
        }
    }

    fn add_multi_impl(
        &mut self,
        key: &str,
        value: &str,
        mut interner: Option<&mut TagInterner>,
    ) {
        let k_norm = Self::normalize_key_cow(key);
        if Self::is_multi_value_key(&k_norm) {
            let mut parts = Self::split_multi_value_iter(value).peekable();
            if parts.peek().is_none() {
                return;
            }
            let key_str = match interner {
                Some(ref mut pool) => pool.intern_key(k_norm.as_ref()),
                None => intern_tag_key(k_norm.as_ref()),
            };
            for part in parts {
                let val_str = match interner {
                    Some(ref mut pool) => pool.intern_value(part),
                    None => TagStr::new(part),
                };
                self.insert_or_append_value(key_str.clone(), val_str);
            }
        } else if !value.is_empty() {
            let key_str = match interner {
                Some(ref mut pool) => pool.intern_key(k_norm.as_ref()),
                None => intern_tag_key(k_norm.as_ref()),
            };
            let val_str = match interner {
                Some(ref mut pool) => pool.intern_value(value),
                None => TagStr::new(value),
            };
            match self.find_slot(key_str.as_str()) {
                Ok(idx) => match &mut self.fields[idx].1 {
                    TagValues::One(first) => {
                        let next = [first.clone(), val_str];
                        self.fields[idx].1 = TagValues::Many(Vec::from(next).into_boxed_slice());
                    }
                    TagValues::Many(slice) => {
                        let mut next = Vec::with_capacity(slice.len() + 1);
                        next.extend_from_slice(slice);
                        next.push(val_str);
                        *slice = next.into_boxed_slice();
                    }
                },
                Err(idx) => self.fields.insert(idx, (key_str, TagValues::One(val_str))),
            }
        }
    }

    /// Adds tag value(s), splitting `;`/`\0` for multi-value keys (such as ARTIST/GENRE) without duplicates.
    pub fn add_multi(&mut self, key: impl AsRef<str>, value: &str) {
        self.add_multi_impl(key.as_ref(), value, None);
    }

    /// Same as `add_multi`, reusing interned keys and values from `interner`.
    pub fn add_multi_interned(
        &mut self,
        key: impl AsRef<str>,
        value: &str,
        interner: &mut TagInterner,
    ) {
        self.add_multi_impl(key.as_ref(), value, Some(interner));
    }

    pub fn set_single(&mut self, key: impl AsRef<str>, value: impl Into<String>) {
        let k_norm = Self::normalize_key_cow(key.as_ref());
        let val = value.into();
        if val.is_empty() {
            self.remove_slot(&k_norm);
        } else {
            let k = intern_tag_key(&k_norm);
            self.set_slot(k, TagValues::One(TagStr::from(val)));
        }
    }

    /// Replaces tag key from an edited UI string, splitting `;`/`\0` for multi-value keys.
    pub fn set_multi(&mut self, key: impl AsRef<str>, raw_value: &str) {
        let k_norm = Self::normalize_key_cow(key.as_ref());
        let trimmed = raw_value.trim();
        if trimmed.is_empty() {
            self.remove_slot(&k_norm);
            return;
        }
        let k = intern_tag_key(&k_norm);
        if Self::is_multi_value_key(&k_norm) {
            let mut deduped: Vec<TagStr> = Vec::new();
            for part in Self::split_multi_value_iter(trimmed) {
                if !deduped.iter().any(|existing| existing.as_str() == part) {
                    deduped.push(TagStr::new(part));
                }
            }
            match deduped.len() {
                0 => self.remove_slot(&k_norm),
                1 => self.set_slot(k, TagValues::One(deduped.into_iter().next().unwrap())),
                _ => self.set_slot(k, TagValues::Many(deduped.into_boxed_slice())),
            }
        } else {
            self.set_slot(k, TagValues::One(TagStr::new(trimmed)));
        }
    }

    pub fn get_first(&self, key: &str) -> Option<&str> {
        let k = Self::normalize_key_cow(key);
        let idx = self.find_slot(k.as_ref()).ok()?;
        self.fields[idx].1.as_slice().first().map(TagStr::as_str)
    }

    pub fn get_all(&self, key: &str) -> &[TagStr] {
        let k = Self::normalize_key_cow(key);
        self.find_slot(k.as_ref())
            .ok()
            .map(|idx| self.fields[idx].1.as_slice())
            .unwrap_or(&[])
    }

    pub fn join_values(vals: &[TagStr], sep: &str) -> String {
        match vals {
            [] => String::new(),
            [single] => single.as_str().to_owned(),
            _ => {
                let total_len: usize =
                    vals.iter().map(|v| v.len()).sum::<usize>() + sep.len() * (vals.len() - 1);
                let mut out = String::with_capacity(total_len);
                for (i, v) in vals.iter().enumerate() {
                    if i > 0 {
                        out.push_str(sep);
                    }
                    out.push_str(v);
                }
                out
            }
        }
    }

    pub fn joined(&self, key: &str, sep: &str) -> Option<String> {
        let vals = self.get_all(key);
        if vals.is_empty() {
            None
        } else {
            Some(Self::join_values(vals, sep))
        }
    }

    pub fn joined_cow(&self, key: &str, sep: &str) -> Option<Cow<'_, str>> {
        let vals = self.get_all(key);
        match vals {
            [] => None,
            [single] => Some(Cow::Borrowed(single.as_str())),
            _ => Some(Cow::Owned(Self::join_values(vals, sep))),
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &[TagStr])> {
        self.fields
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_slice()))
    }

    pub fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }

    /// Pushes `candidate` (trimmed) into `out` if non-empty and not already present case-insensitively.
    pub fn push_unique_ci(out: &mut Vec<String>, candidate: &str) {
        let trimmed = candidate.trim();
        if !trimmed.is_empty() && !out.iter().any(|x| x.eq_ignore_ascii_case(trimmed)) {
            out.push(trimmed.to_string());
        }
    }

    /// Evaluates `key_groups` in priority order and returns split, case-insensitively deduplicated
    /// multi-values from the first group that yields at least one non-empty entry.
    pub fn first_key_group_values_ci(&self, key_groups: &[&[&str]]) -> Vec<String> {
        let mut out = Vec::new();
        for group in key_groups {
            for &key in *group {
                for v in self.get_all(key) {
                    for part in Self::split_multi_value_iter(v) {
                        Self::push_unique_ci(&mut out, part);
                    }
                }
            }
            if !out.is_empty() {
                return out;
            }
        }
        out
    }

    /// Allocation-free counterpart to `first_key_group_values_ci`: returns `Some(true)` if the
    /// first non-empty key group contains `target` (case-insensitive), `Some(false)` if a non-empty
    /// group was found without a match, or `None` if all groups were empty.
    pub fn matches_first_key_group_ci(&self, key_groups: &[&[&str]], target: &str) -> Option<bool> {
        for group in key_groups {
            let mut found_any = false;
            for &key in *group {
                for v in self.get_all(key) {
                    for part in Self::split_multi_value_iter(v) {
                        found_any = true;
                        if part.eq_ignore_ascii_case(target) {
                            return Some(true);
                        }
                    }
                }
            }
            if found_any {
                return Some(false);
            }
        }
        None
    }
}

impl Serialize for TagMap {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.fields.len()))?;
        for (k, v) in &self.fields {
            map.serialize_entry(k.as_str(), v.as_slice())?;
        }
        map.end()
    }
}

impl<'de> Deserialize<'de> for TagMap {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct TagMapVisitor;

        impl<'de> Visitor<'de> for TagMapVisitor {
            type Value = TagMap;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a map of tag keys to string lists")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> Result<TagMap, A::Error> {
                let mut out = TagMap::new();
                while let Some((raw_k, raw_vals)) = access.next_entry::<String, Vec<String>>()? {
                    let k = intern_tag_key(&raw_k);
                    if !out.get_all(k.as_str()).is_empty() {
                        return Err(serde::de::Error::custom(format!(
                            "duplicate normalized tag key '{}' in TagMap",
                            k.as_str()
                        )));
                    }
                    let mut vals: Vec<TagStr> = raw_vals
                        .into_iter()
                        .filter(|v| !v.is_empty())
                        .map(TagStr::from)
                        .collect();
                    match vals.len() {
                        0 => {}
                        1 => out.set_slot(k, TagValues::One(vals.pop().unwrap())),
                        _ => out.set_slot(k, TagValues::Many(vals.into_boxed_slice())),
                    }
                }
                out.compact();
                Ok(out)
            }
        }

        deserializer.deserialize_map(TagMapVisitor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tag_map_add_multi_deduplicates_and_joined_cow_borrows_single() {
        let mut tags = TagMap::new();
        tags.add_multi("ARTIST", "  ; ");
        assert!(tags.is_empty());

        tags.add_multi("artist", "Aphex Twin; ");
        assert!(matches!(
            tags.joined_cow("ARTIST", ", "),
            Some(Cow::Borrowed("Aphex Twin"))
        ));

        tags.add_multi("ARTIST", "Aphex Twin; Squarepusher");
        assert_eq!(tags.get_all("ARTIST"), &["Aphex Twin", "Squarepusher"]);
        assert!(matches!(
            tags.joined_cow("ARTIST", ", "),
            Some(Cow::Owned(ref s)) if s == "Aphex Twin, Squarepusher"
        ));
    }

    #[test]
    fn first_key_group_values_and_matches_respect_priority_and_dedupe_ci() {
        let mut tags = TagMap::new();
        tags.set_multi("ALBUM ARTIST", "Various Artists");
        tags.set_multi("ARTIST", "Burial; burial; Four Tet");

        let artists =
            tags.first_key_group_values_ci(&[&["ARTIST"], &["ALBUM ARTIST", "ALBUMARTIST"]]);
        assert_eq!(artists, vec!["Burial", "Four Tet"]);
        assert_eq!(
            tags.matches_first_key_group_ci(&[&["ARTIST"], &["ALBUM ARTIST"]], "four tet"),
            Some(true)
        );
        assert_eq!(
            tags.matches_first_key_group_ci(&[&["ARTIST"], &["ALBUM ARTIST"]], "Various Artists"),
            Some(false)
        );
        assert_eq!(
            tags.matches_first_key_group_ci(&[&["COMPOSER"]], "Anyone"),
            None
        );
    }

    #[test]
    fn interner_shares_repeated_tag_keys_and_values() {
        let mut interner = TagInterner::default();
        let mut a = TagMap::new();
        let mut b = TagMap::new();
        a.add_multi_interned("ARTIST", "Boards of Canada", &mut interner);
        b.add_multi_interned("artist", "Boards of Canada", &mut interner);

        let ka = a.iter().next().unwrap().0 as *const str;
        let kb = b.iter().next().unwrap().0 as *const str;
        assert_eq!(ka, kb);

        let va = a.get_all("ARTIST")[0].as_str() as *const str;
        let vb = b.get_all("ARTIST")[0].as_str() as *const str;
        assert_eq!(va, vb);
    }
}

