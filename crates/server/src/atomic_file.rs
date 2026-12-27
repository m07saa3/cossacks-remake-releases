//! Подготовка сейва или повтора в том же каталоге, что и конечный файл.
use anyhow::Context;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub(super) struct Pending {
    target: PathBuf,
    temp: Option<PathBuf>,
}

impl Pending {
    pub(super) fn write(target: &Path, bytes: &[u8]) -> anyhow::Result<Self> {
        Self::prepare(target, |file| file.write_all(bytes))
    }

    fn reserve(target: &Path) -> anyhow::Result<(PathBuf, File)> {
        let mut name = target.as_os_str().to_owned();
        name.push(".tmp");
        let base = PathBuf::from(name);
        let mut temp = base.clone();
        let mut index = 0u64;
        let file = loop {
            match File::create_new(&temp) {
                Ok(file) => break file,
                // Незаконченная или параллельная запись принадлежит другому
                // писателю. Никогда не открываем её с усечением.
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists && !temp.is_dir() => {
                    index += 1;
                    temp = base.with_extension(format!("{index}.tmp"));
                }
                Err(e) => return Err(e).with_context(|| format!("создание {}", temp.display())),
            }
        };
        Ok((temp, file))
    }

    /// Отложить старейший файл до завершения ротации. В отличие от
    /// незаконченной записи его нельзя удалять в Drop при ошибке отката.
    pub(super) fn park(target: &Path) -> anyhow::Result<PathBuf> {
        let (temp, file) = Self::reserve(target)?;
        drop(file);
        if let Err(e) = fs::rename(target, &temp) {
            let _ = fs::remove_file(&temp);
            return Err(e).with_context(|| format!("резерв {}", target.display()));
        }
        Ok(temp)
    }

    pub(super) fn prepare(
        target: &Path,
        write: impl FnOnce(&mut File) -> io::Result<()>,
    ) -> anyhow::Result<Self> {
        let (temp, mut file) = Self::reserve(target)?;
        let pending = Self {
            target: target.to_owned(),
            temp: Some(temp.clone()),
        };
        let result = write(&mut file).and_then(|_| file.sync_all());
        drop(file);
        result.with_context(|| format!("запись {}", temp.display()))?;
        Ok(pending)
    }

    pub(super) fn publish(mut self) -> anyhow::Result<()> {
        fs::rename(self.temp.as_ref().unwrap(), &self.target)
            .with_context(|| format!("rename в {}", self.target.display()))?;
        self.temp = None;
        Ok(())
    }

    /// Первая публикация партии. Занятое имя пропускаем, даже если его
    /// успели занять между записью временного файла и этой операцией.
    pub(super) fn publish_replay(mut self, seed: u64) -> anyhow::Result<PathBuf> {
        let temp = self.temp.as_ref().unwrap();
        for index in 0u64.. {
            let path = if index == 0 {
                self.target.clone()
            } else {
                self.target
                    .with_file_name(format!("match-{seed}-{index}.replay"))
            };
            #[cfg(windows)]
            let result = crate::room_archive::publish(temp, &path);
            #[cfg(not(windows))]
            let result = fs::hard_link(temp, &path);
            match result {
                Ok(()) => {
                    #[cfg(windows)]
                    {
                        self.temp = None;
                    }
                    return Ok(path);
                }
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(err) => {
                    return Err(err).with_context(|| format!("публикация {}", path.display()))
                }
            }
        }
        unreachable!()
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        if let Some(temp) = &self.temp {
            let _ = fs::remove_file(temp);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_write_preserves_playable_checkpoint_and_allows_retry() {
        let dir = std::env::temp_dir().join(format!("checkpoint-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("match-77.replay");
        let old = sim::scenario::march(4, 10, 77);
        let new = sim::scenario::march(4, 20, 77);
        let bytes = new.encode().unwrap();
        fs::write(&path, old.encode().unwrap()).unwrap();
        let failed = Pending::prepare(&path, |file| {
            file.write_all(&bytes[..bytes.len() / 2])?;
            Err(io::Error::other("interrupted"))
        });
        assert!(failed.is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        let replay = || sim::Replay::decode(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(replay().final_hash(), old.final_hash());
        Pending::write(&path, &bytes).unwrap().publish().unwrap();
        assert_eq!(replay().final_hash(), new.final_hash());
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
