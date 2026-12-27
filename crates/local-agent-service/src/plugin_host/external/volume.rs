//! A macOS mount's device number can change across ordinary restarts.
//! Keep the inode check and pin the volume and creation time of the open file.
use std::fs::File;

#[cfg(target_os = "macos")]
pub(super) fn identity(file: &File) -> Option<String> {
    use std::os::fd::AsRawFd;
    let mut attrs = libc::attrlist {
        bitmapcount: libc::ATTR_BIT_MAP_COUNT,
        reserved: 0,
        commonattr: 0,
        volattr: libc::ATTR_VOL_INFO | libc::ATTR_VOL_UUID,
        dirattr: 0,
        fileattr: 0,
        forkattr: 0,
    };
    // fgetattrlist returns a native 32-bit length followed by the 16-byte UUID.
    let mut buf = [0_u8; 20];
    // SAFETY: both buffers live through the call, and the descriptor is borrowed.
    let ok = unsafe {
        libc::fgetattrlist(
            file.as_raw_fd(),
            (&raw mut attrs).cast(),
            buf.as_mut_ptr().cast(),
            buf.len(),
            0,
        )
    };
    if ok != 0 || u32::from_ne_bytes(buf[..4].try_into().ok()?) != buf.len() as u32 {
        return None;
    }
    let volume = uuid::Uuid::from_slice(&buf[4..]).ok()?;
    let born = file
        .metadata()
        .ok()?
        .created()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    (!volume.is_nil()).then(|| format!("{volume}:{}", born.as_nanos()))
}

#[cfg(not(target_os = "macos"))]
pub(super) fn identity(_: &File) -> Option<String> {
    None
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn mounted_directory_has_a_stable_identity() {
    let dir = tempfile::tempdir().unwrap();
    let open = || File::open(dir.path()).unwrap();
    let before = identity(&open()).unwrap();
    std::fs::write(dir.path().join("example"), "note").unwrap();
    assert_eq!(identity(&open()).unwrap(), before);
}
