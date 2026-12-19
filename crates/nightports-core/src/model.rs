//! Core data models for NightPorts.
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::net::IpAddr;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Protocol {
    Tcp,
    Udp,
}

impl Protocol {
    pub fn as_str(self) -> &'static str {
        match self {
            Protocol::Tcp => "TCP",
            Protocol::Udp => "UDP",
        }
    }
}

impl fmt::Display for Protocol {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum IpVersion {
    V4,
    V6,
}

impl IpVersion {
    pub fn as_str(self) -> &'static str {
        match self {
            IpVersion::V4 => "IPv4",
            IpVersion::V6 => "IPv6",
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            IpVersion::V4 => "v4",
            IpVersion::V6 => "v6",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum TcpState {
    Closed,
    Listen,
    SynSent,
    SynRcvd,
    Established,
    FinWait1,
    FinWait2,
    CloseWait,
    Closing,
    LastAck,
    TimeWait,
    DeleteTcb,
    Stateless,
    Unknown(u32),
}

impl TcpState {
    /// Convert a Windows `MIB_TCP_STATE` value to `TcpState`.
    pub fn from_mib(value: u32) -> Self {
        match value {
            1 => TcpState::Closed,
            2 => TcpState::Listen,
            3 => TcpState::SynSent,
            4 => TcpState::SynRcvd,
            5 => TcpState::Established,
            6 => TcpState::FinWait1,
            7 => TcpState::FinWait2,
            8 => TcpState::CloseWait,
            9 => TcpState::Closing,
            10 => TcpState::LastAck,
            11 => TcpState::TimeWait,
            12 => TcpState::DeleteTcb,
            other => TcpState::Unknown(other),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            TcpState::Closed => "CLOSED",
            TcpState::Listen => "LISTEN",
            TcpState::SynSent => "SYN_SENT",
            TcpState::SynRcvd => "SYN_RCVD",
            TcpState::Established => "ESTABLISHED",
            TcpState::FinWait1 => "FIN_WAIT_1",
            TcpState::FinWait2 => "FIN_WAIT_2",
            TcpState::CloseWait => "CLOSE_WAIT",
            TcpState::Closing => "CLOSING",
            TcpState::LastAck => "LAST_ACK",
            TcpState::TimeWait => "TIME_WAIT",
            TcpState::DeleteTcb => "DELETE_TCB",
            TcpState::Stateless => "BOUND",
            TcpState::Unknown(_) => "UNKNOWN",
        }
    }

    pub fn is_listening(self) -> bool {
        matches!(self, TcpState::Listen | TcpState::Stateless)
    }
}

impl fmt::Display for TcpState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Unique identity for a bound/active endpoint row (used for diffing & selection).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PortKey {
    pub protocol: Protocol,
    pub ip_version: IpVersion,
    pub local_addr: String,
    pub local_port: u16,
    pub remote_addr: String,
    pub remote_port: u16,
    pub pid: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PortEntry {
    pub protocol: Protocol,
    pub ip_version: IpVersion,
    pub local_addr: String,
    pub local_port: u16,
    pub remote_addr: String,
    pub remote_port: u16,
    pub state: TcpState,
    pub pid: u32,
    pub process_name: String,
    pub exe_path: String,
    pub cmdline: String,
    pub cwd: String,
    pub project_hint: String,
    pub port_label: String,
    pub cpu_percent: f32,
    pub memory_mb: f32,
    pub is_system: bool,
    pub is_elevated: bool,
    pub is_dev: bool,
    /// When this port entry first appeared in the current session.
    pub first_seen_ms: i64,
    /// Whether this entry appeared in the most recent scan (highlighted briefly).
    pub is_new: bool,
}

impl PortEntry {
    pub fn key(&self) -> PortKey {
        PortKey {
            protocol: self.protocol,
            ip_version: self.ip_version,
            local_addr: self.local_addr.clone(),
            local_port: self.local_port,
            remote_addr: self.remote_addr.clone(),
            remote_port: self.remote_port,
            pid: self.pid,
        }
    }

    pub fn local_display(&self) -> String {
        if self.ip_version == IpVersion::V6 && self.local_addr.contains(':') {
            format!("[{}]:{}", self.local_addr, self.local_port)
        } else {
            format!("{}:{}", self.local_addr, self.local_port)
        }
    }

    pub fn remote_display(&self) -> String {
        if self.remote_port == 0 && (self.remote_addr == "0.0.0.0" || self.remote_addr == "::" || self.remote_addr.is_empty()) {
            "*".to_string()
        } else if self.ip_version == IpVersion::V6 && self.remote_addr.contains(':') {
            format!("[{}]:{}", self.remote_addr, self.remote_port)
        } else {
            format!("{}:{}", self.remote_addr, self.remote_port)
        }
    }

    pub fn browser_url(&self) -> String {
        let host = match self.local_addr.as_str() {
            "0.0.0.0" | "::" | "::1" | "127.0.0.1" | "" => "localhost",
            other => other,
        };
        let scheme = if matches!(self.local_port, 443 | 8443 | 9443) {
            "https"
        } else {
            "http"
        };
        if host.contains(':') {
            format!("{scheme}://[{host}]:{}", self.local_port)
        } else {
            format!("{scheme}://{host}:{}", self.local_port)
        }
    }

    pub fn is_loopback(&self) -> bool {
        matches!(self.local_addr.as_str(), "127.0.0.1" | "::1")
    }

    pub fn is_wildcard(&self) -> bool {
        matches!(self.local_addr.as_str(), "0.0.0.0" | "::")
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProcessInfo {
    pub pid: u32,
    pub ppid: u32,
    pub name: String,
    pub exe_path: String,
    pub cmdline: String,
    pub cwd: String,
    pub user: String,
    pub cpu_percent: f32,
    pub memory_mb: f32,
    pub start_time_epoch_secs: u64,
    pub is_system: bool,
    pub is_elevated: bool,
    pub thread_count: u32,
}

impl Default for ProcessInfo {
    fn default() -> Self {
        Self {
            pid: 0,
            ppid: 0,
            name: String::new(),
            exe_path: String::new(),
            cmdline: String::new(),
            cwd: String::new(),
            user: String::new(),
            cpu_percent: 0.0,
            memory_mb: 0.0,
            start_time_epoch_secs: 0,
            is_system: false,
            is_elevated: false,
            thread_count: 0,
        }
    }
}

impl ProcessInfo {
    pub fn uptime_display(&self, now_epoch_secs: u64) -> String {
        if self.start_time_epoch_secs == 0 || now_epoch_secs < self.start_time_epoch_secs {
            return "—".to_string();
        }
        let secs = now_epoch_secs - self.start_time_epoch_secs;
        if secs < 60 {
            format!("{secs}s")
        } else if secs < 3600 {
            format!("{}m {}s", secs / 60, secs % 60)
        } else if secs < 86_400 {
            format!("{}h {}m", secs / 3600, (secs % 3600) / 60)
        } else {
            format!("{}d {}h", secs / 86_400, (secs % 86_400) / 3600)
        }
    }
}

/// A lightweight sample used for mini sparklines in the Process Inspector.
#[derive(Clone, Copy, Debug)]
pub struct ProcessSample {
    pub cpu_percent: f32,
    pub memory_mb: f32,
}

#[derive(Clone, Debug, Default)]
pub struct PortSnapshot {
    pub entries: Vec<PortEntry>,
    pub processes: HashMap<u32, ProcessInfo>,
    pub scanned_at: Option<DateTime<Local>>,
    pub scan_duration_ms: u64,
    pub error: Option<String>,
}

impl PortSnapshot {
    pub fn ports_for_pid(&self, pid: u32) -> Vec<&PortEntry> {
        self.entries.iter().filter(|e| e.pid == pid).collect()
    }

    pub fn listening_count(&self) -> usize {
        self.entries.iter().filter(|e| e.state.is_listening()).count()
    }

    pub fn dev_count(&self) -> usize {
        self.entries.iter().filter(|e| e.is_dev).count()
    }

    pub fn total_ram_for_listening_mb(&self) -> f32 {
        let mut seen = HashSet::new();
        let mut total = 0.0f32;
        for e in &self.entries {
            if e.state.is_listening() && seen.insert(e.pid) {
                total += e.memory_mb;
            }
        }
        total
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PortChangeKind {
    Opened,
    Closed,
}

impl PortChangeKind {
    pub fn label(self) -> &'static str {
        match self {
            PortChangeKind::Opened => "OPENED",
            PortChangeKind::Closed => "CLOSED",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PortChangeEvent {
    pub timestamp: DateTime<Local>,
    pub kind: PortChangeKind,
    pub protocol: Protocol,
    pub ip_version: IpVersion,
    pub port: u16,
    pub local_addr: String,
    pub pid: u32,
    pub process_name: String,
    pub cmdline: String,
    pub is_dev: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SortColumn {
    #[default]
    Port,
    Protocol,
    State,
    LocalAddr,
    RemoteAddr,
    Process,
    Pid,
    Cpu,
    Memory,
    Hint,
}

impl SortColumn {
    pub const ALL: [SortColumn; 10] = [
        SortColumn::Port,
        SortColumn::Protocol,
        SortColumn::State,
        SortColumn::LocalAddr,
        SortColumn::RemoteAddr,
        SortColumn::Process,
        SortColumn::Pid,
        SortColumn::Cpu,
        SortColumn::Memory,
        SortColumn::Hint,
    ];
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SortDir {
    #[default]
    Asc,
    Desc,
}

impl SortDir {
    pub fn toggle(self) -> Self {
        match self {
            SortDir::Asc => SortDir::Desc,
            SortDir::Desc => SortDir::Asc,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProtoFilter {
    #[default]
    All,
    Tcp,
    Udp,
}

impl ProtoFilter {
    pub const ALL: [ProtoFilter; 3] = [ProtoFilter::All, ProtoFilter::Tcp, ProtoFilter::Udp];

    pub fn label(self) -> &'static str {
        match self {
            ProtoFilter::All => "All",
            ProtoFilter::Tcp => "TCP",
            ProtoFilter::Udp => "UDP",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct FilterState {
    pub query: String,
    pub dev_only: bool,
    pub listening_only: bool,
    pub pinned_only: bool,
    pub protocol: ProtoFilter,
    pub sort_col: SortColumn,
    pub sort_dir: SortDir,
    pub pinned_ports: HashSet<u16>,
}

impl Default for FilterState {
    fn default() -> Self {
        let mut pinned = HashSet::new();
        for p in [3000, 5173, 5432, 8080] {
            pinned.insert(p);
        }
        Self {
            query: String::new(),
            dev_only: false,
            listening_only: true,
            pinned_only: false,
            protocol: ProtoFilter::All,
            sort_col: SortColumn::Port,
            sort_dir: SortDir::Asc,
            pinned_ports: pinned,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RefreshInterval {
    Fast1s,
    #[default]
    Normal2s,
    Slow5s,
    Paused,
}

impl RefreshInterval {
    pub const ALL: [RefreshInterval; 4] = [
        RefreshInterval::Fast1s,
        RefreshInterval::Normal2s,
        RefreshInterval::Slow5s,
        RefreshInterval::Paused,
    ];

    pub fn label(self) -> &'static str {
        match self {
            RefreshInterval::Fast1s => "1s",
            RefreshInterval::Normal2s => "2s",
            RefreshInterval::Slow5s => "5s",
            RefreshInterval::Paused => "Paused",
        }
    }

    pub fn millis(self) -> Option<u64> {
        match self {
            RefreshInterval::Fast1s => Some(1000),
            RefreshInterval::Normal2s => Some(2000),
            RefreshInterval::Slow5s => Some(5000),
            RefreshInterval::Paused => None,
        }
    }
}

/// Raw endpoint parsed from Windows IP Helper API tables (testable cross-platform).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawSocketEntry {
    pub protocol: Protocol,
    pub ip_version: IpVersion,
    pub local_addr: IpAddr,
    pub local_port: u16,
    pub remote_addr: IpAddr,
    pub remote_port: u16,
    pub state: TcpState,
    pub pid: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ServiceColor {
    #[default]
    Blue,
    Green,
    Amber,
    Red,
    Purple,
    Teal,
}

impl ServiceColor {
    pub const ALL: [ServiceColor; 6] = [
        ServiceColor::Blue,
        ServiceColor::Green,
        ServiceColor::Amber,
        ServiceColor::Red,
        ServiceColor::Purple,
        ServiceColor::Teal,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ServiceColor::Blue => "Blue",
            ServiceColor::Green => "Green",
            ServiceColor::Amber => "Amber",
            ServiceColor::Red => "Red",
            ServiceColor::Purple => "Purple",
            ServiceColor::Teal => "Teal",
        }
    }

    pub fn rgb(self) -> (u8, u8, u8) {
        match self {
            ServiceColor::Blue => (56, 139, 253),
            ServiceColor::Green => (46, 160, 67),
            ServiceColor::Amber => (210, 153, 34),
            ServiceColor::Red => (248, 81, 73),
            ServiceColor::Purple => (163, 113, 247),
            ServiceColor::Teal => (45, 182, 165),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct DevServiceConfig {
    pub id: String,
    pub name: String,
    pub command: String,
    pub working_dir: String,
    pub expected_port: Option<u16>,
    pub auto_restart: bool,
    pub group: String,
    pub color: ServiceColor,
}

impl Default for DevServiceConfig {
    fn default() -> Self {
        Self {
            id: new_id("svc"),
            name: String::new(),
            command: String::new(),
            working_dir: String::new(),
            expected_port: None,
            auto_restart: false,
            group: "Local".to_string(),
            color: ServiceColor::Blue,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DevServiceState {
    Stopped,
    Starting,
    Running,
    Restarting,
    Crashed,
}

impl DevServiceState {
    pub fn label(self) -> &'static str {
        match self {
            DevServiceState::Stopped => "Stopped",
            DevServiceState::Starting => "Starting",
            DevServiceState::Running => "Running",
            DevServiceState::Restarting => "Restarting",
            DevServiceState::Crashed => "Exited",
        }
    }

    pub fn is_active(self) -> bool {
        matches!(
            self,
            DevServiceState::Starting | DevServiceState::Running | DevServiceState::Restarting
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogStream {
    Stdout,
    Stderr,
    System,
}

#[derive(Clone, Debug)]
pub struct ServiceLogLine {
    pub timestamp: DateTime<Local>,
    pub stream: LogStream,
    pub text: String,
}

pub fn new_id(prefix: &str) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}_{nanos:x}_{seq}")
}
