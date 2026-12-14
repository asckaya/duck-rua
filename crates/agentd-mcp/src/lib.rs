pub mod catalog;
#[cfg(any(feature = "camera", feature = "llm", feature = "speech"))]
pub mod fetch;
pub mod jobs;
pub mod tools;
pub mod vision;

#[cfg(feature = "speech")]
pub mod speech;

#[cfg(feature = "llm")]
pub mod think;

#[cfg(feature = "server")]
pub mod server;

/// Names the `Host` header may carry, on top of any bare address — [`host_is_allowed`] takes an
/// IP literal as itself, so a duck reached by its own address needs nothing added here.
pub fn allowed_hosts(extra: &[String]) -> Vec<String> {
    let mut hosts = vec!["localhost".to_owned()];
    for host in extra {
        let host = host.trim();
        if !host.is_empty() && !hosts.iter().any(|known| known == host) {
            hosts.push(host.to_owned());
        }
    }
    hosts
}

pub fn host_is_allowed(header: Option<&str>, allowed: &[String]) -> bool {
    let Some(header) = header else {
        return false;
    };
    let name = header.trim();
    let name = if let Some(rest) = name.strip_prefix('[') {
        rest.split(']').next().unwrap_or(rest)
    } else {
        name.rsplit_once(':').map_or(
            name,
            |(host, port)| {
                if port.chars().all(|c| c.is_ascii_digit()) { host } else { name }
            },
        )
    };
    let name = name.trim_end_matches('.');
    if name.parse::<std::net::IpAddr>().is_ok() {
        return true;
    }
    allowed.iter().any(|known| known.eq_ignore_ascii_case(name))
}

#[cfg(test)]
mod host_tests {
    use super::*;

    fn allowed() -> Vec<String> {
        vec!["localhost".to_owned(), "127.0.0.1".to_owned(), "::1".to_owned()]
    }

    #[test]
    fn an_address_is_itself() {
        assert!(host_is_allowed(Some("192.168.1.24:8770"), &allowed()));
        assert!(host_is_allowed(Some("[fe80::1]:8770"), &allowed()));
        assert!(!host_is_allowed(Some("evil.example:8770"), &allowed()));
    }

    #[test]
    fn a_host_header_with_a_port_is_the_same_host() {
        assert!(host_is_allowed(Some("127.0.0.1:8770"), &allowed()));
        assert!(host_is_allowed(Some("localhost:8770"), &allowed()));
    }

    #[test]
    fn a_bracketed_v6_header_is_the_same_address() {
        assert!(host_is_allowed(Some("[::1]:8770"), &allowed()));
    }

    #[test]
    fn a_name_somebody_else_lives_at_is_refused() {
        assert!(!host_is_allowed(Some("duck.example:8770"), &allowed()));
    }

    #[test]
    fn no_header_at_all_is_refused() {
        assert!(!host_is_allowed(None, &allowed()));
    }
}
