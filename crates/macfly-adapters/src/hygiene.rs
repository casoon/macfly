//! Workspace-Hygiene: Audit von Downloads, Schreibtisch und Build-Artefakten (nur lesend)
//! und Papierkorb-Pläne. Nichts wird gelöscht; der Finder legt Objekte in den Papierkorb.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use macfly_core::config::ProfileConfig;
use macfly_core::error::MacflyError;
use macfly_core::plan::PlanOperation;
use serde::{Deserialize, Serialize};

use crate::jxa::run_jxa;

const SCRIPT_TRASH: &str = include_str!("../scripts/files_trash.js");
const MAX_DEPTH: usize = 5;
const MAX_ITEMS: usize = 100;

#[derive(Debug, Clone, Serialize)]
pub struct HygieneItem {
    pub path: String,
    /// `file`, `folder` oder die Art des Build-Artefakts (`node_modules`, `cargo_target`, …)
    pub kind: String,
    pub size_bytes: u64,
    pub last_used_days: u64,
}

#[derive(Debug, Serialize)]
pub struct HygieneReport {
    pub roots: Vec<String>,
    pub older_than_days: u64,
    pub min_size_mb: u64,
    pub stale: Vec<HygieneItem>,
    pub large: Vec<HygieneItem>,
    pub artifacts: Vec<HygieneItem>,
    pub stale_bytes: u64,
    pub artifact_bytes: u64,
}

#[derive(Debug, Deserialize)]
struct RawMutateResponse {
    ok: bool,
    detail: String,
}

pub struct HygieneAdapter {
    timeout_secs: u64,
}

fn days_since(t: SystemTime) -> u64 {
    SystemTime::now()
        .duration_since(t)
        .unwrap_or(Duration::ZERO)
        .as_secs()
        / 86_400
}

/// Zuletzt benutzt: das spätere von Zugriffs- und Änderungsdatum.
fn last_used(meta: &fs::Metadata) -> SystemTime {
    let m = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
    let a = meta.accessed().unwrap_or(SystemTime::UNIX_EPOCH);
    m.max(a)
}

/// Größe in Bytes und letzte Benutzung; folgt keinen Symlinks, zählt höchstens 200 000 Einträge.
/// Das Datum eines Ordners ändert sich nicht, wenn tief darin gearbeitet wird: Es zählt das
/// jüngste im ganzen Baum. Vom Ordner selbst nur die Änderung, denn schon dieses Auflisten ist ein Zugriff.
fn tree_usage(path: &Path) -> (u64, SystemTime) {
    let mut total = 0u64;
    let mut newest = SystemTime::UNIX_EPOCH;
    let mut stack = vec![path.to_path_buf()];
    let mut seen = 0usize;
    while let Some(p) = stack.pop() {
        let Ok(meta) = fs::symlink_metadata(&p) else {
            continue;
        };
        if meta.is_dir() {
            newest = newest.max(meta.modified().unwrap_or(SystemTime::UNIX_EPOCH));
            if let Ok(rd) = fs::read_dir(&p) {
                for e in rd.flatten() {
                    seen += 1;
                    if seen > 200_000 {
                        return (total, newest);
                    }
                    stack.push(e.path());
                }
            }
        } else {
            total += meta.len();
            newest = newest.max(last_used(&meta));
        }
    }
    (total, newest)
}

fn artifact_kind(dir: &Path, name: &str) -> Option<&'static str> {
    let parent = dir.parent()?;
    match name {
        "node_modules" if parent.join("package.json").exists() => Some("node_modules"),
        "target" if parent.join("Cargo.toml").exists() => Some("cargo_target"),
        ".build" if parent.join("Package.swift").exists() => Some("swift_build"),
        ".venv" | "venv" if dir.join("pyvenv.cfg").exists() => Some("python_venv"),
        "__pycache__" => Some("python_cache"),
        _ => None,
    }
}

fn find_artifacts(root: &Path, out: &mut Vec<HygieneItem>) {
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let path = e.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if !meta.is_dir() {
                continue;
            }
            let name = e.file_name().to_string_lossy().to_string();
            if let Some(kind) = artifact_kind(&path, &name) {
                let (size_bytes, used) = tree_usage(&path);
                out.push(HygieneItem {
                    path: path.display().to_string(),
                    kind: kind.to_string(),
                    size_bytes,
                    last_used_days: days_since(used),
                });
                continue;
            }
            if name.starts_with('.') || depth + 1 >= MAX_DEPTH {
                continue;
            }
            stack.push((path, depth + 1));
        }
    }
}

impl HygieneAdapter {
    pub fn new(timeout_secs: u64) -> Self {
        Self { timeout_secs }
    }

    /// Prüft die erlaubten Ordner (oder eine Auswahl davon) rein lesend.
    pub fn audit(
        &self,
        profile: &ProfileConfig,
        dirs: &[String],
        older_than_days: u64,
        min_size_mb: u64,
    ) -> Result<HygieneReport, MacflyError> {
        let roots: Vec<PathBuf> = if dirs.is_empty() {
            profile.hygiene.roots()
        } else {
            let mut v = Vec::new();
            for d in dirs {
                // Ein erlaubter Ordner selbst ist als Audit-Wurzel in Ordnung.
                let probe = format!("{}/x", d.trim_end_matches('/'));
                let checked = profile.hygiene.check_path(&probe)?;
                v.push(checked.parent().map(Path::to_path_buf).unwrap_or(checked));
            }
            v
        };
        let min_bytes = min_size_mb * 1_048_576;
        let mut stale = Vec::new();
        let mut large = Vec::new();
        let mut artifacts = Vec::new();

        for root in &roots {
            let Ok(rd) = fs::read_dir(root) else { continue };
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                if name.starts_with('.') {
                    continue;
                }
                let path = e.path();
                let Ok(meta) = fs::symlink_metadata(&path) else {
                    continue;
                };
                if meta.file_type().is_symlink() {
                    continue;
                }
                let (size, used) = tree_usage(&path);
                let item = HygieneItem {
                    path: path.display().to_string(),
                    kind: if meta.is_dir() { "folder" } else { "file" }.to_string(),
                    size_bytes: size,
                    last_used_days: days_since(used),
                };
                if item.last_used_days >= older_than_days {
                    stale.push(item.clone());
                }
                if size >= min_bytes {
                    large.push(item);
                }
            }
            find_artifacts(root, &mut artifacts);
        }

        for list in [&mut stale, &mut large, &mut artifacts] {
            list.sort_by_key(|i| std::cmp::Reverse(i.size_bytes));
            list.truncate(MAX_ITEMS);
        }
        let stale_bytes = stale.iter().map(|i| i.size_bytes).sum();
        let artifact_bytes = artifacts.iter().map(|i| i.size_bytes).sum();
        Ok(HygieneReport {
            roots: roots.iter().map(|r| r.display().to_string()).collect(),
            older_than_days,
            min_size_mb,
            stale,
            large,
            artifacts,
            stale_bytes,
            artifact_bytes,
        })
    }

    pub fn execute_operation(
        &self,
        profile: &ProfileConfig,
        op: &PlanOperation,
    ) -> Result<String, MacflyError> {
        let PlanOperation::FilesTrash { paths, .. } = op else {
            return Err(MacflyError::PlanError(
                "Operation gehört nicht zum Hygiene-Adapter".to_string(),
            ));
        };
        let resolved = resolve_trash_paths(profile, paths)?;
        let res: RawMutateResponse = run_jxa(
            "Finder",
            SCRIPT_TRASH,
            &serde_json::json!({ "paths": resolved }),
            self.timeout_secs,
        )?;
        if !res.ok {
            return Err(MacflyError::ScriptError(res.detail));
        }
        Ok(res.detail)
    }
}

/// Echte Pfade der Objekte für den Papierkorb, alle innerhalb der erlaubten Ordner.
fn resolve_trash_paths(
    profile: &ProfileConfig,
    paths: &[String],
) -> Result<Vec<String>, MacflyError> {
    let roots: Vec<PathBuf> = profile
        .hygiene
        .roots()
        .iter()
        .filter_map(|r| fs::canonicalize(r).ok())
        .collect();
    let mut resolved = Vec::new();
    for raw in paths {
        // Neu zusammengesetzt, denn mit Schrägstrich am Ende gälte ein Link als sein Ziel.
        let lexical: PathBuf = profile.hygiene.check_path(raw)?.components().collect();
        // Der Finder löst einen Link auf und nähme das Ziel statt des Links.
        if lexical.is_symlink() {
            return Err(MacflyError::PlanError(format!(
                "'{raw}' ist ein Symlink; nenne das Ziel selbst oder entferne den Link von Hand"
            )));
        }
        // Symlinks dürfen nicht aus dem erlaubten Ordner hinausführen.
        let real = fs::canonicalize(&lexical)
            .map_err(|_| MacflyError::NotFound(format!("Pfad '{raw}' existiert nicht")))?;
        if !roots.iter().any(|r| real.starts_with(r) && &real != r) {
            return Err(MacflyError::ScopeDenied(format!(
                "Pfad '{raw}' führt außerhalb von `hygiene.allow_dirs`"
            )));
        }
        resolved.push(real.display().to_string());
    }
    Ok(resolved)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("macfly-hyg-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn finds_artifacts_only_next_to_their_project_files() {
        let root = temp_dir("art");
        let proj = root.join("app");
        fs::create_dir_all(proj.join("node_modules/x")).unwrap();
        fs::write(proj.join("node_modules/x/a.js"), "1234").unwrap();
        fs::create_dir_all(root.join("loose/node_modules")).unwrap();
        fs::write(proj.join("package.json"), "{}").unwrap();
        let mut out = Vec::new();
        find_artifacts(&root, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].kind, "node_modules");
        assert_eq!(out[0].size_bytes, 4);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_symlink_never_sends_its_target_to_the_trash() {
        let root = temp_dir("link");
        fs::write(root.join("ziel.txt"), "x").unwrap();
        std::os::unix::fs::symlink(root.join("ziel.txt"), root.join("link")).unwrap();
        let mut profile = ProfileConfig::default();
        profile.hygiene.allow_dirs = vec![root.display().to_string()];
        let check =
            |name: &str| resolve_trash_paths(&profile, &[root.join(name).display().to_string()]);
        assert_eq!(check("ziel.txt").unwrap().len(), 1);
        fs::create_dir(root.join("ordner")).unwrap();
        std::os::unix::fs::symlink(root.join("ordner"), root.join("zu")).unwrap();
        for link in ["link", "zu", "zu/", "zu/."] {
            assert!(check(link).is_err(), "{link}");
        }
        assert_eq!(check("ordner/").unwrap().len(), 1);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_folder_counts_as_used_when_something_deep_inside_changed() {
        let root = temp_dir("used");
        let deep = root.join("projekt/src");
        fs::create_dir_all(&deep).unwrap();
        fs::write(deep.join("neu.txt"), "x").unwrap();
        let old = SystemTime::now() - Duration::from_secs(400 * 86_400);
        for dir in [&deep, &root.join("projekt")] {
            fs::File::open(dir).unwrap().set_modified(old).unwrap();
        }
        let mut profile = ProfileConfig::default();
        profile.hygiene.allow_dirs = vec![root.display().to_string()];
        let audit = || HygieneAdapter::new(5).audit(&profile, &[], 90, 1).unwrap();
        assert!(audit().stale.is_empty());
        let file = fs::File::options()
            .write(true)
            .open(deep.join("neu.txt"))
            .unwrap();
        file.set_times(fs::FileTimes::new().set_accessed(old).set_modified(old))
            .unwrap();
        assert_eq!(audit().stale.len(), 1);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn audit_reports_large_items_and_skips_hidden() {
        let root = temp_dir("audit");
        fs::write(root.join("big.bin"), vec![0u8; 2 * 1_048_576]).unwrap();
        fs::write(root.join(".hidden"), "x").unwrap();
        let mut profile = ProfileConfig::default();
        profile.hygiene.allow_dirs = vec![root.display().to_string()];
        let rep = HygieneAdapter::new(5).audit(&profile, &[], 90, 1).unwrap();
        assert_eq!(rep.large.len(), 1);
        assert!(rep.large[0].path.ends_with("big.bin"));
        assert!(rep.stale.is_empty());
        let _ = fs::remove_dir_all(root);
    }
}
