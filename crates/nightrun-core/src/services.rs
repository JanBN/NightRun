//! Dev Services runner: start/stop/restart local commands with bounded live stdout/stderr
//! ring buffers, auto-restart support, and automatic linking to live listening ports.
use crate::model::{
    DevServiceConfig, DevServiceState, LogStream, PortEntry, PortSnapshot, ServiceColor,
    ServiceIcon, ServiceLogLine, ServiceRunner,
};
use crate::tree;
use chrono::Local;
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const MAX_LOG_LINES: usize = 1500;
const AUTO_RESTART_DELAY: Duration = Duration::from_secs(2);

#[derive(Default)]
pub struct LogCounters {
    pub stderr: AtomicUsize,
    pub errors: AtomicUsize,
    pub warnings: AtomicUsize,
}

impl LogCounters {
    pub fn reset(&self) {
        self.stderr.store(0, Ordering::Relaxed);
        self.errors.store(0, Ordering::Relaxed);
        self.warnings.store(0, Ordering::Relaxed);
    }

    pub fn record(&self, stream: LogStream, text: &str) {
        if stream == LogStream::Stderr {
            self.stderr.fetch_add(1, Ordering::Relaxed);
        }
        if is_error_line(stream, text) {
            self.errors.fetch_add(1, Ordering::Relaxed);
        } else if is_warning_line(text) {
            self.warnings.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// Returns true if a log line looks like an error (stderr or error keyword).
pub fn is_error_line(stream: LogStream, text: &str) -> bool {
    if stream == LogStream::Stderr {
        return true;
    }
    if stream == LogStream::System {
        return text.starts_with('⚠') || text.starts_with("Failed");
    }
    let lower = text.to_ascii_lowercase();
    lower.contains("error:")
        || lower.contains("[error]")
        || lower.contains(" err ")
        || lower.contains("exception")
        || lower.contains("traceback")
        || lower.contains("panic")
        || lower.contains("eaddrinuse")
        || lower.contains("enoent")
        || lower.contains("fatal:")
        || lower.contains("failed to compile")
        || lower.contains("build failed")
        || lower.contains("command failed")
}

/// Returns true if a log line looks like a warning.
pub fn is_warning_line(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("warn:")
        || lower.contains("[warn]")
        || lower.contains("warning:")
        || lower.contains("[warning]")
}

pub struct ServiceRuntime {
    pub state: DevServiceState,
    pub pid: Option<u32>,
    pub exit_code: Option<i32>,
    pub started_at: Option<Instant>,
    pub ended_at: Option<Instant>,
    pub restart_at: Option<Instant>,
    pub logs: Arc<Mutex<VecDeque<ServiceLogLine>>>,
    pub counters: Arc<LogCounters>,
    child: Option<Child>,
    descendant_pids: HashSet<u32>,
    active_streams: Arc<AtomicUsize>,
    manual_stop: bool,
}

impl Default for ServiceRuntime {
    fn default() -> Self {
        Self {
            state: DevServiceState::Stopped,
            pid: None,
            exit_code: None,
            started_at: None,
            ended_at: None,
            restart_at: None,
            logs: Arc::new(Mutex::new(VecDeque::with_capacity(256))),
            counters: Arc::new(LogCounters::default()),
            child: None,
            descendant_pids: HashSet::new(),
            active_streams: Arc::new(AtomicUsize::new(0)),
            manual_stop: false,
        }
    }
}

impl ServiceRuntime {
    pub fn push_log(&self, stream: LogStream, text: impl Into<String>) {
        let s = text.into();
        self.counters.record(stream, &s);
        push_log_line(&self.logs, stream, s);
    }

    pub fn clear_logs(&self) {
        self.counters.reset();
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

    pub fn stderr_count(&self) -> usize {
        self.counters.stderr.load(Ordering::Relaxed)
    }

    pub fn error_count(&self) -> usize {
        self.counters.errors.load(Ordering::Relaxed)
    }

    pub fn warning_count(&self) -> usize {
        self.counters.warnings.load(Ordering::Relaxed)
    }

    pub fn has_errors(&self) -> bool {
        self.state == DevServiceState::Crashed
            || self.error_count() > 0
            || self.exit_code.is_some_and(|c| c != 0)
    }

    pub fn is_ended(&self) -> bool {
        !self.state.is_active()
    }

    pub fn elapsed(&self) -> Option<Duration> {
        let started = self.started_at?;
        let end = self.ended_at.unwrap_or_else(Instant::now);
        Some(end.saturating_duration_since(started))
    }

    pub fn uptime_display(&self) -> Option<String> {
        let secs = self.elapsed()?.as_secs();
        Some(if secs < 60 {
            format!("{secs}s")
        } else if secs < 3600 {
            format!("{}m {:02}s", secs / 60, secs % 60)
        } else {
            format!("{}h {:02}m", secs / 3600, (secs % 3600) / 60)
        })
    }

    /// Compact stopwatch format for service tabs: `0:05`, `12:34`, `1:02:05`.
    pub fn timer_display(&self) -> Option<String> {
        let secs = self.elapsed()?.as_secs();
        let h = secs / 3600;
        let m = (secs % 3600) / 60;
        let s = secs % 60;
        Some(if h > 0 {
            format!("{h}:{m:02}:{s:02}")
        } else {
            format!("{m}:{s:02}")
        })
    }
}

/// A single launch instance (tab) of a configured `DevServiceConfig`.
/// Multiple instances of the same service can run concurrently in separate tabs.
pub struct ServiceRun {
    pub run_id: u64,
    pub service_id: String,
    pub run_number: u32,
    pub name: String,
    pub command: String,
    pub working_dir: String,
    pub runner: ServiceRunner,
    pub color: ServiceColor,
    pub icon: ServiceIcon,
    pub pinned: bool,
    pub runtime: ServiceRuntime,
}

impl ServiceRun {
    pub fn tab_title(&self) -> String {
        if self.run_number > 1 {
            format!("{} #{}", self.name, self.run_number)
        } else {
            self.name.clone()
        }
    }

    pub fn is_active(&self) -> bool {
        self.runtime.state.is_active()
    }

    pub fn is_ended(&self) -> bool {
        !self.runtime.state.is_active()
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
    pub runs: Vec<ServiceRun>,
    next_run_id: u64,
    per_service_seq: HashMap<String, u32>,
}

impl Default for ServiceManager {
    fn default() -> Self {
        Self::new()
    }
}

struct StreamGuard(Arc<AtomicUsize>);

impl Drop for StreamGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}

fn spawn_stream_reader<R: std::io::Read + Send + 'static>(
    reader: R,
    stream: LogStream,
    logs: Arc<Mutex<VecDeque<ServiceLogLine>>>,
    counters: Arc<LogCounters>,
    active_streams: &Arc<AtomicUsize>,
) {
    active_streams.fetch_add(1, Ordering::Release);
    let guard_counter = Arc::clone(active_streams);
    thread::spawn(move || {
        let _guard = StreamGuard(guard_counter);
        let reader = BufReader::new(reader);
        for line in reader.lines().map_while(Result::ok) {
            counters.record(stream, &line);
            push_log_line(&logs, stream, line);
        }
    });
}

fn spawn_into_runtime(rt: &mut ServiceRuntime, cfg: &DevServiceConfig) -> Result<(), String> {
    let mut cmd = build_command(&cfg.command, &cfg.working_dir, cfg.runner);
    cmd.stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(Stdio::null());

    match cmd.spawn() {
        Ok(mut child) => {
            let pid = child.id();
            rt.pid = Some(pid);
            rt.descendant_pids.clear();
            rt.active_streams = Arc::new(AtomicUsize::new(0));
            rt.exit_code = None;
            rt.started_at = Some(Instant::now());
            rt.ended_at = None;
            rt.restart_at = None;
            rt.manual_stop = false;
            rt.state = DevServiceState::Running;
            rt.push_log(
                LogStream::System,
                format!("▶ Started (PID {pid}): {}", cfg.command),
            );

            if let Some(stdout) = child.stdout.take() {
                spawn_stream_reader(
                    stdout,
                    LogStream::Stdout,
                    Arc::clone(&rt.logs),
                    Arc::clone(&rt.counters),
                    &rt.active_streams,
                );
            }
            if let Some(stderr) = child.stderr.take() {
                spawn_stream_reader(
                    stderr,
                    LogStream::Stderr,
                    Arc::clone(&rt.logs),
                    Arc::clone(&rt.counters),
                    &rt.active_streams,
                );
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

fn refresh_descendants(rt: &mut ServiceRuntime, processes: &HashMap<u32, crate::model::ProcessInfo>) {
    if processes.is_empty() {
        return;
    }
    rt.descendant_pids
        .retain(|pid| processes.contains_key(pid));

    let mut seeds: Vec<u32> = rt.descendant_pids.iter().copied().collect();
    if let Some(root_pid) = rt.pid {
        // Only walk from `root_pid` if the direct child is still alive OR `root_pid`
        // hasn't been reused by an unrelated OS process.
        if rt.child.is_some() || !processes.contains_key(&root_pid) {
            seeds.push(root_pid);
        }
    }
    for seed in seeds {
        for (desc_pid, _) in tree::descendants_with_depth(seed, processes) {
            rt.descendant_pids.insert(desc_pid);
        }
    }
}

fn stop_runtime(rt: &mut ServiceRuntime, snapshot: &PortSnapshot) {
    rt.manual_stop = true;
    rt.restart_at = None;
    let live_procs = crate::scanner::snapshot_process_list();
    let procs = if live_procs.is_empty() {
        &snapshot.processes
    } else {
        &live_procs
    };
    refresh_descendants(rt, procs);
    for dpid in rt.descendant_pids.drain() {
        let _ = tree::kill_process_tree(dpid, procs);
    }
    if let Some(pid) = rt.pid {
        if rt.child.is_some() {
            // Kill full process tree so child dev servers (e.g. npm -> node -> vite) exit cleanly.
            let _ = tree::kill_process_tree(pid, procs);
        } else if !procs.contains_key(&pid) {
            for (desc_pid, _) in tree::descendants_with_depth(pid, procs) {
                let _ = tree::kill_process_tree(desc_pid, procs);
            }
        }
    }
    if let Some(mut child) = rt.child.take() {
        let _ = child.kill();
        let _ = child.wait();
    }
    if rt.state != DevServiceState::Stopped {
        rt.push_log(LogStream::System, "■ Stopped by user.");
    }
    rt.pid = None;
    if rt.started_at.is_some() && rt.ended_at.is_none() {
        rt.ended_at = Some(Instant::now());
    }
    rt.state = DevServiceState::Stopped;
}

impl ServiceManager {
    pub fn new() -> Self {
        Self {
            runs: Vec::new(),
            next_run_id: 1,
            per_service_seq: HashMap::new(),
        }
    }

    pub fn run(&self, run_id: u64) -> Option<&ServiceRun> {
        self.runs.iter().find(|r| r.run_id == run_id)
    }

    pub fn run_mut(&mut self, run_id: u64) -> Option<&mut ServiceRun> {
        self.runs.iter_mut().find(|r| r.run_id == run_id)
    }

    pub fn runtime(&self, service_id: &str) -> Option<&ServiceRuntime> {
        self.latest_run_for_service(service_id).map(|r| &r.runtime)
    }

    pub fn runs_for_service(&self, service_id: &str) -> Vec<&ServiceRun> {
        self.runs
            .iter()
            .filter(|r| r.service_id == service_id)
            .collect()
    }

    pub fn latest_run_for_service(&self, service_id: &str) -> Option<&ServiceRun> {
        self.runs
            .iter()
            .rev()
            .find(|r| r.service_id == service_id && r.is_active())
            .or_else(|| self.runs.iter().rev().find(|r| r.service_id == service_id))
    }

    pub fn service_running_count(&self, service_id: &str) -> usize {
        self.runs
            .iter()
            .filter(|r| r.service_id == service_id && r.is_active())
            .count()
    }

    pub fn service_error_count(&self, service_id: &str) -> usize {
        self.runs
            .iter()
            .filter(|r| r.service_id == service_id)
            .map(|r| r.runtime.error_count())
            .sum()
    }

    pub fn service_has_errors(&self, service_id: &str) -> bool {
        self.runs
            .iter()
            .any(|r| r.service_id == service_id && r.runtime.has_errors())
    }

    pub fn state(&self, service_id: &str) -> DevServiceState {
        if self
            .runs
            .iter()
            .any(|r| r.service_id == service_id && r.runtime.state == DevServiceState::Running)
        {
            return DevServiceState::Running;
        }
        if let Some(r) = self
            .runs
            .iter()
            .find(|r| r.service_id == service_id && r.runtime.state.is_active())
        {
            return r.runtime.state;
        }
        self.latest_run_for_service(service_id)
            .map(|r| r.runtime.state)
            .unwrap_or(DevServiceState::Stopped)
    }

    pub fn running_count(&self) -> usize {
        self.runs.iter().filter(|r| r.is_active()).count()
    }

    pub fn ended_run_count(&self) -> usize {
        self.runs.iter().filter(|r| r.is_ended() && !r.pinned).count()
    }

    pub fn error_service_count(&self) -> usize {
        let mut seen: HashSet<&str> = HashSet::new();
        for r in &self.runs {
            if r.runtime.has_errors() {
                seen.insert(r.service_id.as_str());
            }
        }
        seen.len()
    }

    /// Config behind `service_id`: the configured service, else (a script launched
    /// without saving it) rebuilt from its run tab.
    pub fn config_for(
        &self,
        services: &[DevServiceConfig],
        service_id: &str,
    ) -> Option<DevServiceConfig> {
        services
            .iter()
            .find(|s| s.id == service_id)
            .cloned()
            .or_else(|| {
                let run = self.latest_run_for_service(service_id)?;
                Some(DevServiceConfig {
                    id: run.service_id.clone(),
                    name: run.name.clone(),
                    command: run.command.clone(),
                    working_dir: run.working_dir.clone(),
                    runner: run.runner,
                    color: run.color,
                    icon: run.icon,
                    ..Default::default()
                })
            })
    }

    /// Always spawn a new run tab for `cfg` (allows running the same service multiple times).
    pub fn start_new_run(&mut self, cfg: &DevServiceConfig) -> Result<u64, String> {
        if cfg.command.trim().is_empty() {
            return Err("Command cannot be empty.".to_string());
        }
        let run_id = self.next_run_id;
        self.next_run_id += 1;
        let seq = self.per_service_seq.entry(cfg.id.clone()).or_insert(0);
        *seq += 1;
        let run_number = *seq;

        let mut rt = ServiceRuntime::default();
        let spawn_res = spawn_into_runtime(&mut rt, cfg);

        self.runs.push(ServiceRun {
            run_id,
            service_id: cfg.id.clone(),
            run_number,
            name: cfg.name.clone(),
            command: cfg.command.clone(),
            working_dir: cfg.working_dir.clone(),
            runner: effective_runner(cfg),
            color: cfg.color,
            icon: cfg.icon,
            pinned: false,
            runtime: rt,
        });

        match spawn_res {
            Ok(()) => Ok(run_id),
            Err(e) => Err(e),
        }
    }

    /// Reuse the most recent stopped/crashed tab for `cfg` if one exists;
    /// otherwise open a new run tab (including when all existing tabs are still active).
    pub fn start_or_reuse_run(
        &mut self,
        cfg: &DevServiceConfig,
        snapshot: &PortSnapshot,
    ) -> Result<u64, String> {
        if let Some(run_id) = self
            .runs
            .iter()
            .rev()
            .find(|r| r.service_id == cfg.id && !r.is_active())
            .map(|r| r.run_id)
        {
            self.restart_run(run_id, cfg, snapshot).map(|()| run_id)
        } else {
            self.start_new_run(cfg)
        }
    }

    pub fn start(&mut self, cfg: &DevServiceConfig) -> Result<(), String> {
        self.start_or_reuse_run(cfg, &PortSnapshot::default())
            .map(|_| ())
    }

    pub fn stop_run(&mut self, run_id: u64, snapshot: &PortSnapshot) {
        if let Some(run) = self.runs.iter_mut().find(|r| r.run_id == run_id) {
            stop_runtime(&mut run.runtime, snapshot);
        }
    }

    pub fn restart_run(
        &mut self,
        run_id: u64,
        cfg: &DevServiceConfig,
        snapshot: &PortSnapshot,
    ) -> Result<(), String> {
        if let Some(run) = self.runs.iter_mut().find(|r| r.run_id == run_id) {
            stop_runtime(&mut run.runtime, snapshot);
            run.name = cfg.name.clone();
            run.command = cfg.command.clone();
            run.working_dir = cfg.working_dir.clone();
            run.runner = effective_runner(cfg);
            run.color = cfg.color;
            run.icon = cfg.icon;
            run.runtime
                .push_log(LogStream::System, "↻ Restarting instance…");
            spawn_into_runtime(&mut run.runtime, cfg)
        } else {
            self.start_new_run(cfg).map(|_| ())
        }
    }

    pub fn stop(&mut self, service_id: &str, snapshot: &PortSnapshot) {
        for run in &mut self.runs {
            if run.service_id == service_id && run.is_active() {
                stop_runtime(&mut run.runtime, snapshot);
            }
        }
    }

    /// Stop any active runs for `cfg.id` and restart in the most recent tab (or open one if none).
    pub fn restart_latest_run(
        &mut self,
        cfg: &DevServiceConfig,
        snapshot: &PortSnapshot,
    ) -> Result<u64, String> {
        let target_run_id = self
            .runs
            .iter()
            .rev()
            .find(|r| r.service_id == cfg.id && r.is_active())
            .or_else(|| self.runs.iter().rev().find(|r| r.service_id == cfg.id))
            .map(|r| r.run_id);

        if let Some(target_id) = target_run_id {
            for run in &mut self.runs {
                if run.service_id == cfg.id && run.run_id != target_id && run.is_active() {
                    stop_runtime(&mut run.runtime, snapshot);
                }
            }
            self.restart_run(target_id, cfg, snapshot)
                .map(|()| target_id)
        } else {
            self.start_new_run(cfg)
        }
    }

    pub fn restart(&mut self, cfg: &DevServiceConfig, snapshot: &PortSnapshot) -> Result<(), String> {
        self.restart_latest_run(cfg, snapshot).map(|_| ())
    }

    pub fn close_run(&mut self, run_id: u64, snapshot: &PortSnapshot) {
        if let Some(pos) = self.runs.iter().position(|r| r.run_id == run_id) {
            let mut run = self.runs.remove(pos);
            if run.is_active() {
                stop_runtime(&mut run.runtime, snapshot);
            }
        }
    }

    pub fn close_all_ended(&mut self) -> usize {
        let before = self.runs.len();
        self.runs.retain(|r| r.is_active() || r.pinned);
        before - self.runs.len()
    }

    pub fn close_others(&mut self, keep_run_id: u64, snapshot: &PortSnapshot) {
        let ids: Vec<u64> = self
            .runs
            .iter()
            .filter(|r| r.run_id != keep_run_id && !r.pinned)
            .map(|r| r.run_id)
            .collect();
        for id in ids {
            self.close_run(id, snapshot);
        }
    }

    pub fn close_left(&mut self, run_id: u64, snapshot: &PortSnapshot) {
        let Some(pos) = self.runs.iter().position(|r| r.run_id == run_id) else {
            return;
        };
        let ids: Vec<u64> = self.runs[..pos]
            .iter()
            .filter(|r| !r.pinned)
            .map(|r| r.run_id)
            .collect();
        for id in ids {
            self.close_run(id, snapshot);
        }
    }

    pub fn close_right(&mut self, run_id: u64, snapshot: &PortSnapshot) {
        let Some(pos) = self.runs.iter().position(|r| r.run_id == run_id) else {
            return;
        };
        let ids: Vec<u64> = self.runs[pos + 1..]
            .iter()
            .filter(|r| !r.pinned)
            .map(|r| r.run_id)
            .collect();
        for id in ids {
            self.close_run(id, snapshot);
        }
    }

    pub fn toggle_pin_run(&mut self, run_id: u64) {
        if let Some(pos) = self.runs.iter().position(|r| r.run_id == run_id) {
            self.runs[pos].pinned = !self.runs[pos].pinned;
            self.runs.sort_by_key(|r| !r.pinned);
        }
    }

    pub fn set_run_color(&mut self, run_id: u64, color: ServiceColor) {
        if let Some(run) = self.runs.iter_mut().find(|r| r.run_id == run_id) {
            run.color = color;
        }
    }

    pub fn set_run_icon(&mut self, run_id: u64, icon: ServiceIcon) {
        if let Some(run) = self.runs.iter_mut().find(|r| r.run_id == run_id) {
            run.icon = icon;
        }
    }

    pub fn move_run(&mut self, run_id: u64, target_run_id: u64, after: bool) {
        if run_id == target_run_id {
            return;
        }
        let Some(from_idx) = self.runs.iter().position(|r| r.run_id == run_id) else {
            return;
        };
        let Some(to_idx_raw) = self.runs.iter().position(|r| r.run_id == target_run_id) else {
            return;
        };
        // Keep pinned tabs grouped at the front.
        if self.runs[from_idx].pinned != self.runs[to_idx_raw].pinned {
            return;
        }
        let item = self.runs.remove(from_idx);
        let to_idx = self
            .runs
            .iter()
            .position(|r| r.run_id == target_run_id)
            .map(|i| if after { i + 1 } else { i })
            .unwrap_or(self.runs.len());
        self.runs.insert(to_idx.min(self.runs.len()), item);
    }

    pub fn start_all(&mut self, services: &[DevServiceConfig]) -> Vec<String> {
        let mut errs = Vec::new();
        for svc in services {
            if !self.state(&svc.id).is_active()
                && let Err(e) = self.start_new_run(svc)
            {
                errs.push(e);
            }
        }
        errs
    }

    pub fn stop_all(&mut self, snapshot: &PortSnapshot) {
        for run in &mut self.runs {
            if run.is_active() {
                stop_runtime(&mut run.runtime, snapshot);
            }
        }
    }

    pub fn start_ids(&mut self, services: &[DevServiceConfig], ids: &[String]) -> Vec<String> {
        let mut errs = Vec::new();
        for id in ids {
            if let Some(svc) = services.iter().find(|s| s.id == *id)
                && !self.state(&svc.id).is_active()
                && let Err(e) = self.start_new_run(svc)
            {
                errs.push(e);
            }
        }
        errs
    }

    pub fn stop_ids(&mut self, ids: &[String], snapshot: &PortSnapshot) {
        for id in ids {
            self.stop(id, snapshot);
        }
    }

    pub fn clear_logs(&mut self, service_id: &str) {
        for run in &self.runs {
            if run.service_id == service_id {
                run.runtime.clear_logs();
            }
        }
    }

    pub fn clear_run_logs(&mut self, run_id: u64) {
        if let Some(run) = self.runs.iter().find(|r| r.run_id == run_id) {
            run.runtime.clear_logs();
        }
    }

    pub fn remove_service(&mut self, service_id: &str, snapshot: &PortSnapshot) {
        for run in &mut self.runs {
            if run.service_id == service_id && run.is_active() {
                stop_runtime(&mut run.runtime, snapshot);
            }
        }
        self.runs.retain(|r| r.service_id != service_id);
    }

    /// Poll child processes for exit and trigger scheduled auto-restarts.
    /// Keeps a run active while descendant processes or stdio streams are still alive
    /// (e.g. when a `.bat` launcher exits after spawning a background server).
    /// Returns `true` if any state changed.
    pub fn poll(&mut self, services: &[DevServiceConfig], snapshot: &PortSnapshot) -> bool {
        let cfg_map: HashMap<&str, &DevServiceConfig> =
            services.iter().map(|s| (s.id.as_str(), s)).collect();
        let mut to_restart: Vec<(u64, DevServiceConfig)> = Vec::new();
        let mut changed = false;

        fn finalize_exit(rt: &mut ServiceRuntime, auto_restart: bool) {
            rt.pid = None;
            rt.descendant_pids.clear();
            if rt.started_at.is_some() && rt.ended_at.is_none() {
                rt.ended_at = Some(Instant::now());
            }
            let code = rt.exit_code;
            let code_str = code.map(|c| c.to_string()).unwrap_or_else(|| "?".into());
            if rt.manual_stop {
                rt.state = DevServiceState::Stopped;
            } else if auto_restart {
                rt.state = DevServiceState::Restarting;
                rt.restart_at = Some(Instant::now() + AUTO_RESTART_DELAY);
                rt.push_log(
                    LogStream::System,
                    format!("↻ Exited (code {code_str}). Auto-restarting in 2s…"),
                );
            } else if code == Some(0) {
                rt.state = DevServiceState::Stopped;
                rt.push_log(LogStream::System, "✓ Process exited cleanly (code 0).");
            } else {
                rt.state = DevServiceState::Crashed;
                rt.push_log(
                    LogStream::System,
                    format!("⚠ Process exited (code {code_str})."),
                );
            }
        }

        for run in &mut self.runs {
            let rt = &mut run.runtime;
            let auto_restart = cfg_map
                .get(run.service_id.as_str())
                .is_some_and(|c| c.auto_restart);

            if let Some(child) = &mut rt.child {
                match child.try_wait() {
                    Ok(Some(status)) => {
                        rt.exit_code = status.code();
                        rt.child = None;
                        refresh_descendants(rt, &snapshot.processes);
                        if rt.active_streams.load(Ordering::Acquire) == 0
                            && rt.descendant_pids.is_empty()
                        {
                            finalize_exit(rt, auto_restart);
                            changed = true;
                        }
                    }
                    Ok(None) => {
                        refresh_descendants(rt, &snapshot.processes);
                    }
                    Err(_) => {}
                }
            } else if rt.state == DevServiceState::Running {
                refresh_descendants(rt, &snapshot.processes);
                if rt.active_streams.load(Ordering::Acquire) == 0
                    && rt.descendant_pids.is_empty()
                {
                    finalize_exit(rt, auto_restart);
                    changed = true;
                }
            } else if rt.state == DevServiceState::Restarting
                && let Some(when) = rt.restart_at
                && Instant::now() >= when
            {
                if let Some(cfg) = cfg_map.get(run.service_id.as_str()) {
                    to_restart.push((run.run_id, (*cfg).clone()));
                } else {
                    rt.state = DevServiceState::Stopped;
                    rt.restart_at = None;
                }
            }
        }

        for (run_id, cfg) in to_restart {
            if let Some(run) = self.runs.iter_mut().find(|r| r.run_id == run_id) {
                let _ = spawn_into_runtime(&mut run.runtime, &cfg);
                changed = true;
            }
        }
        changed
    }
}

/// Collects all PIDs belonging to `runtime`'s spawned process tree.
fn collect_owned_pids(runtime: &ServiceRuntime, snapshot: &PortSnapshot) -> HashSet<u32> {
    let mut owned: HashSet<u32> = runtime.descendant_pids.iter().copied().collect();
    if let Some(pid) = runtime.pid {
        owned.insert(pid);
        for (desc_pid, _) in tree::descendants_with_depth(pid, &snapshot.processes) {
            owned.insert(desc_pid);
        }
    }
    for dpid in &runtime.descendant_pids {
        for (desc_pid, _) in tree::descendants_with_depth(*dpid, &snapshot.processes) {
            owned.insert(desc_pid);
        }
    }
    owned
}

/// Finds a listening `PortEntry` owned strictly by `runtime`'s spawned PID or any of its descendants.
pub fn find_owned_live_port<'a>(
    runtime: Option<&ServiceRuntime>,
    snapshot: &'a PortSnapshot,
) -> Option<&'a PortEntry> {
    let rt = runtime?;
    let owned = collect_owned_pids(rt, snapshot);
    if owned.is_empty() {
        return None;
    }
    snapshot
        .entries
        .iter()
        .find(|e| e.state.is_listening() && owned.contains(&e.pid))
}

/// Finds all distinct listening `PortEntry` items owned strictly by `runtime`'s spawned PID
/// or any of its descendants, sorted by ascending port number.
pub fn find_owned_live_ports<'a>(
    runtime: Option<&ServiceRuntime>,
    snapshot: &'a PortSnapshot,
) -> Vec<&'a PortEntry> {
    let Some(rt) = runtime else {
        return Vec::new();
    };
    let owned = collect_owned_pids(rt, snapshot);
    if owned.is_empty() {
        return Vec::new();
    }
    let mut seen = HashSet::new();
    let mut out: Vec<&'a PortEntry> = snapshot
        .entries
        .iter()
        .filter(|e| e.state.is_listening() && owned.contains(&e.pid) && seen.insert(e.local_port))
        .collect();
    out.sort_by_key(|e| e.local_port);
    out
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

    find_owned_live_port(runtime, snapshot)
}

/// Script entry parsed from a project's `package.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageScript {
    pub name: String,
    pub command: String,
}

/// Infer the best runner for a command string when `ServiceRunner::Auto` is selected.
pub fn detect_runner(command: &str) -> ServiceRunner {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return ServiceRunner::Cmd;
    }
    let (script, _) = split_script_and_args(trimmed);
    let lower_script = script.to_ascii_lowercase();
    if lower_script.ends_with(".ps1") {
        return ServiceRunner::PowerShell;
    }
    if lower_script.ends_with(".bat") || lower_script.ends_with(".cmd") {
        return ServiceRunner::Batch;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("npm ")
        || lower.starts_with("pnpm ")
        || lower.starts_with("yarn ")
        || lower.starts_with("bun ")
        || lower.starts_with("npx ")
        || lower.starts_with("node ")
    {
        return ServiceRunner::Node;
    }
    ServiceRunner::Cmd
}

/// Return the concrete runner used to execute a service config.
pub fn effective_runner(cfg: &DevServiceConfig) -> ServiceRunner {
    if cfg.runner == ServiceRunner::Auto {
        detect_runner(&cfg.command)
    } else {
        cfg.runner
    }
}

/// Split a command starting with a script path (quoted or unquoted, including spaces before
/// `.bat`/`.cmd`/`.ps1`) into `(script_path_without_outer_quotes, remaining_args)`.
pub fn split_script_and_args(command: &str) -> (String, String) {
    let s = command.trim();
    if s.is_empty() {
        return (String::new(), String::new());
    }
    if let Some(rest) = s.strip_prefix('"') {
        if let Some(end) = rest.find('"') {
            return (rest[..end].to_string(), rest[end + 1..].trim().to_string());
        }
        return (rest.to_string(), String::new());
    }
    let lower = s.to_ascii_lowercase();
    for ext in [".bat", ".cmd", ".ps1"] {
        let mut search_from = 0;
        while let Some(rel) = lower[search_from..].find(ext) {
            let end = search_from + rel + ext.len();
            if end == s.len() || s[end..].starts_with(char::is_whitespace) {
                return (s[..end].to_string(), s[end..].trim().to_string());
            }
            search_from = end;
        }
    }
    match s.find(char::is_whitespace) {
        Some(idx) => (s[..idx].to_string(), s[idx..].trim().to_string()),
        None => (s.to_string(), String::new()),
    }
}

/// Detect the package manager from lockfiles in `dir`.
pub fn detect_package_manager(dir: &std::path::Path) -> &'static str {
    if dir.join("pnpm-lock.yaml").exists() {
        "pnpm"
    } else if dir.join("yarn.lock").exists() {
        "yarn"
    } else if dir.join("bun.lock").exists() || dir.join("bun.lockb").exists() {
        "bun"
    } else {
        "npm"
    }
}

/// Build the run command for a `package.json` script using the detected package manager.
pub fn script_run_command(pm: &str, script_name: &str) -> String {
    match pm {
        "yarn" => format!("yarn {script_name}"),
        "bun" => format!("bun run {script_name}"),
        "pnpm" => format!("pnpm run {script_name}"),
        _ => format!("npm run {script_name}"),
    }
}

/// Read `"scripts"` from `package.json` in `dir_or_file`.
/// Returns `(package_manager, sorted_scripts)`.
pub fn read_package_scripts(dir_or_file: &str) -> (String, Vec<PackageScript>) {
    let trimmed = dir_or_file.trim();
    if trimmed.is_empty() {
        return ("npm".to_string(), Vec::new());
    }
    let path = std::path::Path::new(trimmed);
    let (dir, pkg_path) = if path
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("package.json"))
    {
        (
            path.parent().unwrap_or_else(|| std::path::Path::new(".")),
            path.to_path_buf(),
        )
    } else {
        (path, path.join("package.json"))
    };
    let pm = detect_package_manager(dir).to_string();
    let Ok(content) = std::fs::read_to_string(&pkg_path) else {
        return (pm, Vec::new());
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&content) else {
        return (pm, Vec::new());
    };
    let Some(obj) = val.get("scripts").and_then(|v| v.as_object()) else {
        return (pm, Vec::new());
    };
    let mut scripts: Vec<PackageScript> = obj
        .iter()
        .filter_map(|(k, v)| {
            v.as_str().map(|cmd| PackageScript {
                name: k.clone(),
                command: cmd.to_string(),
            })
        })
        .collect();
    scripts.sort_by(|a, b| a.name.cmp(&b.name));
    (pm, scripts)
}

#[cfg(windows)]
fn build_command(command: &str, working_dir: &str, runner: ServiceRunner) -> Command {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

    let trimmed = command.trim();
    let effective = if runner == ServiceRunner::Auto {
        detect_runner(trimmed)
    } else {
        runner
    };

    let mut cmd = match effective {
        ServiceRunner::PowerShell => {
            let mut c = Command::new("powershell.exe");
            c.args(["-NoProfile", "-ExecutionPolicy", "Bypass"]);
            let (script, args) = split_script_and_args(trimmed);
            if script.to_ascii_lowercase().ends_with(".ps1") {
                c.arg("-File").arg(script);
                if !args.is_empty() {
                    c.raw_arg(args);
                }
            } else {
                c.arg("-Command").arg(trimmed);
            }
            c
        }
        ServiceRunner::Batch => {
            let mut c = Command::new("cmd.exe");
            let (script, args) = split_script_and_args(trimmed);
            let inner = if args.is_empty() {
                format!("call \"{script}\"")
            } else {
                format!("call \"{script}\" {args}")
            };
            c.raw_arg(format!("/C {inner}"));
            c
        }
        ServiceRunner::Node | ServiceRunner::Cmd | ServiceRunner::Auto => {
            let mut c = Command::new("cmd.exe");
            c.raw_arg(format!("/C {trimmed}"));
            c
        }
    };

    if !working_dir.trim().is_empty() {
        cmd.current_dir(working_dir.trim());
    }
    cmd.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
    cmd
}

#[cfg(not(windows))]
fn build_command(command: &str, working_dir: &str, _runner: ServiceRunner) -> Command {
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

    #[test]
    fn detects_runners_and_splits_paths_with_spaces() {
        assert_eq!(
            detect_runner(r"C:\my app\start server.bat"),
            ServiceRunner::Batch
        );
        assert_eq!(
            detect_runner(r"C:\my app\run.ps1 -Port 3000"),
            ServiceRunner::PowerShell
        );
        assert_eq!(detect_runner("npm run dev"), ServiceRunner::Node);
        assert_eq!(detect_runner("pnpm dev"), ServiceRunner::Node);
        assert_eq!(detect_runner("cargo run"), ServiceRunner::Cmd);

        let (script, args) = split_script_and_args(r"C:\my app\start server.bat --watch");
        assert_eq!(script, r"C:\my app\start server.bat");
        assert_eq!(args, "--watch");

        let (q_script, q_args) = split_script_and_args(r#""C:\my app\start.ps1" -Env dev"#);
        assert_eq!(q_script, r"C:\my app\start.ps1");
        assert_eq!(q_args, "-Env dev");

        assert_eq!(script_run_command("npm", "dev"), "npm run dev");
        assert_eq!(script_run_command("yarn", "dev"), "yarn dev");
        assert_eq!(script_run_command("pnpm", "build"), "pnpm run build");
        assert_eq!(script_run_command("bun", "start"), "bun run start");
    }
}
