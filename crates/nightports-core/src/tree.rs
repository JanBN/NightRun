//! Process tree resolution and safe process / process-tree termination.
use crate::model::ProcessInfo;
use std::collections::{HashMap, HashSet};

/// Build a mapping of `ppid -> Vec<child_pid>` sorted by child PID.
pub fn children_map(processes: &HashMap<u32, ProcessInfo>) -> HashMap<u32, Vec<u32>> {
    let mut map: HashMap<u32, Vec<u32>> = HashMap::new();
    for info in processes.values() {
        if info.pid != 0 && info.ppid != info.pid {
            map.entry(info.ppid).or_default().push(info.pid);
        }
    }
    for kids in map.values_mut() {
        kids.sort_unstable();
    }
    map
}

/// Returns the ancestor chain from root down to (and excluding) `pid`.
/// Cycle-safe against reused Windows PIDs.
pub fn ancestors(pid: u32, processes: &HashMap<u32, ProcessInfo>) -> Vec<u32> {
    let mut chain = Vec::new();
    let mut visited = HashSet::new();
    visited.insert(pid);
    let mut curr = pid;
    while let Some(info) = processes.get(&curr) {
        let ppid = info.ppid;
        if ppid == 0 || ppid == curr || !visited.insert(ppid) {
            break;
        }
        if !processes.contains_key(&ppid) {
            break;
        }
        chain.push(ppid);
        curr = ppid;
    }
    chain.reverse();
    chain
}

/// Returns all descendant PIDs of `root_pid` (excluding `root_pid`) as `(pid, depth)`.
/// Cycle-safe.
pub fn descendants_with_depth(root_pid: u32, processes: &HashMap<u32, ProcessInfo>) -> Vec<(u32, usize)> {
    let map = children_map(processes);
    let mut out = Vec::new();
    let mut visited = HashSet::new();
    visited.insert(root_pid);

    fn walk(
        pid: u32,
        depth: usize,
        map: &HashMap<u32, Vec<u32>>,
        visited: &mut HashSet<u32>,
        out: &mut Vec<(u32, usize)>,
    ) {
        if let Some(kids) = map.get(&pid) {
            for &kid in kids {
                if visited.insert(kid) {
                    out.push((kid, depth));
                    walk(kid, depth + 1, map, visited, out);
                }
            }
        }
    }

    walk(root_pid, 1, &map, &mut visited, &mut out);
    out
}

/// Returns `root_pid` and all its descendants ordered bottom-up (leaves first)
/// so killing a process tree terminates children before their parent.
pub fn kill_order(root_pid: u32, processes: &HashMap<u32, ProcessInfo>) -> Vec<u32> {
    let mut order: Vec<u32> = descendants_with_depth(root_pid, processes)
        .into_iter()
        .map(|(pid, _)| pid)
        .collect();
    order.reverse();
    order.push(root_pid);
    order
}

/// Kill a single process by PID. Refuses PID 0, PID 4, and NightPorts itself.
pub fn kill_process(pid: u32) -> Result<(), String> {
    if pid == 0 || pid == 4 {
        return Err("Refusing to terminate Windows kernel/idle process.".to_string());
    }
    if pid == std::process::id() {
        return Err("Refusing to terminate NightPorts itself.".to_string());
    }
    platform_terminate(pid)
}

/// Kill a process and all its descendants (children first) using a live process snapshot.
/// Returns `(killed_count, errors)`.
pub fn kill_process_tree(root_pid: u32, processes: &HashMap<u32, ProcessInfo>) -> (usize, Vec<String>) {
    let self_pid = std::process::id();
    let order = kill_order(root_pid, processes);
    let mut killed = 0usize;
    let mut errors = Vec::new();
    for pid in order {
        if pid == 0 || pid == 4 || pid == self_pid {
            continue;
        }
        match platform_terminate(pid) {
            Ok(()) => killed += 1,
            Err(e) => {
                // Only surface root errors loudly or append all failures concisely.
                errors.push(format!("PID {pid}: {e}"));
            }
        }
    }
    (killed, errors)
}

#[cfg(windows)]
fn platform_terminate(pid: u32) -> Result<(), String> {
    use std::ffi::c_void;
    const PROCESS_TERMINATE: u32 = 0x0001;

    #[link(name = "kernel32", kind = "raw-dylib")]
    unsafe extern "system" {
        fn OpenProcess(desired_access: u32, inherit_handle: i32, process_id: u32) -> *mut c_void;
        fn TerminateProcess(process: *mut c_void, exit_code: u32) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
        fn GetLastError() -> u32;
    }

    // SAFETY: Standard Win32 OpenProcess -> TerminateProcess -> CloseHandle sequence.
    unsafe {
        let handle = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if handle.is_null() {
            let err = GetLastError();
            return Err(match err {
                5 => "Access denied (try running NightPorts as Administrator)".to_string(),
                87 => "Process is no longer running".to_string(),
                _ => format!("OpenProcess failed (Win32 error {err})"),
            });
        }
        let ok = TerminateProcess(handle, 1);
        let err = if ok == 0 { GetLastError() } else { 0 };
        CloseHandle(handle);
        if ok == 0 {
            Err(format!("TerminateProcess failed (Win32 error {err})"))
        } else {
            Ok(())
        }
    }
}

#[cfg(not(windows))]
fn platform_terminate(_pid: u32) -> Result<(), String> {
    Err("Process termination is only implemented on Windows".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_proc(pid: u32, ppid: u32, name: &str) -> (u32, ProcessInfo) {
        (
            pid,
            ProcessInfo {
                pid,
                ppid,
                name: name.into(),
                ..Default::default()
            },
        )
    }

    #[test]
    fn resolves_ancestors_and_descendants_and_kill_order() {
        let procs: HashMap<u32, ProcessInfo> = [
            mk_proc(100, 1, "explorer.exe"),
            mk_proc(200, 100, "wt.exe"),
            mk_proc(300, 200, "pwsh.exe"),
            mk_proc(400, 300, "npm.exe"),
            mk_proc(500, 400, "node.exe"),
            mk_proc(501, 400, "esbuild.exe"),
        ]
        .into_iter()
        .collect();

        assert_eq!(ancestors(500, &procs), vec![100, 200, 300, 400]);
        assert_eq!(descendants_with_depth(400, &procs), vec![(500, 1), (501, 1)]);
        assert_eq!(kill_order(300, &procs), vec![501, 500, 400, 300]);
    }

    #[test]
    fn handles_cycles_safely() {
        let procs: HashMap<u32, ProcessInfo> = [
            mk_proc(10, 20, "a.exe"),
            mk_proc(20, 10, "b.exe"),
        ]
        .into_iter()
        .collect();
        assert_eq!(ancestors(10, &procs), vec![20]);
        assert_eq!(descendants_with_depth(10, &procs), vec![(20, 1)]);
    }

    #[test]
    fn refuses_to_kill_system_and_self() {
        assert!(kill_process(0).is_err());
        assert!(kill_process(4).is_err());
        assert!(kill_process(std::process::id()).is_err());
    }
}
