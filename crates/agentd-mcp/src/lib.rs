//! The tools, and the three model-facing ways to reach them.
//!
//! Layering, enforced by what each module is allowed to import:
//!
//! - [`tools`] and [`vision`] are plain Rust over `agentd-core`. No transport, no protocol, no
//!   runtime assumptions beyond the ones the skills already have.
//! - [`catalog`] is the single written statement of what the tools are called and what they
//!   are for, as data. Everything below is a view of it.
//! - [`speech`] adds two audio endpoints, [`server`] adds `rmcp`, [`think`] adds a
//!   chat-completions client.
//!   Each is behind a feature, because `reqwest` pulls C code (`aws-lc-rs`) that the binary
//!   which actually walks a duck does not need, and cross-compiling it should stay free.
//!
//! The panel is not a fourth transport here: it is its own crate (`agentd-panel`), a client of
//! these tools rather than a module inside the model-facing layer.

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

/// Hostnames this build is willing to answer for, beyond the loopback names.
///
/// A duck on a shelf is reached by the name its owner gave it, and that name is not knowable
/// from here — so it is a settings entry (`[panel] hosts`), not a compile-time list. Everything
/// else is refused: a robot that walks should not become "whatever can reach the port" just
/// because somebody widened the bind address.
///
/// Lives here rather than in [`server`] because both the MCP surface and the panel need it, and
/// neither feature implies the other.
pub fn allowed_hosts(extra: &[String]) -> Vec<String> {
    let mut hosts = vec![
        "localhost".to_owned(),
        "127.0.0.1".to_owned(),
        "::1".to_owned(),
        "0.0.0.0".to_owned(),
        "::".to_owned(),
    ];
    for host in extra {
        let host = host.trim();
        if !host.is_empty() && !hosts.iter().any(|known| known == host) {
            hosts.push(host.to_owned());
        }
    }
    hosts
}

/// Whether a `Host:` header names something this build answers for.
///
/// The header arrives with a port (`host:8770`) and, for IPv6, in brackets (`[::1]:8770`);
/// comparing it raw would reject every request. A missing header is a refusal: HTTP/1.1 always
/// sends one, so its absence means something is speaking a protocol we did not agree to.
pub fn host_is_allowed(header: Option<&str>, allowed: &[String]) -> bool {
    let Some(header) = header else {
        return false;
    };
    let name = header.trim();
    let name = if let Some(rest) = name.strip_prefix('[') {
        rest.split(']').next().unwrap_or(rest)
    } else {
        name.rsplit_once(':').map_or(name, |(host, port)| {
            // `host:8770` is a port; `host:notaport` is not ours to interpret.
            if port.chars().all(|c| c.is_ascii_digit()) {
                host
            } else {
                name
            }
        })
    };
    let name = name.trim_end_matches('.');
    if name.parse::<std::net::IpAddr>().is_ok() {
        // A bare address is somebody reaching the duck at the address it is actually on, and
        // that address is not knowable when this build is compiled — a panel bound to 0.0.0.0 is
        // opened at whatever the DHCP server handed out this morning. Names stay on the list:
        // DNS rebinding arrives as a name, which is the whole reason there is a list.
        return true;
    }
    allowed.iter().any(|known| known.eq_ignore_ascii_case(name))
}

#[cfg(test)]
mod host_tests {
    use super::*;

    fn allowed() -> Vec<String> {
        vec![
            "localhost".to_owned(),
            "127.0.0.1".to_owned(),
            "::1".to_owned(),
        ]
    }

    #[test]
    fn an_address_is_itself() {
        // The panel defaults to every interface, which means being reached at a LAN address no
        // build could have listed.
        assert!(host_is_allowed(Some("192.168.1.24:8770"), &allowed()));
        assert!(host_is_allowed(Some("[fe80::1]:8770"), &allowed()));
        // A name is not: that is a rebind, and the list exists to refuse it.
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
        // Fails closed: this is a robot, and "no answer" is not "the same as loopback".
        assert!(!host_is_allowed(None, &allowed()));
    }
}
