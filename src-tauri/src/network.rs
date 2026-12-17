use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::net::{lookup_host, TcpStream, UdpSocket};
use tokio::sync::Semaphore;

use crate::models::{Host, HostStatusResult, PortKnockRule};

const DEFAULT_PROBE_TIMEOUT_MS: u64 = 1500;
const MAX_CONCURRENT_PROBES: usize = 16;

/// Probes the first IP/hostname and TCP port of each host concurrently (bounded by Semaphore)
/// and measures actual TCP connect latency in milliseconds.
pub async fn probe_hosts_tcp(hosts: Vec<Host>, timeout_ms: Option<u64>) -> Vec<HostStatusResult> {
    let timeout = Duration::from_millis(timeout_ms.unwrap_or(DEFAULT_PROBE_TIMEOUT_MS).clamp(300, 5000));
    let semaphore = Arc::new(Semaphore::new(MAX_CONCURRENT_PROBES));

    let mut handles = Vec::with_capacity(hosts.len());

    for host in hosts {
        let sem = Arc::clone(&semaphore);
        handles.push(tokio::spawn(async move {
            let _permit = sem.acquire_owned().await;
            probe_single_host(host, timeout).await
        }));
    }

    let mut results = Vec::with_capacity(handles.len());
    for handle in handles {
        if let Ok(result) = handle.await {
            results.push(result);
        }
    }
    results
}

async fn probe_single_host(host: Host, timeout: Duration) -> HostStatusResult {
    let Some(first_addr) = host
        .addresses
        .iter()
        .map(|s| s.trim())
        .find(|s| !s.is_empty())
        .map(|s| s.to_string())
    else {
        return HostStatusResult {
            host_id: host.id,
            online: false,
            latency_ms: None,
            checked_address: None,
            error: Some("Sem endereco configurado".to_string()),
        };
    };

    let port = if host.port == 0 { 22 } else { host.port };
    let started = Instant::now();

    match tokio::time::timeout(timeout, TcpStream::connect((first_addr.as_str(), port))).await {
        Ok(Ok(stream)) => {
            let latency_ms = started.elapsed().as_millis() as u64;
            drop(stream);
            HostStatusResult {
                host_id: host.id,
                online: true,
                latency_ms: Some(latency_ms),
                checked_address: Some(first_addr),
                error: None,
            }
        }
        Ok(Err(err)) => HostStatusResult {
            host_id: host.id,
            online: false,
            latency_ms: None,
            checked_address: Some(first_addr),
            error: Some(err.to_string()),
        },
        Err(_) => HostStatusResult {
            host_id: host.id,
            online: false,
            latency_ms: None,
            checked_address: Some(first_addr),
            error: Some("Timeout".to_string()),
        },
    }
}

/// Executes a TCP/UDP Port Knocking sequence against `addr` before initiating SSH.
/// Individual knock refusals/timeouts are expected and deliberately ignored.
pub async fn execute_port_knocking(addr: &str, rules: &[PortKnockRule], delay_ms: u64) {
    if rules.is_empty() {
        return;
    }

    let delay = Duration::from_millis(delay_ms.clamp(20, 2000));

    for rule in rules {
        if rule.port == 0 {
            continue;
        }

        let target = tokio::time::timeout(
            Duration::from_millis(800),
            lookup_host((addr, rule.port)),
        )
        .await
        .ok()
        .and_then(|res| res.ok())
        .and_then(|mut iter| iter.next());

        if let Some(sock_addr) = target {
            if rule.protocol.eq_ignore_ascii_case("udp") {
                let bind_addr = if sock_addr.is_ipv4() {
                    "0.0.0.0:0"
                } else {
                    "[::]:0"
                };
                if let Ok(udp) = UdpSocket::bind(bind_addr).await {
                    let _ = udp.send_to(b"\x00", sock_addr).await;
                }
            } else {
                // Send TCP SYN knock; drop immediately regardless of accept/reset/drop.
                let _ = tokio::time::timeout(
                    Duration::from_millis(350),
                    TcpStream::connect(sock_addr),
                )
                .await;
            }
        }

        tokio::time::sleep(delay).await;
    }
}

pub fn format_knock_sequence(rules: &[PortKnockRule]) -> String {
    rules
        .iter()
        .filter(|r| r.port > 0)
        .map(|r| format!("{}:{}", r.protocol.to_uppercase(), r.port))
        .collect::<Vec<_>>()
        .join(" -> ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn tcp_probe_detects_online_and_offline_hosts() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind test listener");
        let open_port = listener.local_addr().unwrap().port();

        let accept_task = tokio::spawn(async move {
            let _ = listener.accept().await;
        });

        let online_host = Host {
            id: "online-1".to_string(),
            name: "Local Open".to_string(),
            addresses: vec!["127.0.0.1".to_string()],
            port: open_port,
            username: "root".to_string(),
            password: String::new(),
            os: "Linux".to_string(),
            group: "Test".to_string(),
            tags: vec![],
            color: "#10B981".to_string(),
            port_knocking: vec![],
            knock_delay_ms: 150,
        };

        let offline_host = Host {
            id: "offline-1".to_string(),
            name: "Local Closed".to_string(),
            addresses: vec!["127.0.0.1".to_string()],
            port: 1,
            username: "root".to_string(),
            password: String::new(),
            os: "Linux".to_string(),
            group: "Test".to_string(),
            tags: vec![],
            color: "#EF4444".to_string(),
            port_knocking: vec![],
            knock_delay_ms: 150,
        };

        let results = probe_hosts_tcp(vec![online_host, offline_host], Some(800)).await;
        let _ = accept_task.await;

        assert_eq!(results.len(), 2);
        assert_eq!(results[0].host_id, "online-1");
        assert!(results[0].online);
        assert!(results[0].latency_ms.is_some());

        assert_eq!(results[1].host_id, "offline-1");
        assert!(!results[1].online);
        assert!(results[1].latency_ms.is_none());
    }
}
