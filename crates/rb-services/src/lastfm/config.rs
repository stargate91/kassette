use serde::{Deserialize, Serialize};
use std::path::Path;

const COMPILE_TIME_API_KEY: Option<&str> = option_env!("KASSETTE_LASTFM_API_KEY");
const COMPILE_TIME_API_SECRET: Option<&str> = option_env!("KASSETTE_LASTFM_API_SECRET");

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct LastfmConfig {
    pub enabled: bool,
    pub send_now_playing: bool,
    pub scrobble_radio: bool,
    pub threshold_pct: u8,
    pub ignored_path_patterns: String,
    pub username: Option<String>,
    pub session_key: Option<String>,
    pub custom_api_key: String,
    pub custom_api_secret: String,
}

impl Default for LastfmConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            send_now_playing: true,
            scrobble_radio: true,
            threshold_pct: 50,
            ignored_path_patterns: String::new(),
            username: None,
            session_key: None,
            custom_api_key: String::new(),
            custom_api_secret: String::new(),
        }
    }
}

impl LastfmConfig {
    pub fn has_compile_time_keys() -> bool {
        COMPILE_TIME_API_KEY.is_some_and(|s| !s.trim().is_empty())
            && COMPILE_TIME_API_SECRET.is_some_and(|s| !s.trim().is_empty())
    }

    pub fn resolve_api_pair(&self) -> Option<(String, String)> {
        let k = self.custom_api_key.trim();
        let s = self.custom_api_secret.trim();
        if !k.is_empty() || !s.is_empty() {
            return (!k.is_empty() && !s.is_empty()).then(|| (k.to_string(), s.to_string()));
        }
        let ck = COMPILE_TIME_API_KEY?.trim();
        let cs = COMPILE_TIME_API_SECRET?.trim();
        if !ck.is_empty() && !cs.is_empty() {
            Some((ck.to_string(), cs.to_string()))
        } else {
            None
        }
    }

    pub fn resolve_session(&self) -> Option<LastfmCredentials> {
        let (api_key, api_secret) = self.resolve_api_pair()?;
        let session_key = self
            .session_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())?
            .to_string();
        Some(LastfmCredentials {
            api_key,
            api_secret,
            session_key,
        })
    }

    pub fn is_connected(&self) -> bool {
        self.resolve_session().is_some()
    }

    pub fn is_path_ignored(&self, path: &Path) -> bool {
        if self.ignored_path_patterns.trim().is_empty() {
            return false;
        }
        let norm_path = path.to_string_lossy().to_ascii_lowercase().replace('\\', "/");
        self.ignored_path_patterns
            .split([',', ';', '\n'])
            .map(|p| p.trim().to_ascii_lowercase().replace('\\', "/"))
            .filter(|p| !p.is_empty())
            .any(|pat| {
                if pat.contains('*') || pat.contains('?') {
                    glob_match(&pat, &norm_path)
                } else {
                    norm_path.contains(&pat)
                }
            })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LastfmCredentials {
    pub api_key: String,
    pub api_secret: String,
    pub session_key: String,
}

fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0_usize, 0_usize);
    let (mut star_pi, mut star_ti) = (None::<usize>, 0_usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_pi = Some(pi);
            star_ti = ti;
            pi += 1;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignored_path_patterns_support_substrings_and_globs() {
        let cfg = LastfmConfig {
            ignored_path_patterns: "*/podcasts/*, temp_mix; *.wav".into(),
            ..Default::default()
        };
        assert!(cfg.is_path_ignored(Path::new("/music/podcasts/ep01.mp3")));
        assert!(cfg.is_path_ignored(Path::new(r"D:\Audio\temp_mix\demo.flac")));
        assert!(cfg.is_path_ignored(Path::new("/music/sketch.wav")));
        assert!(!cfg.is_path_ignored(Path::new("/music/albums/track.flac")));
    }
}

