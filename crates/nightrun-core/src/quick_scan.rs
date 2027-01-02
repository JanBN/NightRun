//! No-questions-asked rescan of the folders behind the configured services.
//!
//! * quick: new scripts in folders that already hold a service;
//! * deep: additionally new folders below them, and new projects next to them.
//!
//! Only recommended candidates are returned, and anything the user removed
//! before (`ignored`) is never brought back.
use crate::discovery::{self, DiscoveredService, DiscoveryReport};
use crate::model::{DevServiceConfig, ServiceColor, normalize_group_path};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

const MAX_DEPTH: usize = 8;

/// A parent folder with at least this many project folders (a folder whose services
/// are in a group of the same name) is treated as a workspace.
const WORKSPACE_MIN_PROJECTS: usize = 3;

/// Folders that the deep scan does not enter, on top of [`discovery::IGNORED_DIRS`].
/// They hold third-party or generated scripts nobody wants as services.
const DEEP_IGNORED_DIRS: &[&str] = &[
    "3party", "3rdparty", "third_party", "thirdparty", "third-party", "external", "extern",
    "deps", "examples", "example", "samples", "test", "tests", "site-packages", "publish",
    "publish-single", "android", "ios",
];

#[derive(Clone, Debug, Default)]
pub struct QuickScanResult {
    /// New services, ready to be appended to the configuration.
    pub added: Vec<DevServiceConfig>,
    /// New files left out because they look like helpers or were removed before.
    pub skipped: usize,
    pub scanned_dirs: usize,
}

/// Identity of a script: its folder and command, case and separator insensitive.
pub fn script_key(working_dir: &str, command: &str) -> String {
    format!(
        "{}|{}",
        norm_dir(working_dir),
        command.trim().to_ascii_lowercase()
    )
}

fn norm_dir(dir: &str) -> String {
    dir.trim()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

fn is_inside(dir: &str, root: &str) -> bool {
    dir.strip_prefix(root)
        .is_some_and(|rest| rest.starts_with('\\'))
}

/// Folders (not drive roots or their direct children) that contain several project folders.
fn workspace_roots(by_dir: &HashMap<String, Vec<&DevServiceConfig>>) -> Vec<PathBuf> {
    let mut projects: HashMap<PathBuf, HashSet<String>> = HashMap::new();
    for services in by_dir.values() {
        for svc in services {
            let group = normalize_group_path(&svc.group);
            let leaf = group.rsplit(" / ").next().unwrap_or_default();
            let mut child = Path::new(svc.working_dir.trim());
            while let Some(parent) = child.parent() {
                // Prefix + root + at least two named folders, e.g. `C:\temp\projects\AI`.
                if parent.components().count() >= 4
                    && child
                        .file_name()
                        .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(leaf))
                {
                    projects
                        .entry(parent.to_path_buf())
                        .or_default()
                        .insert(leaf.to_ascii_lowercase());
                }
                child = parent;
            }
        }
    }
    let home = std::env::var("USERPROFILE").map(|h| norm_dir(&h)).ok();
    projects
        .into_iter()
        .filter(|(path, names)| {
            names.len() >= WORKSPACE_MIN_PROJECTS
                && path.is_dir()
                && home != Some(norm_dir(&path.display().to_string()))
        })
        .map(|(path, _)| path)
        .collect()
}

/// Folders that hold several of the configured projects.
pub(crate) fn workspaces_of(services: &[DevServiceConfig]) -> Vec<PathBuf> {
    let mut by_dir: HashMap<String, Vec<&DevServiceConfig>> = HashMap::new();
    for svc in services {
        by_dir.entry(norm_dir(&svc.working_dir)).or_default().push(svc);
    }
    workspace_roots(&by_dir)
}

/// Folders to scan when rescanning `group`, whose services live in `dirs`. Besides
/// those, the parent folder the group stands for is scanned, so new project folders
/// are found too: a parent named like the group, or a workspace holding several of
/// the group's projects. Folders nested inside another result are left out.
pub fn rescan_roots(services: &[DevServiceConfig], group: &str, dirs: &[PathBuf]) -> Vec<PathBuf> {
    let group = normalize_group_path(group);
    let leaf = group.rsplit(" / ").next().unwrap_or_default();
    let key = |p: &Path| norm_dir(&p.display().to_string());

    let mut roots = dirs.to_vec();
    for dir in dirs {
        let named = dir.ancestors().find(|a| {
            // Never a drive root.
            a.components().count() >= 3
                && a.file_name()
                    .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(leaf))
        });
        roots.extend(named.map(Path::to_path_buf));
    }
    for workspace in workspaces_of(services) {
        let ws_key = key(&workspace);
        let projects: HashSet<String> = dirs
            .iter()
            .filter_map(|d| {
                let dir = key(d);
                let rest = dir.strip_prefix(&ws_key)?.strip_prefix('\\')?;
                rest.split('\\').next().map(str::to_string)
            })
            .collect();
        if projects.len() >= 2 {
            roots.push(workspace);
        }
    }

    let keys: Vec<String> = roots.iter().map(|r| key(r)).collect();
    let mut seen: HashSet<&str> = HashSet::new();
    roots
        .into_iter()
        .zip(&keys)
        .filter(|(_, k)| !keys.iter().any(|o| is_inside(k, o)) && seen.insert(k))
        .map(|(root, _)| root)
        .collect()
}

fn most_common<'a>(values: impl Iterator<Item = &'a str>) -> Option<String> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for v in values {
        *counts.entry(v).or_insert(0) += 1;
    }
    counts
        .into_iter()
        .max_by_key(|(_, n)| *n)
        .map(|(v, _)| v.to_string())
}

/// Group for a script in `dir`: the one used by that folder or its nearest parent
/// project, otherwise a new group named like the sibling projects' groups.
fn group_for(
    dir: &Path,
    by_dir: &HashMap<String, Vec<&DevServiceConfig>>,
    workspaces: &[PathBuf],
) -> (String, Option<ServiceColor>) {
    let workspace = workspaces
        .iter()
        .filter(|w| is_inside(&norm_dir(&dir.display().to_string()), &norm_dir(&w.display().to_string())))
        .max_by_key(|w| w.components().count());

    let mut current = Some(dir);
    while let Some(folder) = current {
        if workspace.is_some_and(|w| w.as_path() == folder) {
            break;
        }
        if let Some(services) = by_dir.get(&norm_dir(&folder.display().to_string()))
            && let Some(group) = most_common(services.iter().map(|s| s.group.as_str()))
        {
            let color = services.iter().find(|s| s.group == group).map(|s| s.color);
            return (group, color);
        }
        current = folder.parent();
    }

    let name_of = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned());
    let Some(workspace) = workspace else {
        return (name_of(dir).unwrap_or_else(|| "Imported".to_string()), None);
    };
    let project = dir
        .strip_prefix(workspace)
        .ok()
        .and_then(|rel| rel.components().next())
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .unwrap_or_else(|| "Imported".to_string());

    // How are sibling projects grouped? `AI / Foo` for folder `Foo` means prefix `AI`.
    let ws_key = norm_dir(&workspace.display().to_string());
    let mut prefixes: Vec<String> = Vec::new();
    for (dir_key, services) in by_dir {
        let Some(rest) = dir_key.strip_prefix(&ws_key).and_then(|r| r.strip_prefix('\\')) else {
            continue;
        };
        let sibling = rest.split('\\').next().unwrap_or(rest);
        for svc in services {
            let group = normalize_group_path(&svc.group);
            let (prefix, leaf) = group.rsplit_once(" / ").unwrap_or(("", group.as_str()));
            if leaf.eq_ignore_ascii_case(sibling) {
                prefixes.push(prefix.to_string());
            }
        }
    }
    let prefix = most_common(prefixes.iter().map(String::as_str))
        .or_else(|| name_of(workspace))
        .unwrap_or_default();
    if prefix.is_empty() {
        (project, None)
    } else {
        (format!("{prefix} / {project}"), None)
    }
}

struct Scan {
    seen: HashSet<String>,
    visited: HashSet<String>,
    found: Vec<DiscoveredService>,
    skipped: usize,
}

impl Scan {
    /// Inspect the files directly inside `dir` and return its subfolders.
    fn folder(&mut self, dir: &Path, ignored: &HashSet<String>) -> Vec<PathBuf> {
        let Ok(entries) = fs::read_dir(dir) else {
            return Vec::new();
        };
        let new_folder = self.visited.insert(norm_dir(&dir.display().to_string()));
        let mut files = Vec::new();
        let mut subdirs = Vec::new();
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_dir() {
                subdirs.push(entry.path());
            } else if ft.is_file() && new_folder {
                files.push(entry.path());
            }
        }
        files.sort();
        subdirs.sort();

        // The parent as root makes generic names readable: `backend - start`.
        let root = dir.parent().unwrap_or(dir);
        for file in files {
            let mut report = DiscoveryReport::default();
            discovery::inspect_file(root, &file, &mut report, &mut HashSet::new());
            for item in report.items {
                let key = script_key(&item.working_dir, &item.command);
                if !self.seen.insert(key.clone()) {
                    continue;
                }
                let gradle_wrapper = item.command.eq_ignore_ascii_case("gradlew.bat");
                if !item.recommended || gradle_wrapper || ignored.contains(&key) {
                    self.skipped += 1;
                } else {
                    self.found.push(item);
                }
            }
        }
        subdirs
    }

    fn tree(&mut self, dir: &Path, depth: usize, ignored: &HashSet<String>, walked: &mut usize) {
        *walked += 1;
        for sub in self.folder(dir, ignored) {
            let name = sub
                .file_name()
                .map(|n| n.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            if depth >= MAX_DEPTH
                || name.starts_with('.')
                || discovery::IGNORED_DIRS.contains(&name.as_str())
                || DEEP_IGNORED_DIRS.contains(&name.as_str())
            {
                continue;
            }
            self.tree(&sub, depth + 1, ignored, walked);
        }
    }
}

pub fn quick_scan(
    services: &[DevServiceConfig],
    ignored: &HashSet<String>,
    deep: bool,
) -> QuickScanResult {
    let mut by_dir: HashMap<String, Vec<&DevServiceConfig>> = HashMap::new();
    let mut known: Vec<PathBuf> = Vec::new();
    for svc in services {
        let dir = svc.working_dir.trim();
        if dir.is_empty() {
            continue;
        }
        let entry = by_dir.entry(norm_dir(dir)).or_default();
        if entry.is_empty() && Path::new(dir).is_dir() {
            known.push(PathBuf::from(dir));
        }
        entry.push(svc);
    }
    known.sort();
    let workspaces = workspace_roots(&by_dir);

    let mut scan = Scan {
        seen: services
            .iter()
            .map(|s| script_key(&s.working_dir, &s.command))
            .collect(),
        visited: HashSet::new(),
        found: Vec::new(),
        skipped: 0,
    };

    for dir in &known {
        scan.folder(dir, ignored);
    }
    if deep {
        let candidates: Vec<&PathBuf> = known.iter().chain(&workspaces).collect();
        let keys: Vec<String> = candidates
            .iter()
            .map(|c| norm_dir(&c.display().to_string()))
            .collect();
        let mut walked_roots: HashSet<&str> = HashSet::new();
        let mut walked = 0;
        for (root, key) in candidates.iter().zip(&keys) {
            // Nested roots are covered by the walk of their parent.
            if keys.iter().any(|other| is_inside(key, other)) || !walked_roots.insert(key) {
                continue;
            }
            scan.tree(root, 0, ignored, &mut walked);
        }
    }

    let mut new_colors: HashMap<String, ServiceColor> = HashMap::new();
    let added = scan
        .found
        .iter()
        .map(|item| {
            let (group, color) = group_for(Path::new(&item.working_dir), &by_dir, &workspaces);
            let color = color.unwrap_or_else(|| {
                *new_colors
                    .entry(group.clone())
                    .or_insert(item.suggested_color)
            });
            let mut cfg = item.to_service_config(color);
            cfg.group = group;
            cfg
        })
        .collect();

    QuickScanResult {
        added,
        skipped: scan.skipped,
        scanned_dirs: scan.visited.len(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn write(root: &Path, rel: &str) {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "@echo off\n").unwrap();
    }

    fn service(root: &Path, project: &str, group: &str) -> DevServiceConfig {
        DevServiceConfig {
            name: "run".to_string(),
            command: "run.bat".to_string(),
            working_dir: root.join(project.replace('/', "\\")).display().to_string(),
            group: group.to_string(),
            color: ServiceColor::Purple,
            ..Default::default()
        }
    }

    #[test]
    fn rescan_covers_the_parent_folder_of_the_group() {
        let root = std::env::temp_dir().join("nightrun_rescan_roots").join("WS");
        let dirs = vec![root.join("a"), root.join("b").join("web")];
        // A parent named like the group.
        assert_eq!(rescan_roots(&[], "x / ws", &dirs), vec![root.clone()]);
        // A single project does not pull in its siblings.
        assert_eq!(rescan_roots(&[], "a", &dirs[..1]), dirs[..1].to_vec());
        // No matching name and no workspace: only the known folders.
        assert_eq!(rescan_roots(&[], "other", &dirs), dirs);
    }

    #[test]
    fn quick_adds_to_known_folders_and_deep_finds_new_ones() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("nightrun_quick_{nanos}"));
        for rel in [
            "a/run.bat",
            "b/run.bat",
            "c/run.bat",
            "a/extra.bat",
            "a/clean.bat",
            "a/removed.bat",
            "a/sub/serve.bat",
            "a/3party/vendor.bat",
            "fresh/go.bat",
            "a/App/Docker/run.bat",
            "a/App/Server/run.bat",
            "a/App/Web/run.bat",
            "a/App/mobile/run.bat",
        ] {
            write(&root, rel);
        }
        let services = vec![
            service(&root, "a", "WS / a"),
            service(&root, "b", "WS / b"),
            service(&root, "c", "WS / c"),
            service(&root, "a/App/Docker", "WS / Infra"),
            service(&root, "a/App/Server", "WS / Backend"),
            service(&root, "a/App/Web", "WS / a"),
        ];
        let ignored: HashSet<String> = [script_key(
            &root.join("a").display().to_string(),
            "removed.bat",
        )]
        .into();

        let quick = quick_scan(&services, &ignored, false);
        let deep = quick_scan(&services, &ignored, true);
        let _ = fs::remove_dir_all(&root);

        assert_eq!(quick.added.len(), 1);
        assert_eq!(quick.added[0].command, "extra.bat");
        assert_eq!(quick.added[0].group, "WS / a");
        assert_eq!(quick.added[0].color, ServiceColor::Purple);
        assert_eq!(quick.skipped, 2);

        let mut got: Vec<(&str, &str)> = deep
            .added
            .iter()
            .map(|s| (s.command.as_str(), s.group.as_str()))
            .collect();
        got.sort();
        assert_eq!(
            got,
            vec![
                ("extra.bat", "WS / a"),
                ("go.bat", "WS / fresh"),
                ("run.bat", "WS / a"),
                ("serve.bat", "WS / a"),
            ]
        );
    }
}
