use std::time::Duration;

pub fn build_http_agent(timeout: Duration, user_agent: &str) -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .timeout_connect(Some(Duration::from_secs(4)))
        .user_agent(user_agent)
        .tls_config(tls)
        .build()
        .new_agent()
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

