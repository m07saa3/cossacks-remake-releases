use std::fs;
use std::io::{self, ErrorKind::AlreadyExists};
use std::path::Path;

/// Следующая партия заменит текущую запись через rename, ссылка сохранит старую.
pub(super) fn archive_room_replay(path: &Path, seed: u64) -> io::Result<()> {
    if !path.try_exists()? {
        return Ok(());
    }
    for n in 1u64.. {
        let archive = path.with_file_name(format!("match-{seed}-{n}.replay"));
        match fs::hard_link(path, &archive) {
            Err(e) if e.kind() == AlreadyExists => continue,
            #[cfg(windows)]
            Err(_) => return copy_archive(path, seed, n, fs::File::open(path)?),
            result => return result,
        }
    }
    unreachable!()
}

// FAT/exFAT не поддерживают жёсткие ссылки. На остальных платформах
// без гарантии публикации без замены возвращаем ошибку hard_link.
#[cfg(any(windows, test))]
fn copy_archive(path: &Path, seed: u64, start: u64, mut src: impl io::Read) -> io::Result<()> {
    for n in start.. {
        let tmp = path.with_file_name(format!("match-{seed}-{n}.archive.tmp"));
        let mut file = match fs::File::create_new(&tmp) {
            Err(e) if e.kind() == AlreadyExists => continue,
            result => result?,
        };
        let result = io::copy(&mut src, &mut file).and_then(|_| file.sync_all());
        drop(file);
        let result = result.and_then(|_| {
            for i in n.. {
                let archive = path.with_file_name(format!("match-{seed}-{i}.replay"));
                match publish(&tmp, &archive) {
                    Err(e) if e.kind() == AlreadyExists => continue,
                    result => return result,
                }
            }
            unreachable!()
        });
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        return result;
    }
    unreachable!()
}

#[cfg(windows)]
pub(super) fn publish(tmp: &Path, archive: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileW(from: *const u16, to: *const u16) -> i32;
    }

    fn wide(path: &Path) -> io::Result<Vec<u16>> {
        let mut units: Vec<_> = path.as_os_str().encode_wide().collect();
        if units.contains(&0) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        units.push(0);
        Ok(units)
    }

    let from = wide(tmp)?;
    let to = wide(archive)?;
    // SAFETY: обе строки UTF-16 завершаются NUL и живут до возврата.
    // MoveFileW в одном каталоге переименовывает без замены занятого имени.
    if unsafe { MoveFileW(from.as_ptr(), to.as_ptr()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(all(test, not(windows)))]
fn publish(tmp: &Path, archive: &Path) -> io::Result<()> {
    fs::hard_link(tmp, archive)?;
    fs::remove_file(tmp)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    struct OnRead<F>(F);

    impl<F: FnMut() -> io::Result<usize>> Read for OnRead<F> {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            (self.0)()
        }
    }

    #[test]
    fn copy_failure_and_late_collision_preserve_replays() {
        let dir = std::env::temp_dir().join(format!("room-copy-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("match-7.replay");
        let first = dir.join("match-7-1.replay");
        let tmp = dir.join("match-7-1.archive.tmp");
        fs::write(&path, b"original").unwrap();
        let fail = OnRead(|| {
            assert!(!first.exists());
            assert_eq!(fs::read(&tmp).unwrap(), b"partial");
            Err(io::Error::other("read failed"))
        });
        assert!(copy_archive(&path, 7, 1, b"partial".as_slice().chain(fail)).is_err());
        assert!(!first.exists());
        assert!(!tmp.exists());
        let race = OnRead(|| {
            fs::File::create_new(&first).unwrap();
            fs::write(&first, b"occupied").unwrap();
            Ok(0)
        });
        copy_archive(&path, 7, 1, fs::File::open(&path).unwrap().chain(race)).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"original");
        assert_eq!(fs::read(first).unwrap(), b"occupied");
        assert_eq!(fs::read(dir.join("match-7-2.replay")).unwrap(), b"original");
        assert!(!tmp.exists());
        fs::remove_dir_all(dir).unwrap();
    }
}
