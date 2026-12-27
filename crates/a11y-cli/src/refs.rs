//! The standalone CLI stores the latest snapshot per desktop bus. Actions
//! validate the snapshot ID and bus before resolving an element reference.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use atspi::object_ref::{ObjectRef, ObjectRefOwned};
use atspi::zbus::names::UniqueName;
use atspi::zbus::zvariant::ObjectPath;
use serde::{Deserialize, Serialize};

use uuid::Uuid;

/// One row in the persisted refs file.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RefEntry {
    pub ref_id: String,
    pub bus_name: String,
    pub object_path: String,
    pub role: String,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl RefEntry {
    /// Bounding box center, used as the RFB fallback target.
    pub fn center(&self) -> (i32, i32) {
        let cx = self.x.saturating_add(self.width / 2);
        let cy = self.y.saturating_add(self.height / 2);
        (cx, cy)
    }

    /// Rebuild an `ObjectRefOwned` so we can construct proxies again.
    pub fn to_object_ref(&self) -> Result<ObjectRefOwned> {
        let name = UniqueName::try_from(self.bus_name.clone())
            .with_context(|| format!("invalid bus name {:?}", self.bus_name))?;
        let path = ObjectPath::try_from(self.object_path.clone())
            .with_context(|| format!("invalid object path {:?}", self.object_path))?;
        Ok(ObjectRef::new_owned(name, path))
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct RefIndex {
    snapshot_id: Uuid,
    bus_address: String,
    entries: Vec<RefEntry>,
}

fn refs_path(bus_address: &str) -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("A11Y_CLI_REFS") {
        return Ok(PathBuf::from(path));
    }
    let root = dirs::runtime_dir()
        .or_else(dirs::cache_dir)
        .context("No user runtime or cache directory; set A11Y_CLI_REFS")?;
    let mut hash = DefaultHasher::new();
    bus_address.hash(&mut hash);
    Ok(root
        .join("cura")
        .join(format!("a11y-{:016x}.json", hash.finish())))
}

pub fn write(bus_address: &str, entries: &[RefEntry]) -> Result<(PathBuf, Uuid)> {
    let path = refs_path(bus_address)?;
    let id = write_to(&path, bus_address, entries)?;
    Ok((path, id))
}

fn write_to(path: &Path, bus_address: &str, entries: &[RefEntry]) -> Result<Uuid> {
    let index = RefIndex {
        snapshot_id: Uuid::new_v4(),
        bus_address: bus_address.to_owned(),
        entries: entries.to_vec(),
    };
    let parent = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;
    let mut pending = tempfile::NamedTempFile::new_in(parent)?;
    serde_json::to_writer(&mut pending, &index).context("serialize refs index")?;
    pending.flush()?;
    pending
        .persist(path)
        .with_context(|| format!("write refs index to {}", path.display()))?;
    Ok(index.snapshot_id)
}

pub fn lookup(bus_address: &str, snapshot_id: Uuid, ref_id: &str) -> Result<RefEntry> {
    lookup_from(&refs_path(bus_address)?, bus_address, snapshot_id, ref_id)
}

fn lookup_from(
    path: &Path,
    bus_address: &str,
    snapshot_id: Uuid,
    ref_id: &str,
) -> Result<RefEntry> {
    let data =
        std::fs::read(path).with_context(|| format!("read refs index at {}", path.display()))?;
    let index: RefIndex = serde_json::from_slice(&data).context("parse refs index")?;
    if index.snapshot_id != snapshot_id || index.bus_address != bus_address {
        anyhow::bail!(
            "snapshot expired or belongs to another desktop (run `a11y-cli snapshot` again)"
        );
    }
    let normalized = normalize(ref_id);
    index
        .entries
        .into_iter()
        .find(|entry| entry.ref_id == normalized)
        .with_context(|| format!("ref {ref_id} is not present in the snapshot"))
}

/// Normalize ref ids like `e3`, `E03`, or `ref=e3` to the canonical `eN` form.
pub fn normalize(ref_id: &str) -> String {
    let trimmed = ref_id.trim();
    let lower = trimmed.to_ascii_lowercase();
    let without_prefix = lower.strip_prefix("ref=").unwrap_or(&lower);
    let without_e = without_prefix.strip_prefix('e').unwrap_or(without_prefix);
    match without_e.parse::<u32>() {
        Ok(idx) if idx > 0 => format!("e{idx}"),
        _ => trimmed.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample_entry() -> RefEntry {
        RefEntry {
            ref_id: "e1".to_string(),
            bus_name: ":1.42".to_string(),
            object_path: "/org/a11y/atspi/accessible/root".to_string(),
            role: "push button".to_string(),
            name: "Reload".to_string(),
            x: 100,
            y: 50,
            width: 30,
            height: 20,
        }
    }

    #[test]
    fn normalize_accepts_canonical_form() {
        assert_eq!(normalize("e3"), "e3");
    }

    #[test]
    fn normalize_uppercases_and_strips_padding() {
        assert_eq!(normalize("  E3  "), "e3");
        assert_eq!(normalize("E03"), "e3");
    }

    #[test]
    fn normalize_handles_bare_numbers() {
        assert_eq!(normalize("3"), "e3");
        assert_eq!(normalize("007"), "e7");
    }

    #[test]
    fn normalize_strips_ref_prefix() {
        assert_eq!(normalize("ref=e3"), "e3");
        assert_eq!(normalize("REF=E03"), "e3");
        assert_eq!(normalize("ref=7"), "e7");
    }

    #[test]
    fn normalize_falls_back_for_invalid_inputs() {
        assert_eq!(normalize("e0"), "e0");
        assert_eq!(normalize("abc"), "abc");
        assert_eq!(normalize(""), "");
    }

    #[test]
    fn center_returns_midpoint_of_bounding_box() {
        let entry = RefEntry {
            x: 100,
            y: 50,
            width: 40,
            height: 20,
            ..sample_entry()
        };
        assert_eq!(entry.center(), (120, 60));
    }

    #[test]
    fn center_handles_zero_dimensions() {
        let entry = RefEntry {
            x: 10,
            y: 20,
            width: 0,
            height: 0,
            ..sample_entry()
        };
        assert_eq!(entry.center(), (10, 20));
    }

    #[test]
    fn replacement_refs_reject_stale_snapshot_and_different_bus() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("refs.json");
        let first = write_to(&path, "bus-a", &[sample_entry()]).unwrap();
        let replaced = RefEntry {
            name: "Stop".into(),
            ..sample_entry()
        };
        let second = write_to(&path, "bus-a", &[replaced]).unwrap();

        assert!(lookup_from(&path, "bus-a", first, "e1").is_err());
        assert!(lookup_from(&path, "bus-b", second, "e1").is_err());
        assert!(lookup_from(&path, "bus-a", second, "e99").is_err());
        assert_eq!(
            lookup_from(&path, "bus-a", second, "REF=E1").unwrap().name,
            "Stop"
        );
    }

    #[test]
    fn readers_never_observe_an_incomplete_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("refs.json");
        write_to(&path, "bus-a", &[sample_entry()]).unwrap();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                for _ in 0..30 {
                    write_to(&path, "bus-a", &[sample_entry()]).unwrap();
                }
            });
            for _ in 0..100 {
                let data = std::fs::read(&path).unwrap();
                let result: RefIndex = serde_json::from_slice(&data).unwrap();
                assert_eq!(result.entries.len(), 1);
            }
        });
    }
}
