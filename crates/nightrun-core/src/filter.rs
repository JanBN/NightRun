//! Filtering, searching, multi-column sorting, and session change tracking.
use crate::model::{
    FilterState, PortChangeEvent, PortChangeKind, PortEntry, PortKey, PortSnapshot, ProtoFilter,
    SortColumn, SortDir,
};
use chrono::Local;
use std::collections::{HashMap, HashSet};

/// Filter and sort `entries` according to `filter`, returning references in display order.
pub fn filter_and_sort<'a>(entries: &'a [PortEntry], filter: &FilterState) -> Vec<&'a PortEntry> {
    let tokens: Vec<String> = filter
        .query
        .to_ascii_lowercase()
        .split_whitespace()
        .map(|s| s.to_string())
        .collect();

    let mut out: Vec<&'a PortEntry> = entries
        .iter()
        .filter(|e| matches_filter(e, filter, &tokens))
        .collect();

    let dir = filter.sort_dir;
    let col = filter.sort_col;
    out.sort_by(|a, b| {
        let ord = cmp_entries(a, b, col);
        let ord = match dir {
            SortDir::Asc => ord,
            SortDir::Desc => ord.reverse(),
        };
        // Deterministic tie-breakers.
        ord.then_with(|| a.local_port.cmp(&b.local_port))
            .then_with(|| a.protocol.cmp(&b.protocol))
            .then_with(|| a.pid.cmp(&b.pid))
            .then_with(|| a.local_addr.cmp(&b.local_addr))
    });
    out
}

fn matches_filter(e: &PortEntry, filter: &FilterState, query_tokens: &[String]) -> bool {
    match filter.protocol {
        ProtoFilter::All => {}
        ProtoFilter::Tcp if e.protocol != crate::model::Protocol::Tcp => return false,
        ProtoFilter::Udp if e.protocol != crate::model::Protocol::Udp => return false,
        _ => {}
    }

    if filter.listening_only && !e.state.is_listening() {
        return false;
    }
    if filter.dev_only && !e.is_dev {
        return false;
    }
    if filter.pinned_only && !filter.pinned_ports.contains(&e.local_port) {
        return false;
    }

    if !query_tokens.is_empty() {
        let port_str = e.local_port.to_string();
        let pid_str = e.pid.to_string();
        let proc_lower = e.process_name.to_ascii_lowercase();
        let cmd_lower = e.cmdline.to_ascii_lowercase();
        let cwd_lower = e.cwd.to_ascii_lowercase();
        let hint_lower = e.project_hint.to_ascii_lowercase();
        let label_lower = e.port_label.to_ascii_lowercase();
        let local_lower = e.local_addr.to_ascii_lowercase();
        let remote_lower = e.remote_addr.to_ascii_lowercase();
        let state_lower = e.state.as_str().to_ascii_lowercase();
        let proto_lower = e.protocol.as_str().to_ascii_lowercase();

        for tok in query_tokens {
            // Support `:3000` shorthand for port search.
            if let Some(port_q) = tok.strip_prefix(':') {
                if !port_q.is_empty() && !port_str.starts_with(port_q) {
                    return false;
                }
                continue;
            }
            let hit = port_str.contains(tok)
                || pid_str.contains(tok)
                || proc_lower.contains(tok)
                || cmd_lower.contains(tok)
                || cwd_lower.contains(tok)
                || hint_lower.contains(tok)
                || label_lower.contains(tok)
                || local_lower.contains(tok)
                || remote_lower.contains(tok)
                || state_lower.contains(tok)
                || proto_lower == *tok;
            if !hit {
                return false;
            }
        }
    }
    true
}

fn cmp_entries(a: &PortEntry, b: &PortEntry, col: SortColumn) -> std::cmp::Ordering {
    match col {
        SortColumn::Port => a.local_port.cmp(&b.local_port),
        SortColumn::Protocol => a
            .protocol
            .cmp(&b.protocol)
            .then_with(|| a.ip_version.cmp(&b.ip_version)),
        SortColumn::State => a.state.as_str().cmp(b.state.as_str()),
        SortColumn::LocalAddr => a.local_addr.cmp(&b.local_addr),
        SortColumn::RemoteAddr => a.remote_addr.cmp(&b.remote_addr).then_with(|| a.remote_port.cmp(&b.remote_port)),
        SortColumn::Process => a
            .process_name
            .to_ascii_lowercase()
            .cmp(&b.process_name.to_ascii_lowercase()),
        SortColumn::Pid => a.pid.cmp(&b.pid),
        SortColumn::Cpu => a.cpu_percent.total_cmp(&b.cpu_percent),
        SortColumn::Memory => a.memory_mb.total_cmp(&b.memory_mb),
        SortColumn::Hint => a
            .project_hint
            .to_ascii_lowercase()
            .cmp(&b.project_hint.to_ascii_lowercase()),
    }
}

/// Compare two consecutive snapshots, annotate `is_new` and `first_seen_ms` on `current`,
/// and return newly opened / closed listening endpoint events.
pub fn diff_snapshots(
    previous: Option<&PortSnapshot>,
    current: &mut PortSnapshot,
    now_ms: i64,
    highlight_window_ms: i64,
) -> Vec<PortChangeEvent> {
    let Some(prev) = previous else {
        for e in &mut current.entries {
            e.first_seen_ms = now_ms;
            e.is_new = false;
        }
        return Vec::new();
    };

    let prev_map: HashMap<PortKey, &PortEntry> = prev.entries.iter().map(|e| (e.key(), e)).collect();
    let mut curr_keys: HashSet<PortKey> = HashSet::with_capacity(current.entries.len());
    let mut events = Vec::new();
    let ts = Local::now();

    for e in &mut current.entries {
        let key = e.key();
        curr_keys.insert(key.clone());
        if let Some(old) = prev_map.get(&key) {
            e.first_seen_ms = old.first_seen_ms;
            e.is_new = now_ms.saturating_sub(old.first_seen_ms) < highlight_window_ms;
        } else {
            e.first_seen_ms = now_ms;
            e.is_new = true;
            if e.state.is_listening() {
                events.push(PortChangeEvent {
                    timestamp: ts,
                    kind: PortChangeKind::Opened,
                    protocol: e.protocol,
                    ip_version: e.ip_version,
                    port: e.local_port,
                    local_addr: e.local_addr.clone(),
                    pid: e.pid,
                    process_name: e.process_name.clone(),
                    cmdline: e.cmdline.clone(),
                    is_dev: e.is_dev,
                });
            }
        }
    }

    for (key, old) in &prev_map {
        if !curr_keys.contains(key) && old.state.is_listening() {
            events.push(PortChangeEvent {
                timestamp: ts,
                kind: PortChangeKind::Closed,
                protocol: old.protocol,
                ip_version: old.ip_version,
                port: old.local_port,
                local_addr: old.local_addr.clone(),
                pid: old.pid,
                process_name: old.process_name.clone(),
                cmdline: old.cmdline.clone(),
                is_dev: old.is_dev,
            });
        }
    }

    events
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{IpVersion, Protocol, TcpState};

    fn mk(port: u16, proto: Protocol, state: TcpState, proc_name: &str, pid: u32, is_dev: bool, mem: f32) -> PortEntry {
        PortEntry {
            protocol: proto,
            ip_version: IpVersion::V4,
            local_addr: "127.0.0.1".into(),
            local_port: port,
            remote_addr: "0.0.0.0".into(),
            remote_port: 0,
            state,
            pid,
            process_name: proc_name.into(),
            exe_path: String::new(),
            cmdline: format!("{proc_name} --port {port}"),
            cwd: r"C:\work\demo".into(),
            project_hint: "demo".into(),
            port_label: String::new(),
            cpu_percent: 0.5,
            memory_mb: mem,
            is_system: !is_dev,
            is_elevated: false,
            is_dev,
            first_seen_ms: 1000,
            is_new: false,
        }
    }

    #[test]
    fn filters_by_dev_listening_protocol_pinned_and_query() {
        let entries = vec![
            mk(5173, Protocol::Tcp, TcpState::Listen, "node.exe", 100, true, 120.0),
            mk(135, Protocol::Tcp, TcpState::Listen, "svchost.exe", 200, false, 30.0),
            mk(5353, Protocol::Udp, TcpState::Stateless, "chrome.exe", 300, false, 250.0),
            mk(8080, Protocol::Tcp, TcpState::Established, "cargo.exe", 400, true, 90.0),
        ];

        let mut f = FilterState::default();
        f.listening_only = true;
        f.dev_only = true;
        assert_eq!(filter_and_sort(&entries, &f).len(), 1);
        assert_eq!(filter_and_sort(&entries, &f)[0].local_port, 5173);

        f.dev_only = false;
        f.protocol = ProtoFilter::Udp;
        assert_eq!(filter_and_sort(&entries, &f).len(), 1);
        assert_eq!(filter_and_sort(&entries, &f)[0].local_port, 5353);

        f.protocol = ProtoFilter::All;
        f.listening_only = false;
        f.query = ":808".into();
        assert_eq!(filter_and_sort(&entries, &f).len(), 1);
        assert_eq!(filter_and_sort(&entries, &f)[0].pid, 400);

        f.query.clear();
        f.pinned_only = true;
        let pinned = filter_and_sort(&entries, &f);
        assert_eq!(pinned.len(), 2); // 5173 and 8080 are in default pins
    }

    #[test]
    fn sorts_by_memory_desc_and_process_asc() {
        let entries = vec![
            mk(3000, Protocol::Tcp, TcpState::Listen, "zed.exe", 1, true, 50.0),
            mk(5173, Protocol::Tcp, TcpState::Listen, "node.exe", 2, true, 400.0),
            mk(8080, Protocol::Tcp, TcpState::Listen, "api.exe", 3, true, 200.0),
        ];
        let mut f = FilterState::default();
        f.sort_col = SortColumn::Memory;
        f.sort_dir = SortDir::Desc;
        let out: Vec<u16> = filter_and_sort(&entries, &f).iter().map(|e| e.local_port).collect();
        assert_eq!(out, vec![5173, 8080, 3000]);

        f.sort_col = SortColumn::Process;
        f.sort_dir = SortDir::Asc;
        let out2: Vec<&str> = filter_and_sort(&entries, &f).iter().map(|e| e.process_name.as_str()).collect();
        assert_eq!(out2, vec!["api.exe", "node.exe", "zed.exe"]);
    }

    #[test]
    fn diff_detects_opened_and_closed_ports() {
        let mut prev = PortSnapshot::default();
        prev.entries.push(mk(3000, Protocol::Tcp, TcpState::Listen, "node.exe", 10, true, 100.0));
        prev.entries.push(mk(8080, Protocol::Tcp, TcpState::Listen, "api.exe", 20, true, 80.0));

        let mut curr = PortSnapshot::default();
        curr.entries.push(mk(3000, Protocol::Tcp, TcpState::Listen, "node.exe", 10, true, 100.0));
        curr.entries.push(mk(5173, Protocol::Tcp, TcpState::Listen, "vite.exe", 30, true, 120.0));

        let events = diff_snapshots(Some(&prev), &mut curr, 8000, 5000);
        assert_eq!(events.len(), 2);
        assert!(events.iter().any(|e| e.kind == PortChangeKind::Opened && e.port == 5173));
        assert!(events.iter().any(|e| e.kind == PortChangeKind::Closed && e.port == 8080));
        assert!(!curr.entries[0].is_new);
        assert!(curr.entries[1].is_new);
    }
}
