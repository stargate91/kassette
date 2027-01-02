use rb_audio::dsp::ParametricFilterKind;
use rb_audio::{DitherMode, DownmixMode, DspKind};
use rb_core::PlaybackOrder;
use rb_services::ytdlp::{YtdlpAudioFormat, YtdlpVideoQuality};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
#[cfg(test)]
use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use tracing::error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Locale {
    #[default]
    En,
    Hu,
    De,
    Fr,
    Es,
    Pt,
    It,
    Pl,
    Cs,
    Ro,
    Ru,
    Uk,
    Ja,
    Zh,
    Ko,
}

impl Locale {
    pub const ALL: &'static [Self] = &[
        Self::En,
        Self::Hu,
        Self::De,
        Self::Fr,
        Self::Es,
        Self::Pt,
        Self::It,
        Self::Pl,
        Self::Cs,
        Self::Ro,
        Self::Ru,
        Self::Uk,
        Self::Ja,
        Self::Zh,
        Self::Ko,
    ];

    pub const fn code(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Hu => "hu",
            Self::De => "de",
            Self::Fr => "fr",
            Self::Es => "es",
            Self::Pt => "pt",
            Self::It => "it",
            Self::Pl => "pl",
            Self::Cs => "cs",
            Self::Ro => "ro",
            Self::Ru => "ru",
            Self::Uk => "uk",
            Self::Ja => "ja",
            Self::Zh => "zh",
            Self::Ko => "ko",
        }
    }

    pub const fn native_name(self) -> &'static str {
        match self {
            Self::En => "English",
            Self::Hu => "Magyar",
            Self::De => "Deutsch",
            Self::Fr => "Français",
            Self::Es => "Español",
            Self::Pt => "Português",
            Self::It => "Italiano",
            Self::Pl => "Polski",
            Self::Cs => "Čeština",
            Self::Ro => "Română",
            Self::Ru => "Русский",
            Self::Uk => "Українська",
            Self::Ja => "日本語",
            Self::Zh => "简体中文",
            Self::Ko => "한국어",
        }
    }

    const fn index(self) -> usize {
        match self {
            Self::En => 0,
            Self::Hu => 1,
            Self::De => 2,
            Self::Fr => 3,
            Self::Es => 4,
            Self::Pt => 5,
            Self::It => 6,
            Self::Pl => 7,
            Self::Cs => 8,
            Self::Ro => 9,
            Self::Ru => 10,
            Self::Uk => 11,
            Self::Ja => 12,
            Self::Zh => 13,
            Self::Ko => 14,
        }
    }

    fn from_index(idx: usize) -> Self {
        Self::ALL.get(idx).copied().unwrap_or(Self::En)
    }

    fn json_source(self) -> &'static str {
        match self {
            Self::En => include_str!("../locales/en.json"),
            Self::Hu => include_str!("../locales/hu.json"),
            Self::De => include_str!("../locales/de.json"),
            Self::Fr => include_str!("../locales/fr.json"),
            Self::Es => include_str!("../locales/es.json"),
            Self::Pt => include_str!("../locales/pt.json"),
            Self::It => include_str!("../locales/it.json"),
            Self::Pl => include_str!("../locales/pl.json"),
            Self::Cs => include_str!("../locales/cs.json"),
            Self::Ro => include_str!("../locales/ro.json"),
            Self::Ru => include_str!("../locales/ru.json"),
            Self::Uk => include_str!("../locales/uk.json"),
            Self::Ja => include_str!("../locales/ja.json"),
            Self::Zh => include_str!("../locales/zh.json"),
            Self::Ko => include_str!("../locales/ko.json"),
        }
    }
}

struct LocaleCatalog {
    entries: HashMap<&'static str, &'static str>,
}

impl LocaleCatalog {
    fn from_json(raw: &str, label: &str) -> Self {
        let root: Value = serde_json::from_str(raw)
            .unwrap_or_else(|e| panic!("Invalid i18n JSON for '{label}': {e}"));
        let mut entries = HashMap::new();
        flatten_json("", &root, &mut entries, label);
        Self { entries }
    }

    fn get(&self, key: &str) -> Option<&'static str> {
        self.entries.get(key).copied()
    }
}

fn flatten_json(
    prefix: &str,
    val: &Value,
    out: &mut HashMap<&'static str, &'static str>,
    locale_label: &str,
) {
    match val {
        Value::Object(map) => {
            for (k, v) in map {
                let full_key = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                flatten_json(&full_key, v, out, locale_label);
            }
        }
        Value::String(s) => {
            let key_static: &'static str = Box::leak(prefix.to_string().into_boxed_str());
            let val_static: &'static str = Box::leak(s.clone().into_boxed_str());
            if out.insert(key_static, val_static).is_some() {
                panic!("Duplicate i18n key '{prefix}' in '{locale_label}'");
            }
        }
        other => {
            panic!("Invalid non-string leaf at i18n key '{prefix}' in '{locale_label}': {other}");
        }
    }
}

static EN_CATALOG: LazyLock<LocaleCatalog> =
    LazyLock::new(|| LocaleCatalog::from_json(Locale::En.json_source(), "en"));

static HU_CATALOG: LazyLock<LocaleCatalog> =
    LazyLock::new(|| LocaleCatalog::from_json(Locale::Hu.json_source(), "hu"));

static DE_CATALOG: LazyLock<LocaleCatalog> =
    LazyLock::new(|| LocaleCatalog::from_json(Locale::De.json_source(), "de"));

static FR_CATALOG: LazyLock<LocaleCatalog> =
    LazyLock::new(|| LocaleCatalog::from_json(Locale::Fr.json_source(), "fr"));

static ES_CATALOG: LazyLock<LocaleCatalog> =
    LazyLock::new(|| LocaleCatalog::from_json(Locale::Es.json_source(), "es"));

static PT_CATALOG: LazyLock<LocaleCatalog> =
    LazyLock::new(|| LocaleCatalog::from_json(Locale::Pt.json_source(), "pt"));

static IT_CATALOG: LazyLock<LocaleCatalog> =
    LazyLock::new(|| LocaleCatalog::from_json(Locale::It.json_source(), "it"));

static PL_CATALOG: LazyLock<LocaleCatalog> =
    LazyLock::new(|| LocaleCatalog::from_json(Locale::Pl.json_source(), "pl"));

static CS_CATALOG: LazyLock<LocaleCatalog> =
    LazyLock::new(|| LocaleCatalog::from_json(Locale::Cs.json_source(), "cs"));

static RO_CATALOG: LazyLock<LocaleCatalog> =
    LazyLock::new(|| LocaleCatalog::from_json(Locale::Ro.json_source(), "ro"));

static RU_CATALOG: LazyLock<LocaleCatalog> =
    LazyLock::new(|| LocaleCatalog::from_json(Locale::Ru.json_source(), "ru"));

static UK_CATALOG: LazyLock<LocaleCatalog> =
    LazyLock::new(|| LocaleCatalog::from_json(Locale::Uk.json_source(), "uk"));

static JA_CATALOG: LazyLock<LocaleCatalog> =
    LazyLock::new(|| LocaleCatalog::from_json(Locale::Ja.json_source(), "ja"));

static ZH_CATALOG: LazyLock<LocaleCatalog> =
    LazyLock::new(|| LocaleCatalog::from_json(Locale::Zh.json_source(), "zh"));

static KO_CATALOG: LazyLock<LocaleCatalog> =
    LazyLock::new(|| LocaleCatalog::from_json(Locale::Ko.json_source(), "ko"));

static ACTIVE_LOCALE_IDX: AtomicUsize = AtomicUsize::new(0);

fn catalog_for(locale: Locale) -> &'static LocaleCatalog {
    match locale {
        Locale::En => &EN_CATALOG,
        Locale::Hu => &HU_CATALOG,
        Locale::De => &DE_CATALOG,
        Locale::Fr => &FR_CATALOG,
        Locale::Es => &ES_CATALOG,
        Locale::Pt => &PT_CATALOG,
        Locale::It => &IT_CATALOG,
        Locale::Pl => &PL_CATALOG,
        Locale::Cs => &CS_CATALOG,
        Locale::Ro => &RO_CATALOG,
        Locale::Ru => &RU_CATALOG,
        Locale::Uk => &UK_CATALOG,
        Locale::Ja => &JA_CATALOG,
        Locale::Zh => &ZH_CATALOG,
        Locale::Ko => &KO_CATALOG,
    }
}

/// Returns the currently active UI locale.
pub fn active_locale() -> Locale {
    Locale::from_index(ACTIVE_LOCALE_IDX.load(Ordering::Acquire))
}

/// Switches the active UI locale immediately without requiring a restart.
pub fn set_active_locale(locale: Locale) {
    // Eagerly initialize English fallback / target catalog before exposing the new index.
    let _ = catalog_for(locale);
    ACTIVE_LOCALE_IDX.store(locale.index(), Ordering::Release);
}

/// Looks up a static localized UI string by dotted key (falling back to English, then key).
pub(crate) fn t(key: &str) -> &'static str {
    let locale = active_locale();
    if let Some(s) = catalog_for(locale).get(key) {
        return s;
    }
    if locale != Locale::En
        && let Some(en) = EN_CATALOG.get(key)
    {
        return en;
    }
    error!("Missing i18n key '{key}'");
    debug_assert!(false, "Missing i18n key '{key}'");
    static MISSING_CACHE: LazyLock<std::sync::Mutex<HashMap<String, &'static str>>> =
        LazyLock::new(|| std::sync::Mutex::new(HashMap::new()));
    let mut cache = MISSING_CACHE.lock().expect("i18n missing cache poisoned");
    if let Some(&cached) = cache.get(key) {
        return cached;
    }
    let leaked: &'static str = Box::leak(key.to_string().into_boxed_str());
    cache.insert(key.to_string(), leaked);
    leaked
}

/// Looks up a localized UI template string and interpolates `{name}` placeholders in one pass.
pub(crate) fn tf(key: &str, args: &[(&str, &str)]) -> String {
    format_template(t(key), args)
}

fn format_template(template: &str, args: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len() + args.len() * 8);
    let mut rest = template;
    while let Some(open_idx) = rest.find('{') {
        out.push_str(&rest[..open_idx]);
        let after_open = &rest[open_idx + 1..];
        if let Some(close_idx) = after_open.find('}') {
            let name = &after_open[..close_idx];
            if let Some((_, val)) = args.iter().find(|&&(k, _)| k == name) {
                out.push_str(val);
            } else {
                out.push('{');
                out.push_str(name);
                out.push('}');
            }
            rest = &after_open[close_idx + 1..];
        } else {
            out.push_str(&rest[open_idx..]);
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    out
}

pub(crate) fn playback_order_label(order: PlaybackOrder) -> &'static str {
    match order {
        PlaybackOrder::Default => t("enums.playback_order_default"),
        PlaybackOrder::RepeatPlaylist => t("enums.playback_order_repeat_playlist"),
        PlaybackOrder::RepeatTrack => t("enums.playback_order_repeat_track"),
        PlaybackOrder::Random => t("enums.playback_order_random"),
        PlaybackOrder::ShuffleTracks => t("enums.playback_order_shuffle_tracks"),
        PlaybackOrder::ShuffleAlbums => t("enums.playback_order_shuffle_albums"),
        PlaybackOrder::ShuffleFolders => t("enums.playback_order_shuffle_folders"),
    }
}

pub(crate) fn dither_mode_label(mode: DitherMode) -> &'static str {
    match mode {
        DitherMode::Off => t("enums.dither_off"),
        DitherMode::Tpdf => t("enums.dither_tpdf"),
        DitherMode::Shaped => t("enums.dither_shaped"),
    }
}

pub(crate) fn downmix_mode_label(mode: DownmixMode) -> &'static str {
    match mode {
        DownmixMode::Off => t("enums.downmix_off"),
        DownmixMode::MonoFold => t("enums.downmix_mono"),
        DownmixMode::SwapChannels => t("enums.downmix_swap"),
    }
}

pub(crate) fn dsp_kind_label(kind: DspKind) -> &'static str {
    match kind {
        DspKind::Crossfeed => t("enums.dsp_crossfeed"),
        DspKind::Equalizer => t("enums.dsp_equalizer"),
        DspKind::ParametricEq => t("enums.dsp_peq"),
        DspKind::SkipSilence => t("enums.dsp_skip_silence"),
        DspKind::Downmix => t("enums.dsp_downmix"),
        DspKind::Limiter => t("enums.dsp_limiter"),
    }
}

pub(crate) fn peq_filter_kind_label(kind: ParametricFilterKind) -> &'static str {
    match kind {
        ParametricFilterKind::Peaking => t("enums.peq_pk"),
        ParametricFilterKind::LowShelf => t("enums.peq_ls"),
        ParametricFilterKind::HighShelf => t("enums.peq_hs"),
    }
}

pub(crate) fn ytdlp_quality_label(q: YtdlpVideoQuality) -> &'static str {
    match q {
        YtdlpVideoQuality::Q1440p => t("enums.yt_quality_1440"),
        YtdlpVideoQuality::Q1080p => t("enums.yt_quality_1080"),
        YtdlpVideoQuality::Q720p => t("enums.yt_quality_720"),
        YtdlpVideoQuality::Q480p => t("enums.yt_quality_480"),
    }
}

pub(crate) fn ytdlp_audio_format_label(fmt: YtdlpAudioFormat) -> &'static str {
    match fmt {
        YtdlpAudioFormat::Mp3 => t("enums.yt_audio_mp3"),
        YtdlpAudioFormat::Opus => t("enums.yt_audio_opus"),
        YtdlpAudioFormat::M4a => t("enums.yt_audio_m4a"),
        YtdlpAudioFormat::Flac => t("enums.yt_audio_flac"),
        YtdlpAudioFormat::Wav => t("enums.yt_audio_wav"),
    }
}

pub(crate) fn plural_count_noun(count: usize, singular_key: &str, plural_key: &str) -> String {
    let noun = if count == 1 {
        t(singular_key)
    } else {
        t(plural_key)
    };
    format!("{count} {noun}")
}

#[cfg(test)]
fn collect_placeholders(text: &str) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    let mut rest = text;
    while let Some(open_idx) = rest.find('{') {
        let after = &rest[open_idx + 1..];
        if let Some(close_idx) = after.find('}') {
            let name = &after[..close_idx];
            if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                set.insert(name.to_string());
            }
            rest = &after[close_idx + 1..];
        } else {
            break;
        }
    }
    set
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn extract_quoted_first_arg(after_call: &str) -> Option<String> {
        let trimmed = after_call.trim_start();
        if !trimmed.starts_with('"') {
            return None;
        }
        let mut out = String::new();
        let mut escaped = false;
        for ch in trimmed[1..].chars() {
            if escaped {
                out.push(ch);
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                return Some(out);
            } else {
                out.push(ch);
            }
        }
        None
    }

    fn collect_rs_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_dir() {
                if p.file_name().and_then(|s| s.to_str()) == Some("gherkin_e2e_tests") {
                    continue;
                }
                collect_rs_files(&p, out);
            } else if p.extension().and_then(|e| e.to_str()) == Some("rs")
                && !p
                    .file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|n| n.ends_with("_tests.rs"))
            {
                out.push(p);
            }
        }
    }

    #[test]
    fn en_catalog_parses_and_has_no_empty_entries() {
        assert!(!EN_CATALOG.entries.is_empty());
        for (&k, &v) in &EN_CATALOG.entries {
            assert!(!k.trim().is_empty(), "empty i18n key");
            assert!(!v.is_empty(), "empty i18n value for key '{k}'");
        }
    }

    #[test]
    fn template_formatting_replaces_placeholders_in_single_pass() {
        let s = format_template("{artist} - {title} ({count})", &[
            ("artist", "A {title} B"),
            ("title", "Track"),
            ("count", "2"),
        ]);
        assert_eq!(s, "A {title} B - Track (2)");
    }

    #[test]
    fn all_locales_match_english_keys_and_placeholders() {
        let en_flat: BTreeMap<&str, &str> = EN_CATALOG
            .entries
            .iter()
            .map(|(&k, &v)| (k, v))
            .collect();
        for &loc in Locale::ALL {
            let cat = catalog_for(loc);
            for (&k, &en_val) in &en_flat {
                let val = cat.get(k).unwrap_or_else(|| {
                    panic!("Locale '{}' is missing key '{k}'", loc.code())
                });
                assert_eq!(
                    collect_placeholders(val),
                    collect_placeholders(en_val),
                    "Placeholder mismatch for key '{k}' in locale '{}'",
                    loc.code()
                );
            }
            for &k in cat.entries.keys() {
                assert!(
                    en_flat.contains_key(k),
                    "Locale '{}' has unknown key '{k}' not present in en.json",
                    loc.code()
                );
            }
        }
    }

    #[test]
    fn all_ui_source_i18n_keys_exist_in_en_json() {
        let src_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        collect_rs_files(&src_root, &mut files);
        assert!(!files.is_empty());

        let mut missing = Vec::new();
        for path in files {
            let txt = std::fs::read_to_string(&path).expect("read source file");
            let prod_txt = txt.split("#[cfg(test)]").next().unwrap_or(&txt);
            for prefix in ["t(", "tf("] {
                let mut search_from = 0;
                while let Some(rel_idx) = prod_txt[search_from..].find(prefix) {
                    let abs_idx = search_from + rel_idx;
                    let valid_boundary = abs_idx == 0
                        || !prod_txt[..abs_idx]
                            .chars()
                            .next_back()
                            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.');
                    if valid_boundary
                        && let Some(key) =
                            extract_quoted_first_arg(&prod_txt[abs_idx + prefix.len()..])
                        && EN_CATALOG.get(&key).is_none()
                    {
                        missing.push(format!("{}: '{key}'", path.display()));
                    }
                    search_from = abs_idx + prefix.len();
                }
            }
        }
        assert!(
            missing.is_empty(),
            "Missing i18n keys in crates/rb-ui/locales/en.json:\n{}",
            missing.join("\n")
        );
    }
}

