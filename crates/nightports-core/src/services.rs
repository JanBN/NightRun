//! Dev Services runner: start/stop/restart local commands with bounded live stdout/stderr
//! ring buffers, auto-restart support, and automatic linking to live listening ports.
use crate::model::{DevServiceConfig, DevServiceState, LogStream, PortEntry, PortSnapshot, ServiceLogLine};
use crate::tree;
use chrono::Local;
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const MAX_LOG_LINES: usize = 1500;
const AUTO_RESTART_DELAY: Duration = Duration::from_secs(2);

pub struct ServiceRuntime {
    pub state: DevServiceState,
    pub pid: Option<u32>,
    pub exit_code: Option<i32>,
    pub started_at: Option<Instant>,
    pub restart_at: Option<Instant>,
    pub logs: Arc<Mutex<VecDeque<ServiceLogLine>>>,
    child: Option<Child>,
    manual_stop: bool,
}

impl Default for ServiceRuntime {
    fn default() -> Self {
        Self {
            state: DevServiceState::Stopped,
            pid: None,
            exit_code: None,
            started_at: None,
            restart_at: None,
            logs: Arc::new(Mutex::new(VecDeque::with_capacity(256))),
            child: None,
            manual_stop: false,
        }
    }
}

impl ServiceRuntime {
    pub fn push_log(&self, stream: LogStream, text: impl Into<String>) {
        push_log_line(&self.logs, stream, text.into());
    }

    pub fn clear_logs(&self) {
        if let Ok(mut guard) = self.logs.lock() {
            guard.clear();
        }
    }

    pub fn snapshot_logs(&self) -> Vec<ServiceLogLine> {
        self.logs
            .lock()
            .map(|g| g.iter().cloned().collect())
            .unwrap_or_default()
    }
}

pub fn push_log_line(buf: &Arc<Mutex<VecDeque<ServiceLogLine>>>, stream: LogStream, text: String) {
    if let Ok(mut guard) = buf.lock() {
        while guard.len() >= MAX_LOG_LINES {
            guard.pop_front();
        }
        guard.push_back(ServiceLogLine {
            timestamp: Local::now(),
            stream,
            text,
        });
    }
}

pub struct ServiceManager {
    pub runtimes: HashMap<String, ServiceRuntime>,
}

impl Default for ServiceManager {
    fn default() -> Self {
        Self::new()
    }
}

impl ServiceManager {
    pub fn new() -> Self {
        Self {
            runtimes: HashMap::new(),
        }
    }

    pub fn runtime(&self, id: &str) -> Option<&ServiceRuntime> {
        self.runtimes.get(id)
    }

    pub fn state(&self, id: &str) -> DevServiceState {
        self.runtimes
            .get(id)
            .map(|r| r.state)
            .unwrap_or(DevServiceState::Stopped)
    }

    pub fn running_count(&self) -> usize {
        self.runtimes.values().filter(|r| r.state.is_active()).count()
    }

    pub fn start(&mut self, cfg: &DevServiceConfig) -> Result<(), String> {
        if cfg.command.trim().is_empty() {
            return Err("Command cannot be empty.".to_string());
        }
        let rt = self.runtimes.entry(cfg.id.clone()).or_default();
        if rt.state.is_active() {
            return Ok(());
        }

        let mut cmd = build_command(&cfg.command, &cfg.working_dir);
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).stdin(Stdio::null());

        match cmd.spawn() {
            Ok(mut child) => {
                let pid = child.id();
                rt.pid = Some(pid);
                rt.exit_code = None;
                rt.started_at = Some(Instant::now());
                rt.restart_at = None;
                rt.manual_stop = false;
                rt.state = DevServiceState::Running;
                rt.push_log(
                    LogStream::System,
                    format!("▶ Started (PID {pid}): {}", cfg.command),
                );

                if let Some(stdout) = child.stdout.take() {
                    let logs = Arc::clone(&rt.logs);
                    thread::spawn(move || {
                        let reader = BufReader::new(stdout);
                        for line in reader.lines().map_while(Result::ok) {
                            push_log_line(&logs, LogStream::Stdout, line);
                        }
                    });
                }
                if let Some(stderr) = child.stderr.take() {
                    let logs = Arc::clone(&rt.logs);
                    thread::spawn(move || {
                        let reader = BufReader::new(stderr);
                        for line in reader.lines().map_while(Result::ok) {
                            push_log_line(&logs, LogStream::Stderr, line);
                        }
                    });
                }
                rt.child = Some(child);
                Ok(())
            }
            Err(e) => {
                rt.state = DevServiceState::Crashed;
                rt.push_log(LogStream::Stderr, format!("Failed to start: {e}"));
                Err(format!("Failed to start '{}': {e}", cfg.name))
            }
        }
    }

    pub fn stop(&mut self, id: &str, snapshot: &PortSnapshot) {
        let Some(rt) = self.runtimes.get_mut(id) else {
            return;
        };
        rt.manual_stop = true;
        rt.restart_at = None;
        if let Some(pid) = rt.pid {
            // Kill full process tree so child dev servers (e.g. npm -> node -> vite) exit cleanly.
            let _ = tree::kill_process_tree(pid, &snapshot.processes);
        }
        if let Some(mut child) = rt.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if rt.state != DevServiceState::Stopped {
            rt.push_log(LogStream::System, "■ Stopped by user.");
        }
        rt.pid = None;
        rt.started_at = None;
        rt.state = DevServiceState::Stopped;
    }

    pub fn restart(&mut self, cfg: &DevServiceConfig, snapshot: &PortSnapshot) -> Result<(), String> {
        self.stop(&cfg.id, snapshot);
        self.start(cfg)
    }

    pub fn start_all(&mut self, services: &[DevServiceConfig]) -> Vec<String> {
        let mut errs = Vec::new();
        for svc in services {
            if !self.state(&svc.id).is_active()
                && let Err(e) = self.start(svc)
            {
                errs.push(e);
            }
        }
        errs
    }

    pub fn stop_all(&mut self, snapshot: &PortSnapshot) {
        let ids: Vec<String> = self.runtimes.keys().cloned().collect();
        for id in ids {
            self.stop(&id, snapshot);
        }
    }

    pub fn clear_logs(&mut self, id: &str) {
        if let Some(rt) = self.runtimes.get(id) {
            rt.clear_logs();
        }
    }

    pub fn remove_service(&mut self, id: &str, snapshot: &PortSnapshot) {
        self.stop(id, snapshot);
        self.runtimes.remove(id);
    }

    /// Poll child processes for exit and trigger scheduled auto-restarts.
    /// Returns `true` if any state changed.
    pub fn poll(&mut self, services: &[DevServiceConfig]) -> bool {
        let cfg_map: HashMap<&str, &DevServiceConfig> =
            services.iter().map(|s| (s.id.as_str(), s)).collect();
        let mut to_restart = Vec::new();
        let mut changed = false;

        for (id, rt) in &mut self.runtimes {
            if let Some(child) = &mut rt.child {
                match child.try_wait() {
                    Ok(Some(status)) => {
                        let code = status.code();
                        rt.exit_code = code;
                        rt.child = None;
                        rt.pid = None;
                        rt.started_at = None;
                        changed = true;
                        let code_str = code.map(|c| c.to_string()).unwrap_or_else(|| "?".into());
                        if rt.manual_stop {
                            rt.state = DevServiceState::Stopped;
                        } else if cfg_map.get(id.as_str()).is_some_and(|c| c.auto_restart) {
                            rt.state = DevServiceState::Restarting;
                            rt.restart_at = Some(Instant::now() + AUTO_RESTART_DELAY);
                            rt.push_log(
                                LogStream::System,
                                format!("↻ Exited (code {code_str}). Auto-restarting in 2s…"),
                            );
                        } else {
                            rt.state = DevServiceState::Crashed;
                            rt.push_log(
                                LogStream::System,
                                format!("⚠ Process exited (code {code_str})."),
                            );
                        }
                    }
                    Ok(None) => {}
                    Err(_) => {}
                }
            } else if rt.state == DevServiceState::Restarting
                && let Some(when) = rt.restart_at
                && Instant::now() >= when
            {
                if let Some(cfg) = cfg_map.get(id.as_str()) {
                    to_restart.push((*cfg).clone());
                } else {
                    rt.state = DevServiceState::Stopped;
                    rt.restart_at = None;
                }
            }
        }

        for cfg in to_restart {
            let _ = self.start(&cfg);
            changed = true;
        }
        changed
    }
}

/// Automatically links a configured Dev Service to its live listening `PortEntry`, if any.
/// Priority:
/// 1. Listening port matching `service.expected_port`
/// 2. Listening port owned by the service's spawned PID or any of its descendants.
pub fn find_live_port<'a>(
    service: &DevServiceConfig,
    runtime: Option<&ServiceRuntime>,
    snapshot: &'a PortSnapshot,
) -> Option<&'a PortEntry> {
    if let Some(expected) = service.expected_port
        && let Some(entry) = snapshot
            .entries
            .iter()
            .find(|e| e.state.is_listening() && e.local_port == expected)
    {
        return Some(entry);
    }

    if let Some(pid) = runtime.and_then(|r| r.pid) {
        let mut owned: HashSet<u32> = HashSet::new();
        owned.insert(pid);
        for (desc_pid, _) in tree::descendants_with_depth(pid, &snapshot.processes) {
            owned.insert(desc_pid);
        }
        return snapshot
            .entries
            .iter()
            .find(|e| e.state.is_listening() && owned.contains(&e.pid));
    }
    None
}

#[cfg(windows)]
fn build_command(command: &str, working_dir: &str) -> Command {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

    let mut cmd = Command::new("cmd.exe");
    cmd.arg("/C").arg(command);
    if !working_dir.trim().is_empty() {
        cmd.current_dir(working_dir.trim());
    }
    cmd.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
    cmd
}

#[cfg(not(windows))]
fn build_command(command: &str, working_dir: &str) -> Command {
    let mut cmd = Command::new("sh");
    cmd.arg("-c").arg(command);
    if !working_dir.trim().is_empty() {
        cmd.current_dir(working_dir.trim());
    }
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{IpVersion, ProcessInfo, Protocol, TcpState};

    #[test]
    fn ring_buffer_caps_max_lines() {
        let buf = Arc::new(Mutex::new(VecDeque::new()));
        for i in 0..(MAX_LOG_LINES + 50) {
            push_log_line(&buf, LogStream::Stdout, format!("line {i}"));
        }
        let g = buf.lock().unwrap();
        assert_eq!(g.len(), MAX_LOG_LINES);
        assert_eq!(g.front().unwrap().text, "line 50");
        assert_eq!(g.back().unwrap().text, format!("line {}", MAX_LOG_LINES + 49));
    }

    #[test]
    fn links_service_to_expected_or_descendant_port() {
        let mut snap = PortSnapshot::default();
        snap.processes.insert(
            100,
            ProcessInfo {
                pid: 100,
                ppid: 1,
                name: "cmd.exe".into(),
                ..Default::default()
            },
        );
        snap.processes.insert(
            200,
            ProcessInfo {
                pid: 200,
                ppid: 100,
                name: "node.exe".into(),
                ..Default::default()
            },
        );
        snap.entries.push(PortEntry {
            protocol: Protocol::Tcp,
            ip_version: IpVersion::V4,
            local_addr: "127.0.0.1".into(),
            local_port: 5173,
            remote_addr: "0.0.0.0".into(),
            remote_port: 0,
            state: TcpState::Listen,
            pid: 200,
            process_name: "node.exe".into(),
            exe_path: String::new(),
            cmdline: String::new(),
            cwd: String::new(),
            project_hint: String::new(),
            port_label: "Vite".into(),
            cpu_percent: 0.0,
            memory_mb: 100.0,
            is_system: false,
            is_elevated: false,
            is_dev: true,
            first_seen_ms: 0,
            is_new: false,
        });

        let svc_expected = DevServiceConfig {
            expected_port: Some(5173),
            ..Default::default()
        };
        assert_eq!(find_live_port(&svc_expected, None, &snap).unwrap().local_port, 5173);

        let svc_pid = DevServiceConfig {
            expected_port: None,
            ..Default::default()
        };
        let rt = ServiceRuntime {
            pid: Some(100),
            ..Default::default()
        };
        assert_eq!(find_live_port(&svc_pid, Some(&rt), &snap).unwrap().pid, 200);
    }
}
