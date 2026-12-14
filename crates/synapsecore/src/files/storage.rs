//! What the data folder sits on, and whether SQLite can be trusted there.
//!
//! The store is SQLite in WAL mode: it needs POSIX locks that every process
//! sees, and a shared-memory index every process maps. Both hold on a disk the
//! kernel owns, including a Docker named volume, which lives inside the engine's
//! own Linux. Neither is promised across a network share or a bind mount from
//! another operating system, where a lock taken on one side can go unseen on
//! the other. That is how a store is corrupted, and nothing reports it until
//! the integrity check does.

use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A disk this kernel owns. Safe for any number of processes on it.
    Local,
    /// The container's own writable layer: safe, and gone with the container.
    Layer,
    /// Memory. Safe, and gone at the next restart.
    Memory,
    /// Shared with another kernel: a network share, or a host folder passed
    /// through to a VM. Locks are not reliable across it.
    Shared,
    /// A filesystem this build does not know.
    Unknown,
}

#[derive(Clone, Debug, Serialize)]
pub struct Storage {
    pub folder: PathBuf,
    pub filesystem: String,
    pub kind: Kind,
    /// Whether this process runs inside a container.
    pub container: bool,
}

impl Storage {
    /// One line a person can act on, or nothing when there is nothing to do.
    pub fn advice(&self) -> Option<&'static str> {
        match self.kind {
            Kind::Local | Kind::Unknown => None,
            Kind::Layer => Some(
                "this folder is the container's own layer and goes when the container does; \
                 mount a named volume here",
            ),
            Kind::Memory => Some("this folder is in memory and is lost at the next restart"),
            Kind::Shared => Some(
                "this folder is shared with another machine or the host, where SQLite locks \
                 are not reliable; use a named Docker volume, or keep the store on a local disk",
            ),
        }
    }
}

pub fn probe(folder: &Path) -> Storage {
    let existing = folder
        .ancestors()
        .find(|path| path.exists())
        .unwrap_or(Path::new("/"));
    let existing = existing
        .canonicalize()
        .unwrap_or_else(|_| existing.to_path_buf());
    let container = incontainer();
    let filesystem = filesystem(&existing).unwrap_or_default();
    Storage {
        folder: folder.to_path_buf(),
        kind: classify(&filesystem, container),
        filesystem,
        container,
    }
}

fn classify(filesystem: &str, container: bool) -> Kind {
    let name = filesystem.to_ascii_lowercase();
    let shared = [
        "nfs",
        "cifs",
        "smb",
        "9p",
        "virtiofs",
        "fuse",
        "grpcfuse",
        "fakeowner",
        "webdav",
        "afpfs",
        "ceph",
        "glusterfs",
        "vboxsf",
        "prl_fs",
        "lustre",
    ];
    if shared.iter().any(|prefix| name.starts_with(prefix)) || name.contains("sshfs") {
        return Kind::Shared;
    }
    match name.as_str() {
        "overlay" | "aufs" | "overlayfs" if container => Kind::Layer,
        "tmpfs" | "ramfs" => Kind::Memory,
        "ext2" | "ext3" | "ext4" | "xfs" | "btrfs" | "zfs" | "f2fs" | "bcachefs" | "apfs"
        | "hfs" | "ufs" | "ntfs" | "refs" | "overlay" => Kind::Local,
        _ => Kind::Unknown,
    }
}

fn incontainer() -> bool {
    if Path::new("/.dockerenv").exists() || Path::new("/run/.containerenv").exists() {
        return true;
    }
    if std::env::var_os("REMOTE_CONTAINERS").is_some() || std::env::var_os("CODESPACES").is_some() {
        return true;
    }
    std::fs::read_to_string("/proc/1/cgroup").is_ok_and(|text| {
        ["docker", "containerd", "kubepods", "libpod", "lxc"]
            .iter()
            .any(|word| text.contains(word))
    })
}

/// The filesystem type of the mount holding `path`, from the mount table, so a
/// bind mount reads as what it is (`virtiofs`, `fakeowner`) rather than as the
/// magic number every FUSE filesystem shares.
#[cfg(target_os = "linux")]
fn filesystem(path: &Path) -> Option<String> {
    let table = std::fs::read_to_string("/proc/self/mountinfo").ok()?;
    mountfor(&table, path)
}

#[cfg(any(target_os = "linux", test))]
fn mountfor(table: &str, path: &Path) -> Option<String> {
    let mut best: Option<(usize, String)> = None;
    for line in table.lines() {
        let Some((left, right)) = line.split_once(" - ") else {
            continue;
        };
        let (Some(point), Some(kind)) = (left.split(' ').nth(4), right.split(' ').next()) else {
            continue;
        };
        let point = point.replace("\\040", " ");
        let kind = kind.to_owned();
        if path.starts_with(&point) {
            let depth = Path::new(&point).components().count();
            // Later lines stack over earlier ones at the same point.
            if best.as_ref().is_none_or(|(seen, _)| depth >= *seen) {
                best = Some((depth, kind));
            }
        }
    }
    best.map(|(_, kind)| kind)
}

#[cfg(target_os = "macos")]
fn filesystem(path: &Path) -> Option<String> {
    use std::os::unix::ffi::OsStrExt;
    let name = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut stat: libc::statfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statfs(name.as_ptr(), &mut stat) } != 0 {
        return None;
    }
    let bytes: Vec<u8> = stat
        .f_fstypename
        .iter()
        .take_while(|byte| **byte != 0)
        .map(|byte| *byte as u8)
        .collect();
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn filesystem(_path: &Path) -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_named_volume_is_local_and_a_host_folder_passed_into_a_vm_is_shared() {
        assert_eq!(classify("ext4", true), Kind::Local);
        assert_eq!(classify("xfs", false), Kind::Local);
        assert_eq!(classify("apfs", false), Kind::Local);
        for name in [
            "virtiofs",
            "fakeowner",
            "grpcfuse",
            "fuse.sshfs",
            "nfs4",
            "cifs",
            "9p",
        ] {
            assert_eq!(classify(name, true), Kind::Shared, "{name}");
        }
    }

    #[test]
    fn the_containers_own_layer_is_called_out_and_memory_is_lost_at_restart() {
        assert_eq!(classify("overlay", true), Kind::Layer);
        assert_eq!(classify("overlay", false), Kind::Local);
        assert_eq!(classify("tmpfs", false), Kind::Memory);
        assert_eq!(classify("somethingnew", false), Kind::Unknown);
    }

    #[test]
    fn the_deepest_mount_holding_a_path_names_its_filesystem() {
        let table = "\
22 1 0:21 / / rw,relatime - overlay overlay rw
30 22 0:40 / /synapse rw,relatime - ext4 /dev/vda1 rw
31 22 0:41 / /workspaces/my\\040app rw,relatime - fakeowner mount rw
";
        assert_eq!(
            mountfor(table, Path::new("/synapse/brain.db")).unwrap(),
            "ext4"
        );
        assert_eq!(
            mountfor(table, Path::new("/home/vscode")).unwrap(),
            "overlay"
        );
        assert_eq!(
            mountfor(table, Path::new("/workspaces/my app/.synapse")).unwrap(),
            "fakeowner"
        );
    }
}
