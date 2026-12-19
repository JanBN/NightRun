//! Native Windows IP Helper API (`GetExtendedTcpTable` / `GetExtendedUdpTable`) scanner
//! and process metadata enrichment (exe path, command line, CWD, PPID, CPU%, RAM, user, elevation).
use crate::classify;
use crate::model::{IpVersion, PortEntry, PortSnapshot, ProcessInfo, Protocol, RawSocketEntry, TcpState};
use chrono::Local;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::Instant;

/// Decode a Windows `dwLocalPort` / `dwRemotePort` DWORD (stored in network byte order in the low 2 bytes).
#[inline]
pub fn decode_mib_port(raw_dword: u32) -> u16 {
    let bytes = raw_dword.to_ne_bytes();
    u16::from_be_bytes([bytes[0], bytes[1]])
}

#[inline]
fn read_u32_ne(buf: &[u8], offset: usize) -> Option<u32> {
    let slice = buf.get(offset..offset + 4)?;
    Some(u32::from_ne_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

/// Parse a raw `MIB_TCPTABLE_OWNER_PID` byte buffer.
pub fn parse_tcp_v4_table(buf: &[u8]) -> Vec<RawSocketEntry> {
    let Some(count) = read_u32_ne(buf, 0) else {
        return Vec::new();
    };
    const ROW_SIZE: usize = 24;
    let max_rows = (buf.len().saturating_sub(4)) / ROW_SIZE;
    let rows = (count as usize).min(max_rows);
    let mut out = Vec::with_capacity(rows);
    for i in 0..rows {
        let off = 4 + i * ROW_SIZE;
        let state = read_u32_ne(buf, off).unwrap_or(0);
        let local_ip = read_u32_ne(buf, off + 4).unwrap_or(0);
        let local_port = read_u32_ne(buf, off + 8).unwrap_or(0);
        let remote_ip = read_u32_ne(buf, off + 12).unwrap_or(0);
        let remote_port = read_u32_ne(buf, off + 16).unwrap_or(0);
        let pid = read_u32_ne(buf, off + 20).unwrap_or(0);
        let tcp_state = TcpState::from_mib(state);
        out.push(RawSocketEntry {
            protocol: Protocol::Tcp,
            ip_version: IpVersion::V4,
            local_addr: IpAddr::V4(Ipv4Addr::from(local_ip.to_ne_bytes())),
            local_port: decode_mib_port(local_port),
            remote_addr: IpAddr::V4(Ipv4Addr::from(remote_ip.to_ne_bytes())),
            remote_port: if tcp_state == TcpState::Listen {
                0
            } else {
                decode_mib_port(remote_port)
            },
            state: tcp_state,
            pid,
        });
    }
    out
}

/// Parse a raw `MIB_TCP6TABLE_OWNER_PID` byte buffer.
pub fn parse_tcp_v6_table(buf: &[u8]) -> Vec<RawSocketEntry> {
    let Some(count) = read_u32_ne(buf, 0) else {
        return Vec::new();
    };
    const ROW_SIZE: usize = 56;
    let max_rows = (buf.len().saturating_sub(4)) / ROW_SIZE;
    let rows = (count as usize).min(max_rows);
    let mut out = Vec::with_capacity(rows);
    for i in 0..rows {
        let off = 4 + i * ROW_SIZE;
        let Some(local_bytes) = buf.get(off..off + 16) else {
            break;
        };
        let mut laddr = [0u8; 16];
        laddr.copy_from_slice(local_bytes);
        let local_port = read_u32_ne(buf, off + 20).unwrap_or(0);
        let Some(remote_bytes) = buf.get(off + 24..off + 40) else {
            break;
        };
        let mut raddr = [0u8; 16];
        raddr.copy_from_slice(remote_bytes);
        let remote_port = read_u32_ne(buf, off + 44).unwrap_or(0);
        let state = read_u32_ne(buf, off + 48).unwrap_or(0);
        let pid = read_u32_ne(buf, off + 52).unwrap_or(0);
        let tcp_state = TcpState::from_mib(state);
        out.push(RawSocketEntry {
            protocol: Protocol::Tcp,
            ip_version: IpVersion::V6,
            local_addr: IpAddr::V6(Ipv6Addr::from(laddr)),
            local_port: decode_mib_port(local_port),
            remote_addr: IpAddr::V6(Ipv6Addr::from(raddr)),
            remote_port: if tcp_state == TcpState::Listen {
                0
            } else {
                decode_mib_port(remote_port)
            },
            state: tcp_state,
            pid,
        });
    }
    out
}

/// Parse a raw `MIB_UDPTABLE_OWNER_PID` byte buffer.
pub fn parse_udp_v4_table(buf: &[u8]) -> Vec<RawSocketEntry> {
    let Some(count) = read_u32_ne(buf, 0) else {
        return Vec::new();
    };
    const ROW_SIZE: usize = 12;
    let max_rows = (buf.len().saturating_sub(4)) / ROW_SIZE;
    let rows = (count as usize).min(max_rows);
    let mut out = Vec::with_capacity(rows);
    for i in 0..rows {
        let off = 4 + i * ROW_SIZE;
        let local_ip = read_u32_ne(buf, off).unwrap_or(0);
        let local_port = read_u32_ne(buf, off + 4).unwrap_or(0);
        let pid = read_u32_ne(buf, off + 8).unwrap_or(0);
        out.push(RawSocketEntry {
            protocol: Protocol::Udp,
            ip_version: IpVersion::V4,
            local_addr: IpAddr::V4(Ipv4Addr::from(local_ip.to_ne_bytes())),
            local_port: decode_mib_port(local_port),
            remote_addr: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            remote_port: 0,
            state: TcpState::Stateless,
            pid,
        });
    }
    out
}

/// Parse a raw `MIB_UDP6TABLE_OWNER_PID` byte buffer.
pub fn parse_udp_v6_table(buf: &[u8]) -> Vec<RawSocketEntry> {
    let Some(count) = read_u32_ne(buf, 0) else {
        return Vec::new();
    };
    const ROW_SIZE: usize = 28;
    let max_rows = (buf.len().saturating_sub(4)) / ROW_SIZE;
    let rows = (count as usize).min(max_rows);
    let mut out = Vec::with_capacity(rows);
    for i in 0..rows {
        let off = 4 + i * ROW_SIZE;
        let Some(local_bytes) = buf.get(off..off + 16) else {
            break;
        };
        let mut laddr = [0u8; 16];
        laddr.copy_from_slice(local_bytes);
        let local_port = read_u32_ne(buf, off + 20).unwrap_or(0);
        let pid = read_u32_ne(buf, off + 24).unwrap_or(0);
        out.push(RawSocketEntry {
            protocol: Protocol::Udp,
            ip_version: IpVersion::V6,
            local_addr: IpAddr::V6(Ipv6Addr::from(laddr)),
            local_port: decode_mib_port(local_port),
            remote_addr: IpAddr::V6(Ipv6Addr::UNSPECIFIED),
            remote_port: 0,
            state: TcpState::Stateless,
            pid,
        });
    }
    out
}

/// Stateful scanner that caches immutable process metadata (exe path, cmdline, CWD, user)
/// and computes accurate CPU% deltas between successive scans.
pub struct PortScanner {
    prev_cpu: HashMap<u32, (u64, Instant)>,
    meta_cache: HashMap<u32, CachedMeta>,
    num_cpus: f32,
}

struct CachedMeta {
    start_time_epoch_secs: u64,
    exe_path: String,
    cmdline: String,
    cwd: String,
    user: String,
    is_elevated: bool,
}

impl Default for PortScanner {
    fn default() -> Self {
        Self::new()
    }
}

impl PortScanner {
    pub fn new() -> Self {
        let cpus = std::thread::available_parallelism()
            .map(|n| n.get() as f32)
            .unwrap_or(1.0)
            .max(1.0);
        Self {
            prev_cpu: HashMap::new(),
            meta_cache: HashMap::new(),
            num_cpus: cpus,
        }
    }

    pub fn scan(&mut self) -> PortSnapshot {
        let started = Instant::now();
        let now = Instant::now();

        let (raw_entries, scan_err) = query_all_sockets();
        let mut processes = snapshot_process_list();

        let mut alive_pids = std::collections::HashSet::with_capacity(processes.len());
        for (&pid, info) in &mut processes {
            alive_pids.insert(pid);
            enrich_process(info, now, self.num_cpus, &mut self.prev_cpu, &mut self.meta_cache);
        }

        // Prune dead PIDs from caches so memory stays tiny over long sessions.
        self.prev_cpu.retain(|pid, _| alive_pids.contains(pid));
        self.meta_cache.retain(|pid, _| alive_pids.contains(pid));

        let mut entries = Vec::with_capacity(raw_entries.len());
        for raw in raw_entries {
            let proc_info = processes.get(&raw.pid);
            let proc_name = proc_info
                .map(|p| p.name.clone())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| {
                    if raw.pid == 0 {
                        "System Idle Process".to_string()
                    } else if raw.pid == 4 {
                        "System".to_string()
                    } else {
                        format!("PID {}", raw.pid)
                    }
                });
            let exe_path = proc_info.map(|p| p.exe_path.clone()).unwrap_or_default();
            let cmdline = proc_info.map(|p| p.cmdline.clone()).unwrap_or_default();
            let cwd = proc_info.map(|p| p.cwd.clone()).unwrap_or_default();
            let cpu_percent = proc_info.map(|p| p.cpu_percent).unwrap_or(0.0);
            let memory_mb = proc_info.map(|p| p.memory_mb).unwrap_or(0.0);
            let is_elevated = proc_info.is_some_and(|p| p.is_elevated);
            let is_system = proc_info
                .map(|p| p.is_system)
                .unwrap_or_else(|| classify::is_system_process(raw.pid, &proc_name, &exe_path));
            let is_dev = classify::is_dev_port(
                raw.local_port,
                raw.protocol,
                raw.state,
                raw.pid,
                &proc_name,
                &exe_path,
                is_system,
            );
            let port_label = classify::common_port_label(raw.local_port)
                .unwrap_or("")
                .to_string();
            let project_hint = classify::project_hint(&proc_name, &cmdline, &cwd, &exe_path);

            entries.push(PortEntry {
                protocol: raw.protocol,
                ip_version: raw.ip_version,
                local_addr: raw.local_addr.to_string(),
                local_port: raw.local_port,
                remote_addr: raw.remote_addr.to_string(),
                remote_port: raw.remote_port,
                state: raw.state,
                pid: raw.pid,
                process_name: proc_name,
                exe_path,
                cmdline,
                cwd,
                project_hint,
                port_label,
                cpu_percent,
                memory_mb,
                is_system,
                is_elevated,
                is_dev,
                first_seen_ms: 0,
                is_new: false,
            });
        }

        PortSnapshot {
            entries,
            processes,
            scanned_at: Some(Local::now()),
            scan_duration_ms: started.elapsed().as_millis() as u64,
            error: scan_err,
        }
    }
}

#[cfg(windows)]
fn query_all_sockets() -> (Vec<RawSocketEntry>, Option<String>) {
    let mut entries = Vec::new();
    let mut errors = Vec::new();

    match win::get_tcp_table(win::AF_INET) {
        Ok(buf) => entries.extend(parse_tcp_v4_table(&buf)),
        Err(e) => errors.push(format!("TCPv4: {e}")),
    }
    match win::get_tcp_table(win::AF_INET6) {
        Ok(buf) => entries.extend(parse_tcp_v6_table(&buf)),
        Err(e) => errors.push(format!("TCPv6: {e}")),
    }
    match win::get_udp_table(win::AF_INET) {
        Ok(buf) => entries.extend(parse_udp_v4_table(&buf)),
        Err(e) => errors.push(format!("UDPv4: {e}")),
    }
    match win::get_udp_table(win::AF_INET6) {
        Ok(buf) => entries.extend(parse_udp_v6_table(&buf)),
        Err(e) => errors.push(format!("UDPv6: {e}")),
    }

    let err = if errors.is_empty() {
        None
    } else {
        Some(errors.join("; "))
    };
    (entries, err)
}

#[cfg(not(windows))]
fn query_all_sockets() -> (Vec<RawSocketEntry>, Option<String>) {
    (
        Vec::new(),
        Some("Live port scanning is currently supported on Windows only.".to_string()),
    )
}

#[cfg(windows)]
pub(crate) fn snapshot_process_list() -> HashMap<u32, ProcessInfo> {
    win::snapshot_processes()
}

#[cfg(not(windows))]
pub(crate) fn snapshot_process_list() -> HashMap<u32, ProcessInfo> {
    HashMap::new()
}

#[cfg(windows)]
fn enrich_process(
    info: &mut ProcessInfo,
    now: Instant,
    num_cpus: f32,
    prev_cpu: &mut HashMap<u32, (u64, Instant)>,
    meta_cache: &mut HashMap<u32, CachedMeta>,
) {
    if info.pid == 0 || info.pid == 4 {
        info.is_system = true;
        info.user = "NT AUTHORITY\\SYSTEM".to_string();
        return;
    }

    if let Some(stats) = win::query_process_dynamic(info.pid) {
        info.memory_mb = stats.working_set_bytes as f32 / (1024.0 * 1024.0);
        info.start_time_epoch_secs = stats.start_time_epoch_secs;

        let total_cpu_100ns = stats.kernel_time_100ns.saturating_add(stats.user_time_100ns);
        if let Some(&(prev_time, prev_at)) = prev_cpu.get(&info.pid) {
            let elapsed_100ns = now.duration_since(prev_at).as_secs_f64() * 10_000_000.0;
            if elapsed_100ns > 1000.0 && total_cpu_100ns >= prev_time {
                let delta = (total_cpu_100ns - prev_time) as f64;
                let pct = (delta / elapsed_100ns) * 100.0 / (num_cpus as f64);
                info.cpu_percent = (pct as f32).clamp(0.0, 100.0);
            }
        }
        prev_cpu.insert(info.pid, (total_cpu_100ns, now));

        // Reuse cached immutable metadata if PID + start time match.
        let cache_hit = meta_cache
            .get(&info.pid)
            .is_some_and(|c| c.start_time_epoch_secs == stats.start_time_epoch_secs);
        if cache_hit {
            let c = &meta_cache[&info.pid];
            info.exe_path = c.exe_path.clone();
            info.cmdline = c.cmdline.clone();
            info.cwd = c.cwd.clone();
            info.user = c.user.clone();
            info.is_elevated = c.is_elevated;
        } else {
            let meta = win::query_process_static(info.pid);
            info.exe_path = meta.exe_path.clone();
            info.cmdline = meta.cmdline.clone();
            info.cwd = meta.cwd.clone();
            info.user = meta.user.clone();
            info.is_elevated = meta.is_elevated;
            meta_cache.insert(
                info.pid,
                CachedMeta {
                    start_time_epoch_secs: stats.start_time_epoch_secs,
                    exe_path: meta.exe_path,
                    cmdline: meta.cmdline,
                    cwd: meta.cwd,
                    user: meta.user,
                    is_elevated: meta.is_elevated,
                },
            );
        }
    }

    info.is_system = classify::is_system_process(info.pid, &info.name, &info.exe_path);
}

#[cfg(not(windows))]
fn enrich_process(
    _info: &mut ProcessInfo,
    _now: Instant,
    _num_cpus: f32,
    _prev_cpu: &mut HashMap<u32, (u64, Instant)>,
    _meta_cache: &mut HashMap<u32, CachedMeta>,
) {
}

#[cfg(windows)]
mod win {
    use crate::model::ProcessInfo;
    use std::collections::HashMap;
    use std::ffi::c_void;

    pub const AF_INET: u32 = 2;
    pub const AF_INET6: u32 = 23;
    const TCP_TABLE_OWNER_PID_ALL: u32 = 5;
    const UDP_TABLE_OWNER_PID: u32 = 1;
    const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
    const NO_ERROR: u32 = 0;

    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
    const INVALID_HANDLE_VALUE: *mut c_void = -1isize as *mut c_void;

    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const PROCESS_QUERY_INFORMATION: u32 = 0x0400;
    const PROCESS_VM_READ: u32 = 0x0010;
    const TOKEN_QUERY: u32 = 0x0008;
    const TOKEN_USER: u32 = 1;
    const TOKEN_ELEVATION: u32 = 20;

    const PROCESS_BASIC_INFORMATION_CLASS: u32 = 0;
    const PROCESS_COMMAND_LINE_INFORMATION_CLASS: u32 = 60;

    #[repr(C)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    impl FileTime {
        fn to_u64(&self) -> u64 {
            ((self.high as u64) << 32) | (self.low as u64)
        }

        fn to_epoch_secs(&self) -> u64 {
            // Difference between 1601-01-01 and 1970-01-01 in 100ns ticks.
            const EPOCH_DIFF: u64 = 116_444_736_000_000_000;
            let v = self.to_u64();
            if v > EPOCH_DIFF {
                (v - EPOCH_DIFF) / 10_000_000
            } else {
                0
            }
        }
    }

    #[repr(C)]
    struct ProcessEntry32W {
        dw_size: u32,
        cnt_usage: u32,
        th32_process_id: u32,
        th32_default_heap_id: usize,
        th32_module_id: u32,
        cnt_threads: u32,
        th32_parent_process_id: u32,
        pc_pri_class_base: i32,
        dw_flags: u32,
        sz_exe_file: [u16; 260],
    }

    #[repr(C)]
    struct ProcessMemoryCounters {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
    }

    #[repr(C)]
    struct UnicodeString {
        length: u16,
        maximum_length: u16,
        buffer: *const u16,
    }

    #[repr(C)]
    struct ProcessBasicInformation {
        exit_status: i32,
        peb_base_address: usize,
        affinity_mask: usize,
        base_priority: i32,
        unique_process_id: usize,
        inherited_from_unique_process_id: usize,
    }

    #[repr(C)]
    struct TokenElevation {
        token_is_elevated: u32,
    }

    #[repr(C)]
    struct SidAndAttributes {
        sid: *mut c_void,
        attributes: u32,
    }

    #[link(name = "iphlpapi", kind = "raw-dylib")]
    unsafe extern "system" {
        fn GetExtendedTcpTable(
            tcp_table: *mut c_void,
            size: *mut u32,
            order: i32,
            af: u32,
            table_class: u32,
            reserved: u32,
        ) -> u32;
        fn GetExtendedUdpTable(
            udp_table: *mut c_void,
            size: *mut u32,
            order: i32,
            af: u32,
            table_class: u32,
            reserved: u32,
        ) -> u32;
    }

    #[link(name = "kernel32", kind = "raw-dylib")]
    unsafe extern "system" {
        fn CreateToolhelp32Snapshot(flags: u32, th32_process_id: u32) -> *mut c_void;
        fn Process32FirstW(snapshot: *mut c_void, entry: *mut ProcessEntry32W) -> i32;
        fn Process32NextW(snapshot: *mut c_void, entry: *mut ProcessEntry32W) -> i32;
        fn OpenProcess(desired_access: u32, inherit_handle: i32, process_id: u32) -> *mut c_void;
        fn CloseHandle(handle: *mut c_void) -> i32;
        fn QueryFullProcessImageNameW(
            process: *mut c_void,
            flags: u32,
            exe_name: *mut u16,
            size: *mut u32,
        ) -> i32;
        fn GetProcessTimes(
            process: *mut c_void,
            creation_time: *mut FileTime,
            exit_time: *mut FileTime,
            kernel_time: *mut FileTime,
            user_time: *mut FileTime,
        ) -> i32;
        fn K32GetProcessMemoryInfo(
            process: *mut c_void,
            counters: *mut ProcessMemoryCounters,
            cb: u32,
        ) -> i32;
        fn ReadProcessMemory(
            process: *mut c_void,
            base_address: *const c_void,
            buffer: *mut c_void,
            size: usize,
            bytes_read: *mut usize,
        ) -> i32;
    }

    #[link(name = "ntdll", kind = "raw-dylib")]
    unsafe extern "system" {
        fn NtQueryInformationProcess(
            process_handle: *mut c_void,
            process_info_class: u32,
            process_info: *mut c_void,
            process_info_len: u32,
            return_len: *mut u32,
        ) -> i32;
    }

    #[link(name = "advapi32", kind = "raw-dylib")]
    unsafe extern "system" {
        fn OpenProcessToken(
            process_handle: *mut c_void,
            desired_access: u32,
            token_handle: *mut *mut c_void,
        ) -> i32;
        fn GetTokenInformation(
            token_handle: *mut c_void,
            token_info_class: u32,
            token_info: *mut c_void,
            token_info_len: u32,
            return_len: *mut u32,
        ) -> i32;
        fn LookupAccountSidW(
            system_name: *const u16,
            sid: *mut c_void,
            name: *mut u16,
            cch_name: *mut u32,
            domain_name: *mut u16,
            cch_domain_name: *mut u32,
            sid_use: *mut u32,
        ) -> i32;
    }

    pub fn get_tcp_table(af: u32) -> Result<Vec<u8>, String> {
        let mut size: u32 = 0;
        // SAFETY: First call queries required buffer size.
        unsafe {
            let ret = GetExtendedTcpTable(
                std::ptr::null_mut(),
                &mut size,
                0,
                af,
                TCP_TABLE_OWNER_PID_ALL,
                0,
            );
            if ret != ERROR_INSUFFICIENT_BUFFER && ret != NO_ERROR {
                return Err(format!("GetExtendedTcpTable size query error {ret}"));
            }
        }
        // Retry loop in case table grows between calls.
        for _ in 0..4 {
            let cap = (size as usize).saturating_add(1024);
            let mut buf = vec![0u8; cap];
            size = cap as u32;
            // SAFETY: Buffer has exact length `size`.
            let ret = unsafe {
                GetExtendedTcpTable(
                    buf.as_mut_ptr() as *mut c_void,
                    &mut size,
                    0,
                    af,
                    TCP_TABLE_OWNER_PID_ALL,
                    0,
                )
            };
            if ret == NO_ERROR {
                buf.truncate(size as usize);
                return Ok(buf);
            }
            if ret != ERROR_INSUFFICIENT_BUFFER {
                return Err(format!("GetExtendedTcpTable error {ret}"));
            }
        }
        Err("TCP table kept changing size".to_string())
    }

    pub fn get_udp_table(af: u32) -> Result<Vec<u8>, String> {
        let mut size: u32 = 0;
        unsafe {
            let ret = GetExtendedUdpTable(
                std::ptr::null_mut(),
                &mut size,
                0,
                af,
                UDP_TABLE_OWNER_PID,
                0,
            );
            if ret != ERROR_INSUFFICIENT_BUFFER && ret != NO_ERROR {
                return Err(format!("GetExtendedUdpTable size query error {ret}"));
            }
        }
        for _ in 0..4 {
            let cap = (size as usize).saturating_add(1024);
            let mut buf = vec![0u8; cap];
            size = cap as u32;
            let ret = unsafe {
                GetExtendedUdpTable(
                    buf.as_mut_ptr() as *mut c_void,
                    &mut size,
                    0,
                    af,
                    UDP_TABLE_OWNER_PID,
                    0,
                )
            };
            if ret == NO_ERROR {
                buf.truncate(size as usize);
                return Ok(buf);
            }
            if ret != ERROR_INSUFFICIENT_BUFFER {
                return Err(format!("GetExtendedUdpTable error {ret}"));
            }
        }
        Err("UDP table kept changing size".to_string())
    }

    pub fn snapshot_processes() -> HashMap<u32, ProcessInfo> {
        let mut map = HashMap::new();
        // SAFETY: Standard Toolhelp32 process enumeration.
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap.is_null() || snap == INVALID_HANDLE_VALUE {
                return map;
            }
            let mut entry: ProcessEntry32W = std::mem::zeroed();
            entry.dw_size = std::mem::size_of::<ProcessEntry32W>() as u32;
            if Process32FirstW(snap, &mut entry) != 0 {
                loop {
                    let nul = entry
                        .sz_exe_file
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(entry.sz_exe_file.len());
                    let name = String::from_utf16_lossy(&entry.sz_exe_file[..nul]);
                    map.insert(
                        entry.th32_process_id,
                        ProcessInfo {
                            pid: entry.th32_process_id,
                            ppid: entry.th32_parent_process_id,
                            name,
                            thread_count: entry.cnt_threads,
                            ..Default::default()
                        },
                    );
                    if Process32NextW(snap, &mut entry) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(snap);
        }
        map
    }

    pub struct DynamicStats {
        pub working_set_bytes: usize,
        pub kernel_time_100ns: u64,
        pub user_time_100ns: u64,
        pub start_time_epoch_secs: u64,
    }

    pub fn query_process_dynamic(pid: u32) -> Option<DynamicStats> {
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return None;
            }
            let mut mem: ProcessMemoryCounters = std::mem::zeroed();
            mem.cb = std::mem::size_of::<ProcessMemoryCounters>() as u32;
            let working_set_bytes = if K32GetProcessMemoryInfo(handle, &mut mem, mem.cb) != 0 {
                mem.working_set_size
            } else {
                0
            };

            let mut create = FileTime { low: 0, high: 0 };
            let mut exit = FileTime { low: 0, high: 0 };
            let mut kernel = FileTime { low: 0, high: 0 };
            let mut user = FileTime { low: 0, high: 0 };
            let times_ok =
                GetProcessTimes(handle, &mut create, &mut exit, &mut kernel, &mut user) != 0;
            CloseHandle(handle);

            Some(DynamicStats {
                working_set_bytes,
                kernel_time_100ns: if times_ok { kernel.to_u64() } else { 0 },
                user_time_100ns: if times_ok { user.to_u64() } else { 0 },
                start_time_epoch_secs: if times_ok { create.to_epoch_secs() } else { 0 },
            })
        }
    }

    pub struct StaticMeta {
        pub exe_path: String,
        pub cmdline: String,
        pub cwd: String,
        pub user: String,
        pub is_elevated: bool,
    }

    pub fn query_process_static(pid: u32) -> StaticMeta {
        let mut meta = StaticMeta {
            exe_path: String::new(),
            cmdline: String::new(),
            cwd: String::new(),
            user: String::new(),
            is_elevated: false,
        };

        unsafe {
            let limited = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if !limited.is_null() {
                let mut path_buf = vec![0u16; 1024];
                let mut len = path_buf.len() as u32;
                if QueryFullProcessImageNameW(limited, 0, path_buf.as_mut_ptr(), &mut len) != 0 {
                    meta.exe_path = String::from_utf16_lossy(&path_buf[..len as usize]);
                }

                // Command line works with PROCESS_QUERY_LIMITED_INFORMATION on Windows 8.1+.
                meta.cmdline = query_command_line(limited).unwrap_or_default();

                // Elevation and account owner via process token.
                let mut token: *mut c_void = std::ptr::null_mut();
                if OpenProcessToken(limited, TOKEN_QUERY, &mut token) != 0 && !token.is_null() {
                    let mut elev = TokenElevation {
                        token_is_elevated: 0,
                    };
                    let mut ret_len = 0u32;
                    if GetTokenInformation(
                        token,
                        TOKEN_ELEVATION,
                        &mut elev as *mut _ as *mut c_void,
                        std::mem::size_of::<TokenElevation>() as u32,
                        &mut ret_len,
                    ) != 0
                    {
                        meta.is_elevated = elev.token_is_elevated != 0;
                    }
                    meta.user = query_token_user(token).unwrap_or_default();
                    CloseHandle(token);
                }
                CloseHandle(limited);
            }

            // CWD requires reading RTL_USER_PROCESS_PARAMETERS from PEB.
            let vm_handle = OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, 0, pid);
            if !vm_handle.is_null() {
                meta.cwd = query_cwd_from_peb(vm_handle).unwrap_or_default();
                CloseHandle(vm_handle);
            }
        }
        meta
    }

    unsafe fn query_command_line(handle: *mut c_void) -> Option<String> {
        let mut needed: u32 = 0;
        let _ = unsafe {
            NtQueryInformationProcess(
                handle,
                PROCESS_COMMAND_LINE_INFORMATION_CLASS,
                std::ptr::null_mut(),
                0,
                &mut needed,
            )
        };
        if needed == 0 || needed > 128 * 1024 {
            return None;
        }
        // Align buffer for UNICODE_STRING pointer field.
        let cap = (needed as usize).max(std::mem::size_of::<UnicodeString>());
        let mut buf = vec![0u64; cap.div_ceil(8)];
        let status = unsafe {
            NtQueryInformationProcess(
                handle,
                PROCESS_COMMAND_LINE_INFORMATION_CLASS,
                buf.as_mut_ptr() as *mut c_void,
                (buf.len() * 8) as u32,
                &mut needed,
            )
        };
        if status < 0 {
            return None;
        }
        let ustr = unsafe { &*(buf.as_ptr() as *const UnicodeString) };
        if ustr.buffer.is_null() || ustr.length == 0 {
            return None;
        }
        let base = buf.as_ptr() as usize;
        let end = base + buf.len() * 8;
        let ptr = ustr.buffer as usize;
        let byte_len = ustr.length as usize;
        if ptr < base || ptr.saturating_add(byte_len) > end {
            return None;
        }
        let chars = byte_len / 2;
        let slice = unsafe { std::slice::from_raw_parts(ustr.buffer, chars) };
        Some(String::from_utf16_lossy(slice))
    }

    unsafe fn query_cwd_from_peb(handle: *mut c_void) -> Option<String> {
        let mut pbi: ProcessBasicInformation = unsafe { std::mem::zeroed() };
        let mut ret_len: u32 = 0;
        let status = unsafe {
            NtQueryInformationProcess(
                handle,
                PROCESS_BASIC_INFORMATION_CLASS,
                &mut pbi as *mut _ as *mut c_void,
                std::mem::size_of::<ProcessBasicInformation>() as u32,
                &mut ret_len,
            )
        };
        if status < 0 || pbi.peb_base_address == 0 {
            return None;
        }
        // x64 PEB.ProcessParameters is at offset 0x20.
        let proc_params_ptr = unsafe { read_remote_u64(handle, pbi.peb_base_address + 0x20)? } as usize;
        if proc_params_ptr == 0 {
            return None;
        }
        // x64 RTL_USER_PROCESS_PARAMETERS.CurrentDirectory.DosPath (UNICODE_STRING) is at offset 0x38.
        let ustr_len = unsafe { read_remote_u16(handle, proc_params_ptr + 0x38)? } as usize;
        if ustr_len == 0 || ustr_len > 4096 || ustr_len % 2 != 0 {
            return None;
        }
        let buf_ptr = unsafe { read_remote_u64(handle, proc_params_ptr + 0x40)? } as usize;
        if buf_ptr == 0 {
            return None;
        }
        let mut chars = vec![0u16; ustr_len / 2];
        let mut read = 0usize;
        let ok = unsafe {
            ReadProcessMemory(
                handle,
                buf_ptr as *const c_void,
                chars.as_mut_ptr() as *mut c_void,
                ustr_len,
                &mut read,
            )
        };
        if ok == 0 || read < 2 {
            return None;
        }
        let valid = &chars[..(read / 2).min(chars.len())];
        let s = String::from_utf16_lossy(valid)
            .trim_end_matches('\0')
            .to_string();
        if s.is_empty() { None } else { Some(s) }
    }

    unsafe fn read_remote_u64(handle: *mut c_void, addr: usize) -> Option<u64> {
        let mut val = 0u64;
        let mut read = 0usize;
        let ok = unsafe {
            ReadProcessMemory(
                handle,
                addr as *const c_void,
                &mut val as *mut _ as *mut c_void,
                8,
                &mut read,
            )
        };
        if ok != 0 && read == 8 { Some(val) } else { None }
    }

    unsafe fn read_remote_u16(handle: *mut c_void, addr: usize) -> Option<u16> {
        let mut val = 0u16;
        let mut read = 0usize;
        let ok = unsafe {
            ReadProcessMemory(
                handle,
                addr as *const c_void,
                &mut val as *mut _ as *mut c_void,
                2,
                &mut read,
            )
        };
        if ok != 0 && read == 2 { Some(val) } else { None }
    }

    unsafe fn query_token_user(token: *mut c_void) -> Option<String> {
        let mut needed: u32 = 0;
        let _ = unsafe { GetTokenInformation(token, TOKEN_USER, std::ptr::null_mut(), 0, &mut needed) };
        if needed == 0 || needed > 4096 {
            return None;
        }
        let mut buf = vec![0u64; (needed as usize).div_ceil(8)];
        let ok = unsafe {
            GetTokenInformation(
                token,
                TOKEN_USER,
                buf.as_mut_ptr() as *mut c_void,
                (buf.len() * 8) as u32,
                &mut needed,
            )
        };
        if ok == 0 {
            return None;
        }
        let user = unsafe { &*(buf.as_ptr() as *const SidAndAttributes) };
        if user.sid.is_null() {
            return None;
        }
        let mut name = vec![0u16; 256];
        let mut domain = vec![0u16; 256];
        let mut name_len = name.len() as u32;
        let mut domain_len = domain.len() as u32;
        let mut sid_use = 0u32;
        let ok = unsafe {
            LookupAccountSidW(
                std::ptr::null(),
                user.sid,
                name.as_mut_ptr(),
                &mut name_len,
                domain.as_mut_ptr(),
                &mut domain_len,
                &mut sid_use,
            )
        };
        if ok == 0 {
            return None;
        }
        let n = String::from_utf16_lossy(&name[..name_len as usize]);
        let d = String::from_utf16_lossy(&domain[..domain_len as usize]);
        if d.is_empty() {
            Some(n)
        } else {
            Some(format!("{d}\\{n}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push_u32(buf: &mut Vec<u8>, v: u32) {
        buf.extend_from_slice(&v.to_ne_bytes());
    }

    #[test]
    fn decodes_mib_port_network_byte_order() {
        let port_bytes = [0x1F, 0x90, 0x00, 0x00]; // 8080 big-endian in low 16 bits
        assert_eq!(decode_mib_port(u32::from_ne_bytes(port_bytes)), 8080);

        let port_5173 = [0x14, 0x35, 0x00, 0x00];
        assert_eq!(decode_mib_port(u32::from_ne_bytes(port_5173)), 5173);
    }

    #[test]
    fn parses_tcp_v4_table_binary_layout() {
        let mut buf = Vec::new();
        push_u32(&mut buf, 1); // count
        push_u32(&mut buf, 2); // MIB_TCP_STATE_LISTEN
        buf.extend_from_slice(&[127, 0, 0, 1]); // local addr
        buf.extend_from_slice(&[0x14, 0x35, 0x00, 0x00]); // port 5173
        buf.extend_from_slice(&[0, 0, 0, 0]); // remote addr
        buf.extend_from_slice(&[0xAA, 0xBB, 0x00, 0x00]); // ignored for LISTEN
        push_u32(&mut buf, 4242); // pid

        let rows = parse_tcp_v4_table(&buf);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].protocol, Protocol::Tcp);
        assert_eq!(rows[0].ip_version, IpVersion::V4);
        assert_eq!(rows[0].state, TcpState::Listen);
        assert_eq!(rows[0].local_addr.to_string(), "127.0.0.1");
        assert_eq!(rows[0].local_port, 5173);
        assert_eq!(rows[0].remote_port, 0);
        assert_eq!(rows[0].pid, 4242);
    }

    #[test]
    fn parses_tcp_v6_and_udp_v4_and_udp_v6_tables() {
        // TCPv6
        let mut tcp6 = Vec::new();
        push_u32(&mut tcp6, 1);
        tcp6.extend_from_slice(&Ipv6Addr::LOCALHOST.octets());
        push_u32(&mut tcp6, 0); // scope id
        tcp6.extend_from_slice(&[0x0B, 0xB8, 0x00, 0x00]); // port 3000
        tcp6.extend_from_slice(&Ipv6Addr::UNSPECIFIED.octets());
        push_u32(&mut tcp6, 0); // remote scope
        tcp6.extend_from_slice(&[0, 0, 0, 0]); // remote port
        push_u32(&mut tcp6, 2); // LISTEN
        push_u32(&mut tcp6, 1001);
        let r6 = parse_tcp_v6_table(&tcp6);
        assert_eq!(r6.len(), 1);
        assert_eq!(r6[0].local_addr.to_string(), "::1");
        assert_eq!(r6[0].local_port, 3000);
        assert_eq!(r6[0].pid, 1001);

        // UDPv4
        let mut udp4 = Vec::new();
        push_u32(&mut udp4, 1);
        udp4.extend_from_slice(&[0, 0, 0, 0]);
        udp4.extend_from_slice(&[0x14, 0xE9, 0x00, 0x00]); // 5353
        push_u32(&mut udp4, 777);
        let ru4 = parse_udp_v4_table(&udp4);
        assert_eq!(ru4.len(), 1);
        assert_eq!(ru4[0].protocol, Protocol::Udp);
        assert_eq!(ru4[0].local_port, 5353);
        assert_eq!(ru4[0].state, TcpState::Stateless);
        assert_eq!(ru4[0].pid, 777);

        // UDPv6
        let mut udp6 = Vec::new();
        push_u32(&mut udp6, 1);
        udp6.extend_from_slice(&Ipv6Addr::UNSPECIFIED.octets());
        push_u32(&mut udp6, 0);
        udp6.extend_from_slice(&[0x14, 0xE9, 0x00, 0x00]); // 5353
        push_u32(&mut udp6, 888);
        let ru6 = parse_udp_v6_table(&udp6);
        assert_eq!(ru6.len(), 1);
        assert_eq!(ru6[0].ip_version, IpVersion::V6);
        assert_eq!(ru6[0].local_port, 5353);
        assert_eq!(ru6[0].pid, 888);
    }

    #[test]
    fn truncated_buffers_do_not_panic() {
        assert!(parse_tcp_v4_table(&[]).is_empty());
        assert!(parse_tcp_v4_table(&[5, 0, 0, 0, 1, 2]).is_empty());
        assert!(parse_tcp_v6_table(&[2, 0, 0, 0, 0]).is_empty());
        assert!(parse_udp_v4_table(&[9, 0, 0, 0]).is_empty());
        assert!(parse_udp_v6_table(&[3, 0, 0, 0]).is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn live_windows_scan_succeeds_and_finds_self_process() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
        let port = listener.local_addr().unwrap().port();
        let my_pid = std::process::id();

        let mut scanner = PortScanner::new();
        let snap = scanner.scan();
        assert!(snap.error.is_none(), "scan error: {:?}", snap.error);
        assert!(snap.processes.contains_key(&my_pid), "self PID missing from snapshot");
        let found = snap
            .entries
            .iter()
            .find(|e| e.local_port == port && e.pid == my_pid && e.state == TcpState::Listen);
        assert!(found.is_some(), "expected bound port {port} owned by PID {my_pid} in live scan");
        let e = found.unwrap();
        assert!(!e.exe_path.is_empty(), "expected exe_path for self process");
        assert!(!e.cmdline.is_empty(), "expected cmdline for self process");
        assert!(!e.cwd.is_empty(), "expected cwd for self process");
        drop(listener);
    }
}
