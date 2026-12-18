//! The places a panel can jump to from the drive menu (Alt+F1/Alt+F2):
//! drive letters on Windows, mounted filesystems elsewhere.
//!
//! [`list`] may block (it reads `/proc/self/mountinfo` or asks Windows
//! for its drives), so callers run it on a worker thread. The parsers
//! below it are pure and tested on every platform.

#[cfg(target_os = "macos")]
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// One entry of the drive menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drive {
    /// Folder the panel changes to.
    pub path: PathBuf,
    /// Short name shown first (`C:`, `/`, `Home`, a volume name).
    pub label: String,
    /// What it is: the filesystem type or the kind of drive.
    pub detail: String,
    /// Key that picks the entry in the menu.
    pub hotkey: Option<char>,
}

/// The drives and mounted filesystems of this machine, with the home
/// folder first where there is one. Never fails: what cannot be read is
/// left out, and `/` (or the system drive) is always present.
pub fn list(home: Option<&Path>) -> Vec<Drive> {
    let mut out = Vec::new();
    if let Some(home) = home {
        out.push(Drive {
            path: home.to_path_buf(),
            label: "Home".into(),
            detail: home.display().to_string(),
            hotkey: None,
        });
    }
    out.extend(platform_drives());
    assign_hotkeys(&mut out);
    out
}

/// Gives each entry without a hotkey the next free digit, 1 to 9 then 0.
fn assign_hotkeys(drives: &mut [Drive]) {
    let mut free = "1234567890"
        .chars()
        .filter(|c| !drives.iter().any(|d| d.hotkey == Some(*c)))
        .collect::<Vec<_>>()
        .into_iter();
    for d in drives.iter_mut().filter(|d| d.hotkey.is_none()) {
        d.hotkey = free.next();
    }
}

/// Index of the entry whose path is the longest prefix of `dir` (the
/// drive or mount `dir` is on), if any.
pub fn containing(drives: &[Drive], dir: &Path) -> Option<usize> {
    drives
        .iter()
        .enumerate()
        .filter(|(_, d)| dir.starts_with(&d.path))
        .max_by_key(|(_, d)| d.path.components().count())
        .map(|(i, _)| i)
}

/// A mounted filesystem from `/proc/self/mountinfo`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mount {
    /// Mount point.
    pub point: PathBuf,
    /// Filesystem type (`ext4`, `nfs4`, `fuse.sshfs`).
    pub fstype: String,
}

/// Undoes the octal escapes (`\040` for a space) mountinfo uses in paths.
fn unescape(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\'
            && i + 3 < b.len()
            && (b'0'..=b'3').contains(&b[i + 1])
            && b[i + 2..i + 4].iter().all(|c| (b'0'..=b'7').contains(c))
        {
            let v = (b[i + 1] - b'0') * 64 + (b[i + 2] - b'0') * 8 + (b[i + 3] - b'0');
            out.push(v);
            i += 4;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    out
}

#[cfg(unix)]
fn path_from_bytes(bytes: Vec<u8>) -> PathBuf {
    use std::os::unix::ffi::OsStringExt;
    PathBuf::from(std::ffi::OsString::from_vec(bytes))
}

#[cfg(not(unix))]
fn path_from_bytes(bytes: Vec<u8>) -> PathBuf {
    PathBuf::from(String::from_utf8_lossy(&bytes).into_owned())
}

/// Parses the contents of `/proc/self/mountinfo`: field 5 is the mount
/// point, the field after the ` - ` separator the filesystem type. Mount
/// points are bytes (the kernel escapes only space, tab, newline and
/// backslash), so a name that is not UTF-8 is kept as it is. Malformed
/// lines are skipped. A mount point mounted twice keeps its last line,
/// the one that is visible.
pub fn parse_mountinfo(text: impl AsRef<[u8]>) -> Vec<Mount> {
    let mut out: Vec<Mount> = Vec::new();
    for line in text.as_ref().split(|b| *b == b'\n') {
        let Some(sep) = line.windows(3).position(|w| w == b" - ") else {
            continue;
        };
        let (head, tail) = (&line[..sep], &line[sep + 3..]);
        let Some(point) = head.split(|b| *b == b' ').nth(4) else {
            continue;
        };
        let Some(fstype) = tail
            .split(|b| *b == b' ')
            .next()
            .filter(|t| !t.is_empty())
            .and_then(|t| std::str::from_utf8(t).ok())
        else {
            continue;
        };
        let point = path_from_bytes(unescape(point));
        out.retain(|m| m.point != point);
        out.push(Mount {
            point,
            fstype: fstype.to_owned(),
        });
    }
    out
}

/// Filesystem types that hold no user files.
const PSEUDO: &[&str] = &[
    "autofs",
    "binfmt_misc",
    "bpf",
    "cgroup",
    "cgroup2",
    "configfs",
    "debugfs",
    "devpts",
    "devtmpfs",
    "efivarfs",
    "fusectl",
    "hugetlbfs",
    "mqueue",
    "nsfs",
    "proc",
    "pstore",
    "ramfs",
    "rpc_pipefs",
    "securityfs",
    "selinuxfs",
    "squashfs",
    "sysfs",
    "tracefs",
];

/// Folders whose mounts are system plumbing rather than places to visit.
const SYSTEM_PREFIXES: &[&str] = &[
    "/proc",
    "/sys",
    "/dev",
    "/run",
    "/snap",
    "/var/lib/docker",
    "/var/lib/containers",
    "/var/snap",
];

/// Whether `m` belongs in the drive menu: `/`, `/tmp` and real
/// filesystems outside the system folders (`/run/media` is kept: desktop
/// environments mount removable drives there).
pub fn is_user_mount(m: &Mount) -> bool {
    let p = &m.point;
    if p == Path::new("/") {
        return true;
    }
    if PSEUDO.contains(&m.fstype.as_str()) {
        return false;
    }
    if m.fstype == "tmpfs" {
        return p == Path::new("/tmp");
    }
    let removable = p.starts_with("/run/media");
    removable || !SYSTEM_PREFIXES.iter().any(|s| p.starts_with(s))
}

/// The menu entries for `mounts`, by mount point (so `/` comes first).
pub fn mount_drives(mounts: &[Mount]) -> Vec<Drive> {
    let mut kept: Vec<Mount> = mounts
        .iter()
        .filter(|m| is_user_mount(m))
        .cloned()
        .collect();
    if !kept.iter().any(|m| m.point == Path::new("/")) {
        kept.push(Mount {
            point: PathBuf::from("/"),
            fstype: String::new(),
        });
    }
    kept.sort_by(|a, b| a.point.cmp(&b.point));
    kept.iter().map(mount_drive).collect()
}

fn mount_drive(m: &Mount) -> Drive {
    Drive {
        path: m.point.clone(),
        label: m.point.display().to_string(),
        detail: m.fstype.clone(),
        hotkey: None,
    }
}

/// Drive letters set in a `GetLogicalDrives` bit mask (bit 0 is `A`).
pub fn mask_letters(mask: u32) -> Vec<char> {
    (0..26u8)
        .filter(|i| mask & (1 << i) != 0)
        .map(|i| char::from(b'A' + i))
        .collect()
}

/// What a `GetDriveTypeW` result means.
pub fn drive_type_name(kind: u32) -> &'static str {
    match kind {
        2 => "removable",
        3 => "fixed",
        4 => "network",
        5 => "CD/DVD",
        6 => "RAM disk",
        _ => "",
    }
}

/// The Windows menu entry for drive `letter` of type `kind`.
pub fn letter_drive(letter: char, kind: u32) -> Drive {
    Drive {
        path: PathBuf::from(format!("{letter}:\\")),
        label: format!("{letter}:"),
        detail: drive_type_name(kind).to_owned(),
        hotkey: Some(letter.to_ascii_lowercase()),
    }
}

#[cfg(windows)]
fn platform_drives() -> Vec<Drive> {
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
    // SAFETY: takes no arguments and only returns a bit mask.
    let mask = unsafe { GetLogicalDrives() };
    mask_letters(mask)
        .into_iter()
        .map(|letter| {
            let root: Vec<u16> = format!("{letter}:\\")
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            // SAFETY: `root` is a NUL-terminated UTF-16 string that lives
            // for the duration of the call; the call only reads it.
            let kind = unsafe { GetDriveTypeW(root.as_ptr()) };
            letter_drive(letter, kind)
        })
        .collect()
}

/// Whether `fstype` may block on a stat (network and FUSE filesystems).
pub fn may_hang(fstype: &str) -> bool {
    [
        "nfs",
        "cifs",
        "smb",
        "fuse",
        "9p",
        "ceph",
        "glusterfs",
        "davfs",
        "afs",
    ]
    .iter()
    .any(|p| fstype.starts_with(p))
}

#[cfg(target_os = "linux")]
fn platform_drives() -> Vec<Drive> {
    let mounts = match std::fs::read("/proc/self/mountinfo") {
        Ok(text) => parse_mountinfo(&text),
        Err(_) => Vec::new(),
    };
    // Files bind-mounted over files (a container's /etc/hosts) are no
    // place to go; network mounts are not asked, they may not answer.
    let mounts: Vec<Mount> = mounts
        .into_iter()
        .filter(|m| may_hang(&m.fstype) || m.point.is_dir())
        .collect();
    mount_drives(&mounts)
}

#[cfg(target_os = "macos")]
fn platform_drives() -> Vec<Drive> {
    let mut out = mount_drives(&[]);
    let Ok(dir) = std::fs::read_dir("/Volumes") else {
        return out;
    };
    let mut volumes: Vec<(String, PathBuf)> = dir
        .flatten()
        .filter(|e| !is_hidden_name(&e.file_name()))
        .filter_map(|e| {
            let path = e.path();
            // The startup volume appears as a link to `/`.
            let target = std::fs::canonicalize(&path).ok()?;
            (target != Path::new("/") && target.is_dir())
                .then(|| (e.file_name().to_string_lossy().into_owned(), path))
        })
        .collect();
    volumes.sort();
    out.extend(volumes.into_iter().map(|(name, path)| Drive {
        detail: path.display().to_string(),
        path,
        label: name,
        hotkey: None,
    }));
    out
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn platform_drives() -> Vec<Drive> {
    mount_drives(&[])
}

/// Whether a name starts with a dot.
#[cfg(target_os = "macos")]
fn is_hidden_name(name: &OsStr) -> bool {
    name.as_encoded_bytes().first() == Some(&b'.')
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
22 1 8:1 / / rw,relatime shared:1 - ext4 /dev/sda1 rw
23 22 0:5 / /proc rw,nosuid - proc proc rw
24 22 0:6 / /sys rw - sysfs sysfs rw
25 22 0:7 / /dev rw - devtmpfs udev rw
26 22 0:8 / /run rw - tmpfs tmpfs rw
27 22 0:9 / /tmp rw - tmpfs tmpfs rw
28 22 8:2 / /home rw - ext4 /dev/sda2 rw
29 22 0:30 / /snap/core/1 ro - squashfs /dev/loop0 ro
30 26 8:17 / /run/media/me/USB\\040STICK rw - vfat /dev/sdb1 rw
31 22 0:40 / /mnt/nas rw - nfs4 nas:/export rw
32 25 0:41 / /dev/shm rw - tmpfs tmpfs rw
33 22 0:42 / /mnt/nas rw - fuse.sshfs host: rw
garbage line
";

    #[test]
    fn mountinfo_parses_points_types_and_escapes() {
        let mounts = parse_mountinfo(SAMPLE);
        assert_eq!(mounts.len(), 11, "{mounts:?}");
        assert_eq!(mounts[0].point, Path::new("/"));
        assert_eq!(mounts[0].fstype, "ext4");
        assert!(
            mounts
                .iter()
                .any(|m| m.point == Path::new("/run/media/me/USB STICK"))
        );
        let nas: Vec<_> = mounts
            .iter()
            .filter(|m| m.point == Path::new("/mnt/nas"))
            .collect();
        assert_eq!(nas.len(), 1);
        assert_eq!(nas[0].fstype, "fuse.sshfs", "the later mount is visible");
    }

    #[test]
    fn menu_keeps_user_filesystems_only() {
        let drives = mount_drives(&parse_mountinfo(SAMPLE));
        let points: Vec<_> = drives.iter().map(|d| d.label.as_str()).collect();
        assert_eq!(
            points,
            ["/", "/home", "/mnt/nas", "/run/media/me/USB STICK", "/tmp"]
        );
    }

    #[test]
    fn root_is_always_listed() {
        let drives = mount_drives(&[]);
        assert_eq!(drives.len(), 1);
        assert_eq!(drives[0].path, Path::new("/"));
        let only_proc = parse_mountinfo("1 0 0:1 / /proc rw - proc proc rw\n");
        assert_eq!(mount_drives(&only_proc)[0].path, Path::new("/"));
    }

    #[test]
    fn unescape_leaves_lone_backslashes() {
        assert_eq!(unescape(b"a\\040b"), b"a b");
        assert_eq!(unescape(b"a\\0"), b"a\\0");
        assert_eq!(unescape(b"a\\9xy"), b"a\\9xy");
        assert_eq!(unescape(b"\\134"), b"\\");
        // Three octal digits above \377 are not a byte: kept as typed.
        assert_eq!(unescape(b"a\\777b"), b"a\\777b");
        assert_eq!(unescape(b"\\400"), b"\\400");
        assert_eq!(unescape(b"\\377"), [0xff]);
    }

    #[cfg(unix)]
    #[test]
    fn mount_points_that_are_not_utf8_keep_the_others() {
        use std::os::unix::ffi::OsStrExt;
        let text = b"36 1 8:1 / / rw - ext4 /dev/sda1 rw\n\
            40 36 8:17 / /run/media/me/Caf\xe9 rw - vfat /dev/sdb1 rw\n\
            41 36 8:33 / /data rw - ext4 /dev/sdc1 rw\n";
        let mounts = parse_mountinfo(&text[..]);
        assert_eq!(mounts.len(), 3);
        assert_eq!(
            mounts[1].point.as_os_str().as_bytes(),
            b"/run/media/me/Caf\xe9"
        );
        assert_eq!(mounts[2].point, Path::new("/data"));
    }

    #[test]
    fn network_filesystems_are_not_stat_ed() {
        assert!(may_hang("nfs4"));
        assert!(may_hang("fuse.sshfs"));
        assert!(may_hang("cifs"));
        assert!(!may_hang("ext4"));
        assert!(!may_hang("btrfs"));
    }

    #[test]
    fn windows_letters_and_types() {
        assert_eq!(mask_letters(0b1101), ['A', 'C', 'D']);
        assert_eq!(mask_letters(1 << 25), ['Z']);
        assert!(mask_letters(0).is_empty());
        let d = letter_drive('C', 3);
        assert_eq!(d.label, "C:");
        assert_eq!(d.detail, "fixed");
        assert_eq!(d.hotkey, Some('c'));
        assert_eq!(drive_type_name(4), "network");
        assert_eq!(drive_type_name(0), "");
    }

    #[test]
    fn hotkeys_and_containing_drive() {
        let mut drives = mount_drives(&parse_mountinfo(SAMPLE));
        drives.insert(0, letter_drive('C', 3));
        assign_hotkeys(&mut drives);
        let keys: Vec<_> = drives.iter().map(|d| d.hotkey).collect();
        assert_eq!(keys[0], Some('c'));
        assert_eq!(keys[1], Some('1'));
        assert_eq!(keys[2], Some('2'));
        let at = containing(&drives, Path::new("/home/me/src"));
        assert_eq!(drives[at.unwrap()].label, "/home");
        let at = containing(&drives, Path::new("/etc"));
        assert_eq!(drives[at.unwrap()].label, "/");
    }

    #[test]
    fn list_starts_with_home() {
        let drives = list(Some(Path::new("/home/me")));
        assert_eq!(drives[0].label, "Home");
        assert!(drives.len() >= 2);
        assert!(drives.iter().all(|d| d.hotkey.is_some()) || drives.len() > 10);
    }
}
