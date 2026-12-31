//! Panic-isolated Blocks session wrapper and contained-path validation for `clay-mcp`.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use clay_blocks::ClayBlocksSession;

/// Extract a readable message from a caught panic payload.
fn panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic".to_string()
    }
}

/// Thread-safe wrapper around `ClayBlocksSession` that catches solver panics and recovers from
/// mutex poisoning by discarding and rebuilding the Blocks session without touching Clay's
/// design store (S-3 / M12).
pub struct SafeBlocksSession {
    inner: Mutex<Option<ClayBlocksSession>>,
    memory_budget_bytes: usize,
}

impl SafeBlocksSession {
    pub fn new(memory_budget_bytes: usize) -> Self {
        Self {
            inner: Mutex::new(None),
            memory_budget_bytes,
        }
    }

    /// Run a Blocks operation with panic isolation and automatic poison recovery.
    ///
    /// If `create_if_missing` is `true`, lazily creates a fresh `ClayBlocksSession` when none
    /// exists (including after a prior panic reset). If `false`, returns an error when no
    /// session is active yet.
    pub fn with_session<T>(
        &self,
        create_if_missing: bool,
        f: impl FnOnce(&mut ClayBlocksSession) -> Result<T, String>,
    ) -> Result<T, String> {
        self.with_session_cancellable(create_if_missing, None, f)
    }

    /// Run a Blocks operation with panic isolation, poison recovery, and cooperative cancellation
    /// checked before and after acquiring the session lock.
    pub fn with_session_cancellable<T>(
        &self,
        create_if_missing: bool,
        cancel: Option<&AtomicBool>,
        f: impl FnOnce(&mut ClayBlocksSession) -> Result<T, String>,
    ) -> Result<T, String> {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err("cancelled by client before acquiring analysis session".to_string());
        }

        let mut guard = match self.inner.lock() {
            Ok(g) => g,
            Err(poisoned) => {
                let mut g = poisoned.into_inner();
                *g = None;
                self.inner.clear_poison();
                g
            }
        };

        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err("cancelled by client before solve started".to_string());
        }

        if guard.is_none() {
            if !create_if_missing {
                return Err("no studies have been analyzed yet".to_string());
            }
            let budget = self.memory_budget_bytes;
            match catch_unwind(AssertUnwindSafe(|| ClayBlocksSession::new(budget))) {
                Ok(sess) => *guard = Some(sess),
                Err(payload) => {
                    return Err(format!(
                        "Blocks session initialization panicked ({}); Clay's built designs are unaffected.",
                        panic_message(payload)
                    ));
                }
            }
        }

        let sess = guard.as_mut().expect("session initialized above");
        match catch_unwind(AssertUnwindSafe(|| f(sess))) {
            Ok(res) => res,
            Err(payload) => {
                *guard = None;
                Err(format!(
                    "Blocks solver panicked ({}); the analysis session was reset. Clay's built designs are unaffected.",
                    panic_message(payload)
                ))
            }
        }
    }
}

/// Resolve a user-supplied relative path against `cwd`, enforcing strict containment inside
/// canonical `cwd` (S-2).
///
/// Rejects:
/// - empty paths or `.` alone (when `allow_cwd_root` is false)
/// - absolute paths (`/etc/...`, `C:\...`)
/// - parent directory traversal (`..`)
/// - symlinks (including intermediate directory symlinks) that resolve outside `cwd` or are broken
pub fn resolve_contained_path(
    cwd: &Path,
    raw: &str,
    allow_cwd_root: bool,
) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("path must not be empty".to_string());
    }
    let rel = Path::new(trimmed);
    if rel.is_absolute() {
        return Err(format!(
            "absolute path '{trimmed}' is not allowed; use a relative path inside the working directory"
        ));
    }

    let mut normals = Vec::new();
    for comp in rel.components() {
        match comp {
            Component::Normal(part) => normals.push(part),
            Component::CurDir => {}
            Component::ParentDir => {
                return Err(format!(
                    "path '{trimmed}' contains '..'; parent directory traversal is not allowed"
                ));
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(format!(
                    "absolute path '{trimmed}' is not allowed; use a relative path inside the working directory"
                ));
            }
        }
    }

    if normals.is_empty() && !allow_cwd_root {
        return Err(format!(
            "path '{trimmed}' must name a subdirectory or file inside the working directory"
        ));
    }

    let canon_cwd = std::fs::canonicalize(cwd)
        .map_err(|e| format!("cannot canonicalize server working directory: {e}"))?;

    let mut cur = canon_cwd.clone();
    for part in normals {
        cur = cur.join(part);
        // Check symlink_metadata (does not follow symlinks) so dangling symlinks are caught too.
        if cur.symlink_metadata().is_ok() {
            let resolved = std::fs::canonicalize(&cur).map_err(|e| {
                format!("path '{trimmed}' could not be resolved safely (broken symlink or inaccessible): {e}")
            })?;
            if !resolved.starts_with(&canon_cwd) {
                return Err(format!(
                    "path '{trimmed}' escapes the server's working directory via a symlink"
                ));
            }
            cur = resolved;
        }
    }

    if !cur.starts_with(&canon_cwd) {
        return Err(format!(
            "path '{trimmed}' escapes the server's working directory"
        ));
    }
    Ok(cur)
}

/// Validate an output directory for `export_study_bundle`: must stay inside `cwd`, must not be an
/// existing regular file, and must be empty unless `overwrite` is `true` (S-2).
pub fn resolve_export_dir(cwd: &Path, raw: &str, overwrite: bool) -> Result<PathBuf, String> {
    let dir = resolve_contained_path(cwd, raw, false)?;
    if dir.exists() {
        if !dir.is_dir() {
            return Err(format!(
                "output path '{}' exists and is not a directory",
                raw.trim()
            ));
        }
        let mut entries = std::fs::read_dir(&dir)
            .map_err(|e| format!("cannot inspect output directory '{}': {e}", raw.trim()))?;
        if entries.next().is_some() && !overwrite {
            return Err(format!(
                "output directory '{}' is not empty; pass overwrite: true to write into an \
                 existing non-empty directory, or choose a new empty directory",
                raw.trim()
            ));
        }
    }
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clay_blocks::{AnalyzeSpec, BcSpec, BcValue};
    use clay_core::Design;
    use std::collections::BTreeMap;

    #[test]
    fn panic_in_blocks_session_recovers_and_subsequent_call_succeeds() {
        let safe = SafeBlocksSession::new(256 * 1024 * 1024);

        // Simulate a solver panic inside the session.
        let err = safe
            .with_session::<()>(true, |_sess| panic!("simulated solver crash"))
            .unwrap_err();
        assert!(err.contains("panicked"), "{err}");
        assert!(err.contains("simulated solver crash"), "{err}");
        assert!(err.contains("unaffected"), "{err}");

        // Session was reset: read-only calls report no studies cleanly instead of panicking.
        let cmp_err = safe
            .with_session(false, |sess| sess.compare("study_1", "study_2"))
            .unwrap_err();
        assert!(cmp_err.contains("no studies"), "{cmp_err}");

        // A new analysis rebuilds the session cleanly and succeeds.
        let design = Design::build("cuboid([0, 0, 0], [40, 10, 10])").unwrap();
        let spec = AnalyzeSpec {
            name: "after_panic".into(),
            physics: serde_json::from_str("\"solid_mechanics\"").unwrap(),
            solid_material: Some(serde_json::json!("structural_steel")),
            fluid_material: None,
            boundary_conditions: vec![
                BcSpec {
                    id: "fix".into(),
                    kind: "fixed".into(),
                    targets: vec!["x_min".into()],
                    values: BTreeMap::new(),
                },
                BcSpec {
                    id: "load".into(),
                    kind: "force".into(),
                    targets: vec!["x_max".into()],
                    values: BTreeMap::from([("z".into(), BcValue::new(-100.0, "N"))]),
                },
            ],
            voxel_size_mm: Some(2.5),
            fluid_domain_mm: None,
            modal_modes: 0,
            enable_sbm: false,
            enable_agfem: false,
            refine_hotspots: 0,
        };
        let out = safe
            .with_session(true, |sess| sess.analyze("d1", &design, spec))
            .unwrap();
        assert!(out.summary.estimates.max_displacement_m.unwrap() > 0.0);
    }

    #[test]
    fn poisoned_mutex_is_recovered_and_cleared() {
        let safe = std::sync::Arc::new(SafeBlocksSession::new(64 * 1024 * 1024));
        let safe2 = std::sync::Arc::clone(&safe);
        // Directly poison the inner mutex on another thread (bypassing catch_unwind).
        let _ = std::thread::spawn(move || {
            let _g = safe2.inner.lock().unwrap();
            panic!("direct poison");
        })
        .join();
        assert!(safe.inner.is_poisoned());

        // SafeBlocksSession recovers cleanly and clears the poison bit.
        let res = safe.with_session(true, |sess| Ok(sess.backend_name()));
        assert!(res.is_ok(), "{res:?}");
        assert!(!safe.inner.is_poisoned());
    }

    #[test]
    fn contained_path_rejects_absolute_parent_and_escape_symlink() {
        let base = std::env::temp_dir().join(format!("clay-mcp-s2-{}", std::process::id()));
        let outside =
            std::env::temp_dir().join(format!("clay-mcp-s2-outside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let _ = std::fs::remove_dir_all(&outside);
        std::fs::create_dir_all(&base).unwrap();
        std::fs::create_dir_all(&outside).unwrap();

        // Rejects empty, '.', absolute, '..'
        assert!(resolve_export_dir(&base, "", false).is_err());
        assert!(resolve_export_dir(&base, ".", false).is_err());
        assert!(resolve_export_dir(&base, "/tmp/escape", false).is_err());
        assert!(resolve_export_dir(&base, "../escape", false).is_err());
        assert!(resolve_export_dir(&base, "sub/../../escape", false).is_err());

        // Rejects non-empty directory unless overwrite = true
        let nonempty = base.join("existing");
        std::fs::create_dir_all(&nonempty).unwrap();
        std::fs::write(nonempty.join("keep.txt"), "hello").unwrap();
        let err = resolve_export_dir(&base, "existing", false).unwrap_err();
        assert!(err.contains("not empty"), "{err}");
        assert!(resolve_export_dir(&base, "existing", true).is_ok());

        // Empty directory is allowed without overwrite
        let empty = base.join("empty_dir");
        std::fs::create_dir_all(&empty).unwrap();
        assert!(resolve_export_dir(&base, "empty_dir", false).is_ok());

        // Rejects symlink escaping cwd
        #[cfg(unix)]
        {
            let link = base.join("escape_link");
            std::os::unix::fs::symlink(&outside, &link).unwrap();
            let err = resolve_export_dir(&base, "escape_link/sub", false).unwrap_err();
            assert!(err.contains("escapes"), "{err}");
        }

        let _ = std::fs::remove_dir_all(&base);
        let _ = std::fs::remove_dir_all(&outside);
    }
}
