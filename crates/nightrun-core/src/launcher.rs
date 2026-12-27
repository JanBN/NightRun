//! Index and ranking behind the `Ctrl+P` launcher: every runnable script of every
//! project folder around the configured services.
use crate::discovery::{self, DiscoveryKind, DiscoveryReport};
use crate::model::{DevServiceConfig, ServiceColor, ServiceRunner};
use crate::quick_scan;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

const MAX_DEPTH: usize = 7;
const MAX_ENTRIES: usize = 20_000;
const THREADS: usize = 8;

/// Third-party and generated folders, on top of [`discovery::IGNORED_DIRS`].
const SKIP_DIRS: &[&str] = &[
    "3party", "3rdparty", "third_party", "thirdparty", "third-party", "external", "extern",
    "deps", "site-packages", "publish", "publish-single",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScriptKind {
    Batch,
    PowerShell,
    Shell,
    Npm,
    Cargo,
    Compose,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScriptEntry {
    pub kind: ScriptKind,
    pub name: String,
    pub command: String,
    pub working_dir: String,
    /// Folder name of the project the script belongs to.
    pub project: String,
    /// `working_dir` relative to the project folder.
    pub rel_dir: String,
    pub port: Option<u16>,
    /// `false` for helpers (clean, install, …), which rank lower.
    pub primary: bool,
}

impl ScriptEntry {
    pub fn key(&self) -> String {
        quick_scan::script_key(&self.working_dir, &self.command)
    }

    pub fn to_service_config(&self) -> DevServiceConfig {
        DevServiceConfig {
            id: format!("adhoc:{}", self.key()),
            name: self.name.clone(),
            command: self.command.clone(),
            working_dir: self.working_dir.clone(),
            expected_port: self.port,
            group: self.project.clone(),
            color: ServiceColor::Blue,
            runner: match self.kind {
                ScriptKind::Batch => ServiceRunner::Batch,
                ScriptKind::PowerShell => ServiceRunner::PowerShell,
                ScriptKind::Npm => ServiceRunner::Node,
                ScriptKind::Shell | ScriptKind::Cargo | ScriptKind::Compose => ServiceRunner::Cmd,
            },
            ..Default::default()
        }
    }
}

/// Folders to index: every project inside a workspace (also ones without a service
/// yet), plus service folders outside of any workspace.
pub fn project_roots(services: &[DevServiceConfig]) -> Vec<PathBuf> {
    let workspaces = quick_scan::workspaces_of(services);
    let mut roots: Vec<PathBuf> = Vec::new();
    for ws in &workspaces {
        let Ok(entries) = fs::read_dir(ws) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|t| t.is_dir())
                && !skipped(&entry.file_name().to_string_lossy())
                && !workspaces.contains(&path)
            {
                roots.push(path);
            }
        }
    }
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
    let mut dirs: Vec<PathBuf> = services
        .iter()
        .map(|s| PathBuf::from(s.working_dir.trim()))
        .collect();
    // Parents first, so nested service folders are covered by them.
    dirs.sort();
    for dir in dirs {
        let too_wide = dir.components().count() < 3
            || home.as_ref() == Some(&dir)
            || workspaces.contains(&dir);
        if !too_wide && !roots.iter().any(|r| dir.starts_with(r)) && dir.is_dir() {
            roots.push(dir);
        }
    }
    roots.sort();
    roots
}

fn skipped(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.starts_with('.')
        || discovery::IGNORED_DIRS.contains(&name.as_str())
        || SKIP_DIRS.contains(&name.as_str())
}

/// Walk all `roots` in parallel and collect their scripts.
pub fn build_index(roots: &[PathBuf]) -> Vec<ScriptEntry> {
    let next = AtomicUsize::new(0);
    let mut out: Vec<ScriptEntry> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..THREADS)
            .map(|_| {
                scope.spawn(|| {
                    let mut found = Vec::new();
                    while let Some(root) = roots.get(next.fetch_add(1, Ordering::Relaxed)) {
                        let project = root
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| root.display().to_string());
                        walk(root, root, &project, 0, &mut found);
                    }
                    found
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|w| w.join().unwrap_or_default())
            .collect()
    });
    out.sort_by_cached_key(|e| {
        (
            e.project.to_lowercase(),
            e.rel_dir.to_lowercase(),
            e.name.to_lowercase(),
        )
    });
    let mut seen = HashSet::new();
    out.retain(|e| seen.insert(e.key()));
    out.truncate(MAX_ENTRIES);
    out
}

fn walk(root: &Path, dir: &Path, project: &str, depth: usize, out: &mut Vec<ScriptEntry>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        if out.len() >= MAX_ENTRIES {
            return;
        }
        let Ok(ft) = entry.file_type() else { continue };
        let name = entry.file_name().to_string_lossy().into_owned();
        if ft.is_dir() {
            if depth < MAX_DEPTH && !skipped(&name) {
                walk(root, &entry.path(), project, depth + 1, out);
            }
        } else if ft.is_file() {
            inspect(root, &entry.path(), &name, project, out);
        }
    }
}

fn inspect(root: &Path, path: &Path, file: &str, project: &str, out: &mut Vec<ScriptEntry>) {
    let parent = path.parent().unwrap_or(root);
    let rel_dir = parent
        .strip_prefix(root)
        .map(|r| r.display().to_string())
        .unwrap_or_default();
    let lower = file.to_ascii_lowercase();

    if lower.ends_with(".sh") {
        out.push(ScriptEntry {
            kind: ScriptKind::Shell,
            name: file[..file.len() - 3].to_string(),
            command: format!("bash \"{file}\""),
            working_dir: parent.display().to_string(),
            project: project.to_string(),
            rel_dir,
            port: None,
            primary: true,
        });
        return;
    }

    let mut report = DiscoveryReport::default();
    discovery::inspect_file(root, path, &mut report, &mut HashSet::new());
    for item in report.items {
        let kind = match item.kind {
            DiscoveryKind::Batch => ScriptKind::Batch,
            DiscoveryKind::PowerShell => ScriptKind::PowerShell,
            DiscoveryKind::PackageScript => ScriptKind::Npm,
            DiscoveryKind::Cargo => ScriptKind::Cargo,
            DiscoveryKind::DockerCompose => ScriptKind::Compose,
        };
        out.push(ScriptEntry {
            kind,
            name: item.name,
            command: item.command,
            working_dir: item.working_dir,
            project: project.to_string(),
            rel_dir: rel_dir.clone(),
            port: item.expected_port,
            primary: item.recommended,
        });
    }
}

/// Lowercased search fields of one launcher row, prepared once.
pub struct Haystack {
    name: String,
    project: String,
    rest: String,
}

fn fold(s: &str) -> String {
    // One char in, one char out, so match positions fit the displayed text.
    s.chars()
        .map(|c| c.to_lowercase().next().unwrap_or(c))
        .collect()
}

impl Haystack {
    pub fn new(name: &str, project: &str, rest: &str) -> Self {
        Self {
            name: fold(name),
            project: fold(project),
            rest: fold(rest),
        }
    }

    /// Score of `tokens` (from [`tokens`]); every token has to match somewhere.
    /// The indices are the matched characters of the name, sorted.
    pub fn score(&self, tokens: &[String]) -> Option<(i32, Vec<usize>)> {
        let mut total = 0;
        let mut marks = Vec::new();
        for token in tokens {
            let len = token.chars().count();
            let in_project = if self.project == *token {
                500
            } else if self.project.starts_with(token.as_str()) {
                320
            } else if self.project.contains(token.as_str()) {
                220
            } else {
                0
            };
            let in_name = if let Some(byte) = self.name.find(token.as_str()) {
                let start = self.name[..byte].chars().count();
                marks.extend(start..start + len);
                let boundary = self.name[..byte]
                    .chars()
                    .next_back()
                    .is_none_or(|c| !c.is_alphanumeric());
                match (self.name == *token, start == 0, boundary) {
                    (true, ..) => 700,
                    (_, true, _) => 450,
                    (_, _, true) => 380,
                    _ => 260,
                }
            } else {
                0
            };
            let mut best = in_project.max(in_name);
            if best == 0 && self.rest.contains(token.as_str()) {
                best = 100;
            }
            if best == 0 {
                // Last resort: letters in order within the name ("bar" -> "build_and_run").
                let mut wanted = token.chars().peekable();
                let mut hits = Vec::new();
                for (i, c) in self.name.chars().enumerate() {
                    if wanted.next_if_eq(&c).is_some() {
                        hits.push(i);
                    }
                }
                if len < 2 || wanted.peek().is_some() {
                    return None;
                }
                marks.extend(hits);
                best = 30;
            }
            total += best;
        }
        marks.sort_unstable();
        marks.dedup();
        Some((total, marks))
    }
}

/// Split a query into lowercased words.
pub fn tokens(query: &str) -> Vec<String> {
    query.split_whitespace().map(fold).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_word_has_to_match_and_name_beats_path() {
        let hay = Haystack::new("build_and_run", "STAVBARNIK", "build_and_run.bat");
        assert!(hay.score(&tokens("stavbar build")).is_some());
        assert!(hay.score(&tokens("stavbar emulator")).is_none());
        let (by_name, marks) = hay.score(&tokens("run")).unwrap();
        assert_eq!(marks, vec![10, 11, 12]);
        assert!(by_name > hay.score(&tokens(".bat")).unwrap().0);
        assert!(hay.score(&tokens("bar")).is_some());
    }

    #[test]
    fn indexes_scripts_and_skips_third_party() {
        let root = std::env::temp_dir().join(format!("nightrun_launcher_{}", std::process::id()));
        for (rel, body) in [
            ("run.bat", "@echo off"),
            ("tools/deploy.sh", "echo"),
            ("web/package.json", r#"{"name":"web","scripts":{"dev":"vite","lint":"x"}}"#),
            ("node_modules/x/a.bat", ""),
            ("3party/b.bat", ""),
        ] {
            let path = root.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, body).unwrap();
        }
        let found = build_index(std::slice::from_ref(&root));
        let _ = fs::remove_dir_all(&root);
        let mut commands: Vec<&str> = found.iter().map(|e| e.command.as_str()).collect();
        commands.sort();
        assert_eq!(
            commands,
            vec!["bash \"deploy.sh\"", "npm run dev", "npm run lint", "run.bat"]
        );
    }
}
