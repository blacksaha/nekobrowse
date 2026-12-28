//! Real network diagnostics for the built-in error page: internet
//! reachability, DNS resolution and TCP connect latency, run off the UI
//! thread (the idea comes from Gunwale's native error page).

use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// Extract host and port from a URL without a URL parser dependency.
pub fn host_and_port(url: &str) -> (String, u16) {
    let rest = url
        .split_once("://")
        .map(|(_, r)| r)
        .unwrap_or(url);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let authority = authority.rsplit_once('@').map(|(_, a)| a).unwrap_or(authority);
    let default_port = if url.starts_with("https") { 443 } else { 80 };
    if let Some(stripped) = authority.strip_prefix('[') {
        // IPv6 literal: [::1]:8080
        if let Some((host, tail)) = stripped.split_once(']') {
            let port = tail
                .strip_prefix(':')
                .and_then(|p| p.parse().ok())
                .unwrap_or(default_port);
            return (host.to_string(), port);
        }
    }
    match authority.rsplit_once(':') {
        Some((host, port)) if port.chars().all(|c| c.is_ascii_digit()) && !port.is_empty() => {
            (host.to_string(), port.parse().unwrap_or(default_port))
        }
        _ => (authority.to_string(), default_port),
    }
}

/// Probe the network and the failed host. Blocking: call it from a worker
/// thread, never from the UI thread.
pub fn run(url: &str) -> Value {
    let (host, port) = host_and_port(url);

    let probe_primary: SocketAddr = "1.1.1.1:443".parse().expect("static socket addr");
    let probe_fallback: SocketAddr = "8.8.8.8:53".parse().expect("static socket addr");
    let network_ok = TcpStream::connect_timeout(&probe_primary, Duration::from_millis(1600)).is_ok()
        || TcpStream::connect_timeout(&probe_fallback, Duration::from_millis(1200)).is_ok();

    let mut addrs: Vec<SocketAddr> = Vec::new();
    let mut dns_ips: Vec<String> = Vec::new();
    if !host.is_empty() {
        if let Ok(iter) = (host.as_str(), port).to_socket_addrs() {
            for addr in iter {
                let ip = addr.ip().to_string();
                if !dns_ips.contains(&ip) && dns_ips.len() < 2 {
                    dns_ips.push(ip);
                }
                addrs.push(addr);
            }
        }
    }
    let dns_ok = !dns_ips.is_empty();

    let (tcp_ok, latency_ms) = match addrs.first() {
        Some(addr) => {
            let start = Instant::now();
            if TcpStream::connect_timeout(addr, Duration::from_millis(2200)).is_ok() {
                (true, Some(start.elapsed().as_millis() as u64))
            } else {
                (false, None)
            }
        }
        None => (false, None),
    };

    json!({
        "type": "diag",
        "host": host,
        "port": port,
        "networkOk": network_ok,
        "dnsOk": dns_ok,
        "dnsIps": dns_ips,
        "tcpOk": tcp_ok,
        "latencyMs": latency_ms,
    })
}

#[cfg(test)]
mod tests {
    use super::host_and_port;

    #[test]
    fn host_and_port_parsing() {
        assert_eq!(host_and_port("https://example.com/a?b"), ("example.com".into(), 443));
        assert_eq!(host_and_port("http://example.com:8080/"), ("example.com".into(), 8080));
        assert_eq!(host_and_port("https://user:pw@example.com/x"), ("example.com".into(), 443));
        assert_eq!(host_and_port("https://[::1]:9000/x"), ("::1".into(), 9000));
        assert_eq!(host_and_port("https://[fe80::1]/"), ("fe80::1".into(), 443));
        assert_eq!(host_and_port("example.com"), ("example.com".into(), 80));
        assert_eq!(host_and_port(""), ("".into(), 80));
    }
}
