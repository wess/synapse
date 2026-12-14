//! Liveness and termination by process id, for workers whose supervising
//! session is gone. A worker Synapse still owns is stopped through its own
//! handle; this is only for the orphans left behind when a session was killed
//! rather than closed.

use std::sync::OnceLock;

/// Which process table a process id belongs to. A process id is only a name
/// inside one PID namespace: two containers sharing a data volume each have a
/// process 42, and they are different processes. Every row that stores a
/// process id stores this beside it, so a reader can tell an id it can ask
/// about from one it cannot. Empty means a row written before this existed,
/// which is read as local: that is what every such row was.
pub fn host() -> &'static str {
    static HOST: OnceLock<String> = OnceLock::new();
    HOST.get_or_init(identify)
}

/// Whether a process id recorded under `host` can be asked about from here.
/// Anything else must be left alone: not reported dead, never signalled.
pub fn here(host: &str) -> bool {
    host.is_empty() || host == self::host()
}

#[cfg(target_os = "linux")]
fn identify() -> String {
    use std::os::unix::fs::MetadataExt;
    // The boot id tells kernels apart, and the namespace inode tells apart
    // containers running at once on one kernel. That inode is reused once its
    // namespace is gone, so the start time of the namespace's first process
    // is what tells this container from the one that held the inode before.
    let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .map(|value| value.trim().to_owned())
        .unwrap_or_default();
    let namespace = std::fs::metadata("/proc/self/ns/pid")
        .map(|meta| meta.ino().to_string())
        .unwrap_or_default();
    let started = std::fs::read_to_string("/proc/1/stat")
        .ok()
        .and_then(|stat| starttime(&stat))
        .unwrap_or_default();
    if boot.is_empty() || namespace.is_empty() {
        // Without either, the hostname is the next best name for a container.
        let name = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
        return format!("linux:{boot}:{namespace}:{started}:{}", name.trim());
    }
    format!("linux:{boot}:{namespace}:{started}")
}

/// Field 22 of `/proc/<pid>/stat`, counted after the command name, which is
/// parenthesised and may itself hold spaces and parentheses.
#[cfg(any(target_os = "linux", test))]
fn starttime(stat: &str) -> Option<String> {
    let (_, rest) = stat.rsplit_once(')')?;
    rest.split_whitespace().nth(19).map(str::to_owned)
}

#[cfg(target_os = "macos")]
fn identify() -> String {
    let mut buffer = [0u8; 64];
    let mut length = buffer.len();
    let found = unsafe {
        libc::sysctlbyname(
            c"kern.bootsessionuuid".as_ptr(),
            buffer.as_mut_ptr().cast(),
            &mut length,
            std::ptr::null_mut(),
            0,
        )
    } == 0;
    let uuid = if found {
        String::from_utf8_lossy(&buffer[..length])
            .trim_end_matches('\0')
            .to_owned()
    } else {
        String::new()
    };
    format!("macos:{uuid}")
}

#[cfg(windows)]
fn identify() -> String {
    format!(
        "windows:{}",
        std::env::var("COMPUTERNAME").unwrap_or_default()
    )
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn identify() -> String {
    String::from("unix:")
}

/// The id as `kill` wants it, or nothing when it does not name one process.
///
/// Zero is the caller's own group, and anything past `i32::MAX` wraps negative,
/// which `kill` reads as a group — or, at minus one, as every process this user
/// owns. These ids come back out of a database row, so a damaged one must not
/// be able to turn "stop this worker" into that.
#[cfg(unix)]
fn single(process: u32) -> Option<libc::pid_t> {
    libc::pid_t::try_from(process).ok().filter(|id| *id > 0)
}

/// Whether a process with this id exists and is this user's. One that belongs
/// to somebody else is refused the signal and reads as gone, which is the right
/// answer: everything asked about here was started by this user, so an id now
/// held by another account is an id that was handed on.
#[cfg(unix)]
pub fn alive(process: u32) -> bool {
    single(process).is_some_and(|id| unsafe { libc::kill(id, 0) } == 0)
}

/// Ask a process to stop.
#[cfg(unix)]
pub fn terminate(process: u32) {
    if let Some(id) = single(process) {
        unsafe {
            libc::kill(id, libc::SIGTERM);
        }
    }
}

#[cfg(windows)]
pub fn alive(process: u32) -> bool {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, WAIT_TIMEOUT},
        System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
    };
    if process == 0 {
        return false;
    }
    unsafe {
        let handle = OpenProcess(PROCESS_SYNCHRONIZE, 0, process);
        if handle.is_null() {
            return false;
        }
        let running = WaitForSingleObject(handle, 0) == WAIT_TIMEOUT;
        CloseHandle(handle);
        running
    }
}

#[cfg(windows)]
pub fn terminate(process: u32) {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::Threading::{OpenProcess, PROCESS_TERMINATE, TerminateProcess},
    };
    if process == 0 {
        return;
    }
    unsafe {
        let handle = OpenProcess(PROCESS_TERMINATE, 0, process);
        if !handle.is_null() {
            TerminateProcess(handle, 1);
            CloseHandle(handle);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_host_is_named_and_only_its_own_rows_are_local() {
        assert!(host().contains(':'));
        assert!(here(host()));
        assert!(here(""));
        assert!(!here("linux:another-kernel:4026531836"));
    }

    #[test]
    fn the_start_time_is_read_past_a_command_name_holding_spaces_and_parentheses() {
        let stat =
            "1 (my (odd) init) S 0 1 1 0 -1 4194560 100 0 0 0 1 2 0 0 20 0 1 0 98765 1000 10";
        assert_eq!(starttime(stat).as_deref(), Some("98765"));
        assert_eq!(starttime("garbage"), None);
    }

    #[test]
    fn this_process_is_alive_and_a_zero_id_is_never_one() {
        assert!(alive(std::process::id()));
        assert!(!alive(0));
    }

    #[cfg(unix)]
    #[test]
    fn an_id_that_would_name_a_group_names_nothing() {
        // As a signed id these are -1 and -2: every process, and a group.
        assert_eq!(single(u32::MAX), None);
        assert_eq!(single(u32::MAX - 1), None);
        assert_eq!(single(0), None);
        assert!(!alive(u32::MAX));
        // Would be `kill(-1, SIGTERM)` if the wrap got through.
        terminate(u32::MAX);
    }

    #[cfg(windows)]
    #[test]
    fn terminating_a_child_changes_its_liveness() {
        let mut child = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-Command", "Start-Sleep -Seconds 30"])
            .spawn()
            .unwrap();
        assert!(alive(child.id()));
        terminate(child.id());
        child.wait().unwrap();
        assert!(!alive(child.id()));
    }
}
