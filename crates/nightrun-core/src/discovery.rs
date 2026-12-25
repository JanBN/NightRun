//! Recursive folder/file discovery for Dev Services import.
//! Finds runnable `.bat`, `.cmd`, `.ps1`, `package.json` scripts, binary `Cargo.toml` crates,
//! and Docker Compose files, suggests clean names, expected ports, colors, and groups.
use crate::model::{DevServiceConfig, ServiceColor, ServiceRunner};
use crate::services;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

const MAX_DEPTH: usize = 12;
const MAX_CANDIDATES: usize = 500;
const MAX_SCRIPT_SNIFF_BYTES: u64 = 8 * 1024;

pub(crate) const IGNORED_DIRS: &[&str] = &[
    "node_modules",
    ".git",
    ".hg",
    ".svn",
    "target",
    "dist",
    "build",
    "out",
    ".next",
    ".nuxt",
    ".svelte-kit",
    ".astro",
    ".turbo",
    ".cache",
    ".venv",
    "venv",
    "__pycache__",
    ".idea",
    ".vs",
    "bin",
    "obj",
    "coverage",
    "vendor",
    ".pnpm-store",
    ".yarn",
    "pkg",
    "bower_components",
    ".gradle",
    ".terraform",
    "tmp",
    "temp",
];

const PRIMARY_PACKAGE_SCRIPTS: &[&str] = &[
    "dev", "start", "serve", "preview", "watch", "backend", "server", "api", "web", "client",
    "app", "run",
];

const HELPER_SCRIPT_KEYWORDS: &[&str] = &[
    "clean",
    "uninstall",
    "bump",
    "lint",
    "format",
    "fmt",
    "check",
    "verify",
    "test",
    "reset",
    "kill",
    "stop",
    "setup",
    "install",
    "release",
    "publish",
    "deploy",
    "build_no_bump",
];

const GENERIC_STEMS: &[&str] = &["start", "run", "dev", "serve", "server", "app", "main", "index", "launch", "up"];

/// How the import dialog suggests group names for discovered candidates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GroupStrategy {
    /// Smart role-aware grouping using root name and subfolder hints (e.g. `MyApp / Frontend`).
    #[default]
    Smart,
    /// Mirror relative folder path under the dropped root (e.g. `MyApp / apps / web`).
    ByFolder,
    /// Group by runner/type (`Batch Scripts`, `PowerShell`, `Node.js`, `Cargo`, `Docker`).
    ByType,
    /// Put everything into a single user-editable group name.
    Single,
}

impl GroupStrategy {
    pub const ALL: [GroupStrategy; 4] = [
        GroupStrategy::Smart,
        GroupStrategy::ByFolder,
        GroupStrategy::ByType,
        GroupStrategy::Single,
    ];

    pub fn label(self) -> &'static str {
        match self {
            GroupStrategy::Smart => "Smart",
            GroupStrategy::ByFolder => "By Folder",
            GroupStrategy::ByType => "By Type",
            GroupStrategy::Single => "Single Group",
        }
    }

    pub fn tooltip(self) -> &'static str {
        match self {
            GroupStrategy::Smart => "Group by project role hints (Frontend, Backend, Scripts, …)",
            GroupStrategy::ByFolder => "Group by relative directory path inside the dropped folder",
            GroupStrategy::ByType => "Group by runner type (Batch, PowerShell, Node.js, Cargo, Docker)",
            GroupStrategy::Single => "Put all imported services into one group",
        }
    }
}

/// What source file produced a discovered candidate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiscoveryKind {
    Batch,
    PowerShell,
    PackageScript,
    Cargo,
    DockerCompose,
}

impl DiscoveryKind {
    pub fn label(self) -> &'static str {
        match self {
            DiscoveryKind::Batch => "Batch",
            DiscoveryKind::PowerShell => "PowerShell",
            DiscoveryKind::PackageScript => "package.json",
            DiscoveryKind::Cargo => "Cargo.toml",
            DiscoveryKind::DockerCompose => "Docker Compose",
        }
    }

    pub fn runner(self) -> ServiceRunner {
        match self {
            DiscoveryKind::Batch => ServiceRunner::Batch,
            DiscoveryKind::PowerShell => ServiceRunner::PowerShell,
            DiscoveryKind::PackageScript => ServiceRunner::Node,
            DiscoveryKind::Cargo | DiscoveryKind::DockerCompose => ServiceRunner::Cmd,
        }
    }
}

/// A single runnable item discovered inside a dropped folder or file list.
#[derive(Clone, Debug)]
pub struct DiscoveredService {
    pub kind: DiscoveryKind,
    pub root_path: PathBuf,
    pub source_file: PathBuf,
    /// Relative directory (from `root_path`), empty when directly inside `root_path`.
    pub rel_dir: String,
    pub name: String,
    pub command: String,
    pub working_dir: String,
    pub runner: ServiceRunner,
    pub expected_port: Option<u16>,
    pub group: String,
    pub suggested_color: ServiceColor,
    /// Whether this item is recommended to be imported by default (before duplicate check).
    pub recommended: bool,
    /// Whether an equivalent service already exists in the user's configuration.
    pub is_duplicate: bool,
    /// Optional detail shown as a subtle hint (e.g. raw npm script body).
    pub detail: String,
    pub selected: bool,
}

impl DiscoveredService {
    pub fn to_service_config(&self, color: ServiceColor) -> DevServiceConfig {
        let mut cfg = DevServiceConfig {
            name: self.name.trim().to_string(),
            command: self.command.trim().to_string(),
            working_dir: self.working_dir.trim().to_string(),
            expected_port: self.expected_port,
            auto_restart: false,
            group: if self.group.trim().is_empty() {
                "Imported".to_string()
            } else {
                self.group.trim().to_string()
            },
            color,
            runner: self.runner,
            pinned: false,
            notes: if self.detail.is_empty() {
                String::new()
            } else {
                self.detail.clone()
            },
            ..Default::default()
        };
        if cfg.name.is_empty() {
            cfg.name = "Service".to_string();
        }
        cfg
    }
}

/// Result of scanning one or more dropped folders/files.
#[derive(Clone, Debug, Default)]
pub struct DiscoveryReport {
    pub roots: Vec<PathBuf>,
    pub primary_root_name: String,
    pub items: Vec<DiscoveredService>,
    pub scanned_dirs: usize,
    pub scanned_files: usize,
    pub truncated: bool,
}

impl DiscoveryReport {
    /// Recompute suggested `group` and `suggested_color` for every item using `strategy`.
    pub fn apply_strategy(&mut self, strategy: GroupStrategy, single_group_name: &str) {
        let mut color_cache: HashMap<String, ServiceColor> = HashMap::new();
        let mut next_idx = 0usize;
        let palette = [
            ServiceColor::Blue,
            ServiceColor::Teal,
            ServiceColor::Green,
            ServiceColor::Amber,
            ServiceColor::Purple,
            ServiceColor::Red,
        ];
        for item in &mut self.items {
            let group = suggest_group(item, strategy, single_group_name);
            let color = *color_cache.entry(group.clone()).or_insert_with(|| {
                if let Some(role_col) = role_color_hint(&group) {
                    role_col
                } else {
                    let c = palette[next_idx % palette.len()];
                    next_idx += 1;
                    c
                }
            });
            item.group = group;
            item.suggested_color = color;
        }
    }

    /// Mark duplicates against existing configured services and adjust default `selected`.
    pub fn mark_duplicates(&mut self, existing: &[DevServiceConfig]) {
        let mut keys: HashSet<(String, String)> = HashSet::new();
        for svc in existing {
            keys.insert(dup_key(&svc.working_dir, &svc.command));
        }
        for item in &mut self.items {
            let dup = keys.contains(&dup_key(&item.working_dir, &item.command));
            item.is_duplicate = dup;
            item.selected = item.recommended && !dup;
        }
    }
}

fn dup_key(working_dir: &str, command: &str) -> (String, String) {
    let dir = working_dir
        .trim()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase();
    let cmd = command.trim().to_ascii_lowercase();
    (dir, cmd)
}

/// Scan dropped paths (directories recursively, plus individual files) and return discovered services.
pub fn scan_paths(paths: &[PathBuf]) -> DiscoveryReport {
    let mut report = DiscoveryReport::default();
    let mut seen_roots: HashSet<PathBuf> = HashSet::new();
    let mut seen_items: HashSet<(String, String)> = HashSet::new();

    for raw in paths {
        if raw.as_os_str().is_empty() {
            continue;
        }
        let path = raw.clone();
        if path.is_dir() {
            if seen_roots.insert(path.clone()) {
                report.roots.push(path.clone());
            }
            walk_dir(&path, &path, 0, &mut report, &mut seen_items);
        } else if path.is_file() {
            let root = path
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| path.clone());
            if seen_roots.insert(root.clone()) {
                report.roots.push(root.clone());
            }
            report.scanned_files += 1;
            inspect_file(&root, &path, &mut report, &mut seen_items);
        }
        if report.items.len() >= MAX_CANDIDATES {
            report.truncated = true;
            break;
        }
    }

    report.primary_root_name = report
        .roots
        .first()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Imported")
        .to_string();

    // Disambiguate identical suggested names by prefixing parent folder name.
    disambiguate_names(&mut report.items);

    // Sort neatly by group then recommended first then name.
    report.apply_strategy(GroupStrategy::Smart, &report.primary_root_name.clone());
    report.items.sort_by(|a, b| {
        a.group
            .to_ascii_lowercase()
            .cmp(&b.group.to_ascii_lowercase())
            .then_with(|| b.recommended.cmp(&a.recommended))
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });

    report
}

fn walk_dir(
    root: &Path,
    dir: &Path,
    depth: usize,
    report: &mut DiscoveryReport,
    seen_items: &mut HashSet<(String, String)>,
) {
    if depth > MAX_DEPTH || report.items.len() >= MAX_CANDIDATES {
        if report.items.len() >= MAX_CANDIDATES {
            report.truncated = true;
        }
        return;
    }

    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    report.scanned_dirs += 1;

    let mut subdirs: Vec<PathBuf> = Vec::new();
    let mut files: Vec<PathBuf> = Vec::new();

    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if !IGNORED_DIRS.contains(&name.as_str()) {
                subdirs.push(path);
            }
        } else if ft.is_file() {
            files.push(path);
        }
    }

    files.sort();
    subdirs.sort();

    for file in files {
        report.scanned_files += 1;
        inspect_file(root, &file, report, seen_items);
        if report.items.len() >= MAX_CANDIDATES {
            report.truncated = true;
            return;
        }
    }

    for sub in subdirs {
        walk_dir(root, &sub, depth + 1, report, seen_items);
        if report.truncated {
            return;
        }
    }
}

pub(crate) fn inspect_file(
    root: &Path,
    path: &Path,
    report: &mut DiscoveryReport,
    seen_items: &mut HashSet<(String, String)>,
) {
    let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
        return;
    };
    let lower = file_name.to_ascii_lowercase();
    let parent = path.parent().unwrap_or(root);
    let working_dir = parent.display().to_string();
    let rel_dir = relative_dir_str(root, parent);

    let push_unique = |item: DiscoveredService,
                       report: &mut DiscoveryReport,
                       seen: &mut HashSet<(String, String)>| {
        if report.items.len() >= MAX_CANDIDATES {
            report.truncated = true;
            return;
        }
        if seen.insert(dup_key(&item.working_dir, &item.command)) {
            report.items.push(item);
        }
    };

    if lower.ends_with(".bat") || lower.ends_with(".cmd") {
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(file_name);
        let name = smart_script_name(stem, parent, root);
        let port = sniff_port_from_file(path);
        let recommended = !is_helper_script_name(stem);
        let item = DiscoveredService {
            kind: DiscoveryKind::Batch,
            root_path: root.to_path_buf(),
            source_file: path.to_path_buf(),
            rel_dir,
            name,
            command: file_name.to_string(),
            working_dir,
            runner: ServiceRunner::Batch,
            expected_port: port,
            group: String::new(),
            suggested_color: ServiceColor::Amber,
            recommended,
            is_duplicate: false,
            detail: String::new(),
            selected: recommended,
        };
        push_unique(item, report, seen_items);
    } else if lower.ends_with(".ps1") {
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(file_name);
        let name = smart_script_name(stem, parent, root);
        let port = sniff_port_from_file(path);
        let recommended = !is_helper_script_name(stem);
        let item = DiscoveredService {
            kind: DiscoveryKind::PowerShell,
            root_path: root.to_path_buf(),
            source_file: path.to_path_buf(),
            rel_dir,
            name,
            command: file_name.to_string(),
            working_dir,
            runner: ServiceRunner::PowerShell,
            expected_port: port,
            group: String::new(),
            suggested_color: ServiceColor::Blue,
            recommended,
            is_duplicate: false,
            detail: String::new(),
            selected: recommended,
        };
        push_unique(item, report, seen_items);
    } else if lower == "package.json" {
        let (pm, scripts) = services::read_package_scripts(&working_dir);
        if scripts.is_empty() {
            return;
        }
        let pkg_label = read_package_name(path)
            .or_else(|| {
                parent
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(str::to_string)
            })
            .unwrap_or_else(|| "node-app".to_string());
        for script in scripts {
            let cmd = services::script_run_command(&pm, &script.name);
            let script_lower = script.name.to_ascii_lowercase();
            let recommended = PRIMARY_PACKAGE_SCRIPTS
                .iter()
                .any(|p| script_lower == *p || script_lower.starts_with(&format!("{p}:")));
            let port = detect_port_in_text(&script.command);
            let item = DiscoveredService {
                kind: DiscoveryKind::PackageScript,
                root_path: root.to_path_buf(),
                source_file: path.to_path_buf(),
                rel_dir: rel_dir.clone(),
                name: format!("{pkg_label} ({})", script.name),
                command: cmd,
                working_dir: working_dir.clone(),
                runner: ServiceRunner::Node,
                expected_port: port,
                group: String::new(),
                suggested_color: ServiceColor::Green,
                recommended,
                is_duplicate: false,
                detail: script.command,
                selected: recommended,
            };
            push_unique(item, report, seen_items);
        }
    } else if lower == "cargo.toml" {
        if let Some(pkg_name) = read_cargo_binary_name(path) {
            let item = DiscoveredService {
                kind: DiscoveryKind::Cargo,
                root_path: root.to_path_buf(),
                source_file: path.to_path_buf(),
                rel_dir,
                name: format!("{pkg_name} (cargo)"),
                command: "cargo run".to_string(),
                working_dir,
                runner: ServiceRunner::Cmd,
                expected_port: None,
                group: String::new(),
                suggested_color: ServiceColor::Red,
                recommended: true,
                is_duplicate: false,
                detail: "Rust binary crate".to_string(),
                selected: true,
            };
            push_unique(item, report, seen_items);
        }
    } else if matches!(
        lower.as_str(),
        "docker-compose.yml" | "docker-compose.yaml" | "compose.yml" | "compose.yaml"
    ) {
        let folder = parent
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("docker");
        let cmd = if lower == "compose.yml" || lower == "compose.yaml" || lower == "docker-compose.yml" {
            "docker compose up".to_string()
        } else {
            format!("docker compose -f {file_name} up")
        };
        let item = DiscoveredService {
            kind: DiscoveryKind::DockerCompose,
            root_path: root.to_path_buf(),
            source_file: path.to_path_buf(),
            rel_dir,
            name: format!("{folder} (compose)"),
            command: cmd,
            working_dir,
            runner: ServiceRunner::Cmd,
            expected_port: None,
            group: String::new(),
            suggested_color: ServiceColor::Teal,
            recommended: true,
            is_duplicate: false,
            detail: file_name.to_string(),
            selected: true,
        };
        push_unique(item, report, seen_items);
    }
}

fn relative_dir_str(root: &Path, dir: &Path) -> String {
    let Ok(rel) = dir.strip_prefix(root) else {
        return String::new();
    };
    let s = rel.display().to_string();
    if s == "." {
        String::new()
    } else {
        s
    }
}

fn smart_script_name(stem: &str, parent: &Path, root: &Path) -> String {
    let lower = stem.to_ascii_lowercase();
    let is_generic = GENERIC_STEMS.iter().any(|g| lower == *g);
    if is_generic && parent != root
        && let Some(folder) = parent.file_name().and_then(|n| n.to_str())
        && !folder.trim().is_empty()
    {
        return format!("{folder} - {stem}");
    }
    stem.to_string()
}

fn is_helper_script_name(stem: &str) -> bool {
    let lower = stem.to_ascii_lowercase();
    HELPER_SCRIPT_KEYWORDS.iter().any(|kw| {
        lower == *kw
            || lower.starts_with(&format!("{kw}_"))
            || lower.starts_with(&format!("{kw}-"))
            || lower.ends_with(&format!("_{kw}"))
            || lower.ends_with(&format!("-{kw}"))
    })
}

fn disambiguate_names(items: &mut [DiscoveredService]) {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for item in items.iter() {
        *counts.entry(item.name.to_ascii_lowercase()).or_insert(0) += 1;
    }
    for item in items.iter_mut() {
        if counts.get(&item.name.to_ascii_lowercase()).copied().unwrap_or(0) > 1
            && !item.rel_dir.is_empty()
        {
            let folder = item
                .rel_dir
                .split(['\\', '/'])
                .rfind(|s| !s.is_empty())
                .unwrap_or(&item.rel_dir);
            if !item.name.to_ascii_lowercase().starts_with(&folder.to_ascii_lowercase()) {
                item.name = format!("{folder} - {}", item.name);
            }
        }
    }
}

fn read_package_name(path: &Path) -> Option<String> {
    let content = fs::read_to_string(path).ok()?;
    let val: serde_json::Value = serde_json::from_str(&content).ok()?;
    let name = val.get("name")?.as_str()?.trim();
    if name.is_empty() {
        return None;
    }
    // Strip npm scope like `@org/web` -> `web` for concise labels.
    let short = name.split('/').next_back().unwrap_or(name).trim();
    if short.is_empty() {
        None
    } else {
        Some(short.to_string())
    }
}

fn read_cargo_binary_name(path: &Path) -> Option<String> {
    let content = fs::read_to_string(path).ok()?;
    let mut in_package = false;
    let mut pkg_name: Option<String> = None;
    let mut has_bin_section = false;
    for line in content.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            in_package = t == "[package]";
            if t == "[[bin]]" {
                has_bin_section = true;
            }
            continue;
        }
        if in_package && pkg_name.is_none() && t.starts_with("name") {
            if let Some((_, rhs)) = t.split_once('=') {
                let cleaned = rhs.trim().trim_matches('"').trim_matches('\'');
                if !cleaned.is_empty() {
                    pkg_name = Some(cleaned.to_string());
                }
            }
        }
    }
    let parent = path.parent()?;
    let has_main = parent.join("src").join("main.rs").is_file();
    if has_main || has_bin_section {
        pkg_name.or_else(|| {
            parent
                .file_name()
                .and_then(|n| n.to_str())
                .map(str::to_string)
        })
    } else {
        None
    }
}

fn sniff_port_from_file(path: &Path) -> Option<u16> {
    let meta = fs::metadata(path).ok()?;
    let content = if meta.len() <= MAX_SCRIPT_SNIFF_BYTES {
        fs::read_to_string(path).ok()?
    } else {
        use std::io::Read;
        let mut f = fs::File::open(path).ok()?;
        let mut buf = vec![0u8; MAX_SCRIPT_SNIFF_BYTES as usize];
        let n = f.read(&mut buf).ok()?;
        String::from_utf8_lossy(&buf[..n]).into_owned()
    };
    detect_port_in_text(&content)
}

/// Lightweight port hint extractor for commands and small script files.
pub fn detect_port_in_text(text: &str) -> Option<u16> {
    let lower = text.to_ascii_lowercase();
    for needle in [
        "--port ", "--port=", "-port ", "-port:", "port=", "localhost:", "127.0.0.1:", " -p ",
    ] {
        let mut search_from = 0;
        while let Some(rel) = lower[search_from..].find(needle) {
            let start = search_from + rel + needle.len();
            let digits: String = lower[start..]
                .trim_start()
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if let Ok(port) = digits.parse::<u16>()
                && (port >= 1024 || matches!(port, 80 | 443))
            {
                return Some(port);
            }
            search_from = start;
        }
    }
    None
}

fn root_label(root: &Path) -> String {
    root.file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Imported")
        .to_string()
}

fn suggest_group(item: &DiscoveredService, strategy: GroupStrategy, single_name: &str) -> String {
    let root = root_label(&item.root_path);
    match strategy {
        GroupStrategy::Single => {
            let t = single_name.trim();
            if t.is_empty() {
                root
            } else {
                t.to_string()
            }
        }
        GroupStrategy::ByType => match item.kind {
            DiscoveryKind::Batch => "Batch Scripts".to_string(),
            DiscoveryKind::PowerShell => "PowerShell".to_string(),
            DiscoveryKind::PackageScript => "Node.js".to_string(),
            DiscoveryKind::Cargo => "Cargo".to_string(),
            DiscoveryKind::DockerCompose => "Docker".to_string(),
        },
        GroupStrategy::ByFolder => {
            if item.rel_dir.is_empty() {
                root
            } else {
                let rel = item.rel_dir.replace('\\', " / ").replace('/', " / ");
                format!("{root} / {rel}")
            }
        }
        GroupStrategy::Smart => {
            if item.rel_dir.is_empty() {
                return match item.kind {
                    DiscoveryKind::DockerCompose => format!("{root} / Infra"),
                    _ => root,
                };
            }
            let segments: Vec<&str> = item
                .rel_dir
                .split(['\\', '/'])
                .filter(|s| !s.is_empty())
                .collect();
            if let Some(role) = segments.iter().find_map(|seg| role_from_segment(seg)) {
                return format!("{root} / {role}");
            }
            // Fall back to first subfolder inside root for clean, predictable hierarchy.
            let first = segments.first().copied().unwrap_or("Misc");
            format!("{root} / {first}")
        }
    }
}

fn role_from_segment(seg: &str) -> Option<&'static str> {
    let s = seg.to_ascii_lowercase();
    if matches!(
        s.as_str(),
        "frontend" | "web" | "client" | "ui" | "dashboard" | "portal" | "spa" | "www"
    ) {
        Some("Frontend")
    } else if matches!(
        s.as_str(),
        "backend" | "api" | "server" | "services" | "service" | "worker" | "workers" | "gateway"
    ) {
        Some("Backend")
    } else if matches!(s.as_str(), "scripts" | "script" | "tools" | "utils" | "cli") {
        Some("Scripts")
    } else if matches!(
        s.as_str(),
        "infra" | "docker" | "deploy" | "devops" | "k8s" | "ops"
    ) {
        Some("Infra")
    } else if matches!(s.as_str(), "db" | "database" | "migrations" | "sql") {
        Some("Database")
    } else if matches!(s.as_str(), "docs" | "documentation") {
        Some("Docs")
    } else {
        None
    }
}

fn role_color_hint(group: &str) -> Option<ServiceColor> {
    let lower = group.to_ascii_lowercase();
    if lower.contains("frontend") || lower.contains("node") {
        Some(ServiceColor::Green)
    } else if lower.contains("backend") || lower.contains("powershell") {
        Some(ServiceColor::Blue)
    } else if lower.contains("scripts") || lower.contains("batch") {
        Some(ServiceColor::Amber)
    } else if lower.contains("infra") || lower.contains("docker") {
        Some(ServiceColor::Teal)
    } else if lower.contains("database") {
        Some(ServiceColor::Purple)
    } else if lower.contains("cargo") {
        Some(ServiceColor::Red)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_root(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("nightrun_disc_{label}_{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn discovers_recursive_items_and_skips_ignored_dirs() {
        let root = make_temp_root("basic");
        fs::create_dir_all(root.join("frontend")).unwrap();
        fs::create_dir_all(root.join("backend")).unwrap();
        fs::create_dir_all(root.join("scripts")).unwrap();
        fs::create_dir_all(root.join("node_modules/pkg")).unwrap();
        fs::create_dir_all(root.join("target/debug")).unwrap();

        fs::write(
            root.join("frontend/package.json"),
            r#"{"name":"@myorg/web","scripts":{"dev":"vite --port 5173","lint":"eslint ."}}"#,
        )
        .unwrap();
        fs::write(root.join("backend/start.bat"), "@echo off\nnode server.js --port 4000\n")
            .unwrap();
        fs::write(root.join("scripts/clean.ps1"), "Write-Host clean\n").unwrap();
        fs::write(root.join("docker-compose.yml"), "services: {}\n").unwrap();
        // Should be ignored:
        fs::write(root.join("node_modules/pkg/bad.bat"), "echo nope").unwrap();
        fs::write(root.join("target/debug/bad.ps1"), "echo nope").unwrap();

        let mut report = scan_paths(&[root.clone()]);
        let _ = fs::remove_dir_all(&root);

        assert_eq!(report.items.len(), 5);
        assert!(report.items.iter().any(|i| i.name == "web (dev)" && i.expected_port == Some(5173) && i.recommended));
        assert!(report.items.iter().any(|i| i.name == "web (lint)" && !i.recommended));
        assert!(report.items.iter().any(|i| i.name == "backend - start" && i.expected_port == Some(4000) && i.recommended));
        assert!(report.items.iter().any(|i| i.name == "clean" && !i.recommended));
        assert!(report.items.iter().any(|i| i.kind == DiscoveryKind::DockerCompose));

        // Smart groups include role hints.
        let web = report.items.iter().find(|i| i.name == "web (dev)").unwrap();
        assert!(web.group.ends_with("/ Frontend"));

        report.apply_strategy(GroupStrategy::ByType, "Custom");
        let web = report.items.iter().find(|i| i.name == "web (dev)").unwrap();
        assert_eq!(web.group, "Node.js");

        report.apply_strategy(GroupStrategy::Single, "MyStack");
        assert!(report.items.iter().all(|i| i.group == "MyStack"));
    }

    #[test]
    fn marks_duplicates_and_deselects_them() {
        let root = make_temp_root("dup");
        fs::write(root.join("run.bat"), "echo hi").unwrap();

        let mut report = scan_paths(&[root.clone()]);
        let existing = vec![DevServiceConfig {
            name: "Run".to_string(),
            working_dir: root.display().to_string(),
            command: "run.bat".to_string(),
            ..Default::default()
        }];
        let _ = fs::remove_dir_all(&root);

        report.mark_duplicates(&existing);
        assert_eq!(report.items.len(), 1);
        assert!(report.items[0].is_duplicate);
        assert!(!report.items[0].selected);
    }

    #[test]
    fn extracts_common_port_patterns() {
        assert_eq!(detect_port_in_text("vite --port 5173"), Some(5173));
        assert_eq!(detect_port_in_text("uvicorn app --port=8000"), Some(8000));
        assert_eq!(detect_port_in_text("PORT=3000 node index.js"), Some(3000));
        assert_eq!(detect_port_in_text("Open http://localhost:8080/api"), Some(8080));
        assert_eq!(detect_port_in_text("run.ps1 -Port 5001"), Some(5001));
        assert_eq!(detect_port_in_text("no port here"), None);
    }
}
