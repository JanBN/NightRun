//! Core data models for NightRun.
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ServiceIcon {
    #[default]
    None,
    Globe,
    Server,
    Database,
    Terminal,
    Cpu,
    Mobile,
    Bolt,
    Package,
    Bug,
    Rocket,
    Shield,
    Layers,
}

impl ServiceIcon {
    pub const ALL: [ServiceIcon; 13] = [
        ServiceIcon::None,
        ServiceIcon::Globe,
        ServiceIcon::Server,
        ServiceIcon::Database,
        ServiceIcon::Terminal,
        ServiceIcon::Cpu,
        ServiceIcon::Mobile,
        ServiceIcon::Bolt,
        ServiceIcon::Package,
        ServiceIcon::Bug,
        ServiceIcon::Rocket,
        ServiceIcon::Shield,
        ServiceIcon::Layers,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ServiceIcon::None => "None (default)",
            ServiceIcon::Globe => "Web / Frontend",
            ServiceIcon::Server => "Server / API",
            ServiceIcon::Database => "Database",
            ServiceIcon::Terminal => "Terminal / Script",
            ServiceIcon::Cpu => "Build / Worker",
            ServiceIcon::Mobile => "Mobile / APK",
            ServiceIcon::Bolt => "Fast / Watcher",
            ServiceIcon::Package => "Package / Sync",
            ServiceIcon::Bug => "Tests / Debug",
            ServiceIcon::Rocket => "Deploy / Prod",
            ServiceIcon::Shield => "Auth / Proxy",
            ServiceIcon::Layers => "Admin / Stack",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ServiceRunner {
    #[default]
    Auto,
    Batch,
    PowerShell,
    Node,
    Cmd,
}

impl ServiceRunner {
    pub const ALL: [ServiceRunner; 5] = [
        ServiceRunner::Auto,
        ServiceRunner::Batch,
        ServiceRunner::PowerShell,
        ServiceRunner::Node,
        ServiceRunner::Cmd,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ServiceRunner::Auto => "Auto-detect",
            ServiceRunner::Batch => "Batch (.bat / .cmd)",
            ServiceRunner::PowerShell => "PowerShell (.ps1)",
            ServiceRunner::Node => "Node / package.json",
            ServiceRunner::Cmd => "Command (cmd)",
        }
    }

    pub fn badge(self) -> &'static str {
        match self {
            ServiceRunner::Auto => "AUTO",
            ServiceRunner::Batch => "BAT",
            ServiceRunner::PowerShell => "PS1",
            ServiceRunner::Node => "NODE",
            ServiceRunner::Cmd => "CMD",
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
    pub icon: ServiceIcon,
    pub runner: ServiceRunner,
    /// Pinned to the top of the services list.
    pub pinned: bool,
    /// Listed in the Mini-HUD (even when stopped).
    pub hud: bool,
    pub notes: String,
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
            icon: ServiceIcon::None,
            runner: ServiceRunner::Auto,
            pinned: false,
            hud: false,
            notes: String::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ServiceGroupMeta {
    pub name: String,
    pub color: ServiceColor,
    pub pinned: bool,
}

impl Default for ServiceGroupMeta {
    fn default() -> Self {
        Self {
            name: String::new(),
            color: ServiceColor::Amber,
            pinned: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ServiceGroupBy {
    #[default]
    Group,
    Directory,
    Runner,
    Status,
    Color,
    None,
}

impl ServiceGroupBy {
    pub const ALL: [ServiceGroupBy; 6] = [
        ServiceGroupBy::Group,
        ServiceGroupBy::Directory,
        ServiceGroupBy::Runner,
        ServiceGroupBy::Status,
        ServiceGroupBy::Color,
        ServiceGroupBy::None,
    ];

    /// Dimensions that can be stacked as multi-level grouping hierarchy.
    pub const DIMENSIONS: [ServiceGroupBy; 5] = [
        ServiceGroupBy::Group,
        ServiceGroupBy::Directory,
        ServiceGroupBy::Runner,
        ServiceGroupBy::Status,
        ServiceGroupBy::Color,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ServiceGroupBy::Group => "Group (folders)",
            ServiceGroupBy::Directory => "Directory (folder path)",
            ServiceGroupBy::Runner => "Type (Runner)",
            ServiceGroupBy::Status => "Status",
            ServiceGroupBy::Color => "Color",
            ServiceGroupBy::None => "None (flat)",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            ServiceGroupBy::Group => "Group",
            ServiceGroupBy::Directory => "Directory",
            ServiceGroupBy::Runner => "Type",
            ServiceGroupBy::Status => "Status",
            ServiceGroupBy::Color => "Color",
            ServiceGroupBy::None => "Flat",
        }
    }
}

/// How `ServiceGroupBy::Directory` formats a service's directory path into a group label.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DirectoryPathMode {
    /// Full directory path (e.g. `C:\temp\projects\BCD_v8`).
    FullPath,
    /// Last N trailing folders (e.g. `projects\BCD_v8` when `dir_last_n = 2`).
    #[default]
    LastSegments,
    /// Compact root + ellipsis + last N folders (e.g. `C:\…\projects\BCD_v8`).
    Compact,
}

impl DirectoryPathMode {
    pub const ALL: [DirectoryPathMode; 3] = [
        DirectoryPathMode::LastSegments,
        DirectoryPathMode::Compact,
        DirectoryPathMode::FullPath,
    ];

    pub fn short_label(self) -> &'static str {
        match self {
            DirectoryPathMode::FullPath => "Full path",
            DirectoryPathMode::LastSegments => "Last N folders",
            DirectoryPathMode::Compact => "Compact",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ServiceSortBy {
    #[default]
    Manual,
    Name,
    Status,
    Runner,
    Port,
    Group,
}

impl ServiceSortBy {
    pub const ALL: [ServiceSortBy; 6] = [
        ServiceSortBy::Manual,
        ServiceSortBy::Name,
        ServiceSortBy::Status,
        ServiceSortBy::Runner,
        ServiceSortBy::Port,
        ServiceSortBy::Group,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ServiceSortBy::Manual => "Manual Order",
            ServiceSortBy::Name => "Name",
            ServiceSortBy::Status => "Status (Running first)",
            ServiceSortBy::Runner => "Type (Runner)",
            ServiceSortBy::Port => "Expected Port",
            ServiceSortBy::Group => "Group",
        }
    }
}

pub const DEFAULT_LOG_FONT_SIZE: f32 = 11.5;
pub const MIN_LOG_FONT_SIZE: f32 = 8.0;
pub const MAX_LOG_FONT_SIZE: f32 = 24.0;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ServiceViewConfig {
    pub group_by: ServiceGroupBy,
    pub subgroup_by_runner: bool,
    /// Ordered multi-level grouping hierarchy (e.g. `[Group, Directory]`).
    /// When `None`, falls back to legacy `group_by` (+ `subgroup_by_runner`).
    pub grouping_levels: Option<Vec<ServiceGroupBy>>,
    /// How `ServiceGroupBy::Directory` formats directory paths.
    pub dir_path_mode: DirectoryPathMode,
    /// Number of trailing folders to show for `LastSegments` / `Compact` modes (1..=8).
    pub dir_last_n: u8,
    /// Optional base prefix to strip from directory paths before displaying.
    pub dir_strip_prefix: String,
    /// Display directory separators as forward slashes (`/`).
    pub dir_forward_slash: bool,
    /// Merge directories that differ only by letter casing (useful on Windows).
    pub dir_case_insensitive: bool,
    /// Hide empty custom groups when not filtering.
    pub hide_empty_groups: bool,
    pub sort_by: ServiceSortBy,
    pub sort_desc: bool,
    pub pin_favorites: bool,
    pub running_only: bool,
    pub errors_only: bool,
    pub runner_filter: Option<ServiceRunner>,
    pub search: String,
    pub search_groups_only: bool,
    pub collapsed_groups: HashSet<String>,
    pub group_order: Vec<String>,
    pub group_meta: HashMap<String, ServiceGroupMeta>,
    /// Scripts the user removed; quick refresh never adds them back.
    pub ignored_scripts: HashSet<String>,
    pub sidebar_width: Option<f32>,
    /// Font size (in points) used in the service log viewer, independent of UI zoom.
    pub log_font_size: f32,
}

impl Default for ServiceViewConfig {
    fn default() -> Self {
        Self {
            group_by: ServiceGroupBy::Group,
            subgroup_by_runner: false,
            grouping_levels: None,
            dir_path_mode: DirectoryPathMode::LastSegments,
            dir_last_n: 2,
            dir_strip_prefix: String::new(),
            dir_forward_slash: false,
            dir_case_insensitive: true,
            hide_empty_groups: false,
            sort_by: ServiceSortBy::Manual,
            sort_desc: false,
            pin_favorites: true,
            running_only: false,
            errors_only: false,
            runner_filter: None,
            search: String::new(),
            search_groups_only: false,
            collapsed_groups: HashSet::new(),
            group_order: Vec::new(),
            group_meta: HashMap::new(),
            ignored_scripts: HashSet::new(),
            sidebar_width: None,
            log_font_size: DEFAULT_LOG_FONT_SIZE,
        }
    }
}

impl ServiceViewConfig {
    /// Effective ordered list of grouping levels (empty = flat list).
    pub fn effective_levels(&self) -> Vec<ServiceGroupBy> {
        if let Some(levels) = &self.grouping_levels {
            return levels
                .iter()
                .copied()
                .filter(|g| *g != ServiceGroupBy::None)
                .collect();
        }
        if self.group_by == ServiceGroupBy::None {
            return Vec::new();
        }
        let mut levels = vec![self.group_by];
        if self.subgroup_by_runner && self.group_by != ServiceGroupBy::Runner {
            levels.push(ServiceGroupBy::Runner);
        }
        levels
    }

    /// Update the grouping hierarchy and keep legacy fields in sync.
    pub fn set_levels(&mut self, levels: Vec<ServiceGroupBy>) {
        let mut deduped: Vec<ServiceGroupBy> = Vec::new();
        for l in levels {
            if l != ServiceGroupBy::None && !deduped.contains(&l) {
                deduped.push(l);
            }
        }
        self.group_by = deduped.first().copied().unwrap_or(ServiceGroupBy::None);
        self.subgroup_by_runner =
            deduped.len() > 1 && deduped[1] == ServiceGroupBy::Runner;
        self.grouping_levels = Some(deduped);
    }

    /// Short human-readable summary of the active hierarchy (e.g. `Group › Dir (2)`).
    pub fn hierarchy_summary(&self) -> String {
        let levels = self.effective_levels();
        if levels.is_empty() {
            return "Flat".to_string();
        }
        levels
            .iter()
            .map(|l| match l {
                ServiceGroupBy::Directory => match self.dir_path_mode {
                    DirectoryPathMode::FullPath => "Dir (full)".to_string(),
                    DirectoryPathMode::LastSegments => format!("Dir (last {})", self.dir_last_n.clamp(1, 8)),
                    DirectoryPathMode::Compact => format!("Dir (…/{})", self.dir_last_n.clamp(1, 8)),
                },
                other => other.short_label().to_string(),
            })
            .collect::<Vec<_>>()
            .join(" › ")
    }

    /// Format a directory path according to `dir_path_mode`, `dir_last_n`,
    /// `dir_strip_prefix`, and `dir_forward_slash`.
    pub fn format_directory(&self, raw_path: &str) -> String {
        let sep = if self.dir_forward_slash { "/" } else { "\\" };
        let trimmed = raw_path
            .trim()
            .trim_matches('"')
            .trim_end_matches(['\\', '/']);
        if trimmed.is_empty() {
            return "(No Directory)".to_string();
        }

        // Normalize separators for splitting
        let normalized_parts: Vec<&str> = trimmed
            .split(['\\', '/'])
            .filter(|s| !s.is_empty())
            .collect();
        if normalized_parts.is_empty() {
            return "(No Directory)".to_string();
        }

        // Strip optional base prefix
        let prefix_clean = self
            .dir_strip_prefix
            .trim()
            .trim_matches('"')
            .trim_end_matches(['\\', '/']);
        let prefix_parts: Vec<&str> = if prefix_clean.is_empty() {
            Vec::new()
        } else {
            prefix_clean
                .split(['\\', '/'])
                .filter(|s| !s.is_empty())
                .collect()
        };

        let after_prefix: &[&str] = if !prefix_parts.is_empty()
            && normalized_parts.len() > prefix_parts.len()
            && prefix_parts.iter().zip(normalized_parts.iter()).all(|(a, b)| {
                if self.dir_case_insensitive {
                    a.eq_ignore_ascii_case(b)
                } else {
                    a == b
                }
            })
        {
            &normalized_parts[prefix_parts.len()..]
        } else if !prefix_parts.is_empty()
            && normalized_parts.len() == prefix_parts.len()
            && prefix_parts.iter().zip(normalized_parts.iter()).all(|(a, b)| {
                if self.dir_case_insensitive {
                    a.eq_ignore_ascii_case(b)
                } else {
                    a == b
                }
            })
        {
            // Exact match to prefix -> show last folder name
            &normalized_parts[normalized_parts.len() - 1..]
        } else {
            &normalized_parts[..]
        };

        let n = self.dir_last_n.clamp(1, 8) as usize;
        match self.dir_path_mode {
            DirectoryPathMode::FullPath => {
                // Preserve leading slash for POSIX paths if present and no prefix stripped
                if after_prefix.len() == normalized_parts.len() && trimmed.starts_with('/') {
                    format!("/{joined}", joined = after_prefix.join(sep))
                } else {
                    after_prefix.join(sep)
                }
            }
            DirectoryPathMode::LastSegments => {
                let start = after_prefix.len().saturating_sub(n);
                after_prefix[start..].join(sep)
            }
            DirectoryPathMode::Compact => {
                if after_prefix.len() <= n + 1 {
                    after_prefix.join(sep)
                } else {
                    let root = after_prefix[0];
                    let tail = after_prefix[after_prefix.len() - n..].join(sep);
                    format!("{root}{sep}…{sep}{tail}")
                }
            }
        }
    }

    /// Compute the common parent directory prefix across a slice of paths.
    pub fn detect_common_prefix(paths: &[&str], case_insensitive: bool) -> String {
        let split_paths: Vec<Vec<&str>> = paths
            .iter()
            .map(|p| {
                p.trim()
                    .trim_matches('"')
                    .trim_end_matches(['\\', '/'])
                    .split(['\\', '/'])
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
            })
            .filter(|parts| !parts.is_empty())
            .collect();
        if split_paths.len() < 2 {
            return String::new();
        }
        let min_len = split_paths.iter().map(|p| p.len()).min().unwrap_or(0);
        let mut common = 0usize;
        for i in 0..min_len {
            let first = split_paths[0][i];
            let all_match = split_paths.iter().all(|p| {
                if case_insensitive {
                    p[i].eq_ignore_ascii_case(first)
                } else {
                    p[i] == first
                }
            });
            if all_match {
                common = i + 1;
            } else {
                break;
            }
        }
        if common == 0 {
            return String::new();
        }
        split_paths[0][..common].join("\\")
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

/// Canonical separator for nested group paths (e.g. `"AI / Backend"`).
pub const GROUP_PATH_SEP: &str = " / ";

/// Split a group path into trimmed, non-empty segments on `'/'`.
pub fn group_segments(raw: &str) -> Vec<&str> {
    raw.split('/')
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Canonicalize a group path using `" / "` between segments.
/// Returns `""` when no non-empty segments exist.
pub fn normalize_group_path(raw: &str) -> String {
    let segs = group_segments(raw);
    if segs.is_empty() {
        String::new()
    } else {
        segs.join(GROUP_PATH_SEP)
    }
}

/// Return the last segment of a group path (or `""` if empty).
pub fn group_leaf_name(raw: &str) -> &str {
    group_segments(raw).last().copied().unwrap_or("")
}

/// True when `candidate` equals `parent` or is a nested descendant of `parent`.
pub fn is_group_or_descendant(candidate: &str, parent: &str) -> bool {
    let cand_segs = group_segments(candidate);
    let par_segs = group_segments(parent);
    !par_segs.is_empty()
        && cand_segs.len() >= par_segs.len()
        && cand_segs[..par_segs.len()] == par_segs[..]
}

/// If `group` equals `old_prefix` or is a descendant of `old_prefix`, return the updated
/// canonical path with `old_prefix` replaced by `new_prefix`.
pub fn replace_group_prefix(group: &str, old_prefix: &str, new_prefix: &str) -> Option<String> {
    let grp_segs = group_segments(group);
    let old_segs = group_segments(old_prefix);
    if old_segs.is_empty()
        || grp_segs.len() < old_segs.len()
        || grp_segs[..old_segs.len()] != old_segs[..]
    {
        return None;
    }
    let mut out: Vec<&str> = group_segments(new_prefix);
    out.extend_from_slice(&grp_segs[old_segs.len()..]);
    Some(out.join(GROUP_PATH_SEP))
}

#[cfg(test)]
mod group_path_tests {
    use super::*;

    #[test]
    fn normalize_and_segments_work() {
        assert_eq!(normalize_group_path("  AI / Backend / API "), "AI / Backend / API");
        assert_eq!(normalize_group_path("AI/Backend//API/"), "AI / Backend / API");
        assert_eq!(normalize_group_path("   /  "), "");
        assert_eq!(group_leaf_name("AI / Backend / API"), "API");
    }

    #[test]
    fn descendant_and_prefix_replace_work() {
        assert!(is_group_or_descendant("AI", "AI"));
        assert!(is_group_or_descendant("AI / Backend", "AI"));
        assert!(is_group_or_descendant("AI / Backend / API", "AI / Backend"));
        assert!(!is_group_or_descendant("AI2", "AI"));
        assert!(!is_group_or_descendant("AI", "AI / Backend"));

        assert_eq!(
            replace_group_prefix("AI", "AI", "Work").as_deref(),
            Some("Work")
        );
        assert_eq!(
            replace_group_prefix("AI / Backend / API", "AI", "Work / Cloud").as_deref(),
            Some("Work / Cloud / Backend / API")
        );
        assert_eq!(replace_group_prefix("Other / App", "AI", "Work"), None);
    }
}
