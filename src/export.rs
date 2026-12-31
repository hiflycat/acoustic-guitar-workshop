use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

use anyhow::{Result, ensure};

pub fn clean_title(title: &str) -> String {
    let name: String = title
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '/' | '\\' | ':'))
        .collect();
    let name = name.trim_matches(['.', ' ']);
    let name = name[..name.floor_char_boundary(135)]
        .trim()
        .trim_matches(['.', ' ']);
    if name.is_empty() {
        "Acoustic Guitar".into()
    } else {
        name.into()
    }
}

#[cfg(target_os = "macos")]
fn move_new(from: &Path, to: &Path) -> io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let src = CString::new(from.as_os_str().as_bytes())?;
    let dst = CString::new(to.as_os_str().as_bytes())?;
    // SAFETY: both paths are NUL-terminated and live for the duration of the call.
    // RENAME_EXCL also protects existing empty directories in concurrent exports.
    if unsafe { libc::renamex_np(src.as_ptr(), dst.as_ptr(), libc::RENAME_EXCL) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(not(target_os = "macos"))]
fn move_new(from: &Path, to: &Path) -> io::Result<()> {
    if to.symlink_metadata().is_ok() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    fs::rename(from, to)
}

/// Stage on the destination volume. All files become visible in one rename.
pub fn publish(
    target: &Path,
    name: &str,
    cancel: &AtomicBool,
    write: impl FnOnce(&Path) -> Result<()>,
) -> Result<PathBuf> {
    ensure!(
        Path::new(name).file_name() == Some(name.as_ref()),
        "无效的成品目录名。"
    );
    fs::create_dir_all(target)?;
    let target = target.canonicalize()?;
    let stage = tempfile::Builder::new()
        .prefix(".workshop-")
        .tempdir_in(&target)?;
    write(stage.path())?;
    let mut index = 1;
    loop {
        ensure!(!cancel.load(Ordering::Relaxed), "已停止");
        let folder = if index == 1 {
            target.join(name)
        } else {
            target.join(format!("{name} ({index})"))
        };
        match move_new(stage.path(), &folder) {
            Ok(()) => {
                let _ = stage.keep();
                return Ok(folder);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => index += 1,
            Err(e) => return Err(e.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_component_at_unicode_boundary() {
        assert_eq!(clean_title("../:..\\"), "Acoustic Guitar");
        assert!(clean_title(&"四😊".repeat(150)).len() <= 135);
        assert_eq!(clean_title(" .. \n.. "), "Acoustic Guitar");
    }

    #[test]
    fn existing_file_and_directory_survive_concurrent_exports() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir(root.join("test")).unwrap();
        fs::write(root.join("test (2)"), "original").unwrap();
        std::thread::scope(|scope| {
            for i in 0..4 {
                scope.spawn(move || {
                    let result = publish(root, "test", &AtomicBool::new(false), |dir| {
                        fs::write(dir.join("value"), i.to_string())?;
                        Ok(())
                    })
                    .unwrap();
                    assert_eq!(
                        fs::read_to_string(result.join("value")).unwrap(),
                        i.to_string()
                    );
                });
            }
        });
        assert_eq!(fs::read_dir(root).unwrap().count(), 6);
        assert_eq!(fs::read_dir(root.join("test")).unwrap().count(), 0);
        assert_eq!(
            fs::read_to_string(root.join("test (2)")).unwrap(),
            "original"
        );
    }

    #[test]
    fn errors_and_stops_discard_only_the_staging_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let cancel = AtomicBool::new(false);
        for stop in [false, true] {
            let result = publish(tmp.path(), "test", &cancel, |dir| {
                fs::write(dir.join("file"), b"incomplete")?;
                ensure!(stop, "simulated failure");
                cancel.store(true, Ordering::Relaxed);
                Ok(())
            });
            assert!(result.is_err());
            assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 0);
        }
    }
}
