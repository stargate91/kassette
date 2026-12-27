use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Thread-safe minimum-interval rate limiter for outbound API clients.
pub struct ApiRateLimiter {
    min_interval: Duration,
    next_allowed_at: Mutex<Option<Instant>>,
}

impl ApiRateLimiter {
    pub const fn new(min_interval: Duration) -> Self {
        Self {
            min_interval,
            next_allowed_at: Mutex::new(None),
        }
    }

    /// Blocks until the next request slot is available, reserving the subsequent slot atomically.
    pub fn wait(&self) {
        let sleep_for = {
            let mut guard = self
                .next_allowed_at
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let now = Instant::now();
            let allowed = guard.map_or(now, |next| next.max(now));
            *guard = Some(allowed + self.min_interval);
            allowed.saturating_duration_since(now)
        };
        if !sleep_for.is_zero() {
            std::thread::sleep(sleep_for);
        }
    }
}

fn build_agent_with_status_policy(
    timeout: Duration,
    user_agent: &str,
    http_status_as_error: bool,
) -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .timeout_connect(Some(Duration::from_secs(4)))
        .user_agent(user_agent)
        .tls_config(tls)
        .http_status_as_error(http_status_as_error)
        .build()
        .new_agent()
}

pub fn build_http_agent(timeout: Duration, user_agent: &str) -> ureq::Agent {
    build_agent_with_status_policy(timeout, user_agent, true)
}

pub fn build_http_agent_raw(timeout: Duration, user_agent: &str) -> ureq::Agent {
    build_agent_with_status_policy(timeout, user_agent, false)
}

pub fn url_encode_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char);
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_agent_explicitly_selects_native_tls_provider() {
        let agent = build_http_agent(Duration::from_secs(5), "KassetteTest/0.1");
        assert_eq!(
            agent.config().tls_config().provider(),
            ureq::tls::TlsProvider::NativeTls
        );
        assert!(matches!(
            agent.config().tls_config().root_certs(),
            ureq::tls::RootCerts::PlatformVerifier
        ));
    }

    #[test]
    fn url_encode_component_encodes_spaces_and_reserved_bytes() {
        assert_eq!(url_encode_component("A & B/C"), "A%20%26%20B%2FC");
        assert_eq!(url_encode_component("azAZ09-_~."), "azAZ09-_~.");
    }
}

