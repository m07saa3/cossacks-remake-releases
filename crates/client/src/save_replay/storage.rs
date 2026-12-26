//! Место и имя выбираются только локально. Хост сообщает лишь байты.
use std::{
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};

pub(crate) fn directory() -> PathBuf {
    crate::settings::settings_path().with_file_name("replays")
}

pub(super) fn filename(input: &str) -> Result<String, String> {
    let stem = match input.rsplit_once('.') {
        Some((s, ext)) if ext.eq_ignore_ascii_case("replay") => s,
        _ => input,
    };
    if stem.trim().is_empty() {
        return Err("Введите имя повтора".into());
    }
    if stem.trim() != stem
        || stem.ends_with('.')
        || stem.starts_with('.')
        || stem
            .chars()
            .any(|c| c.is_control() || r#"<>:"/\|?*"#.contains(c))
    {
        return Err("Укажите только имя, без пути и специальных символов".into());
    }
    let device = stem
        .split('.')
        .next()
        .unwrap()
        .trim_end()
        .to_ascii_uppercase();
    if matches!(
        device.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || device
        .strip_prefix("COM")
        .or_else(|| device.strip_prefix("LPT"))
        .is_some_and(|n| n.chars().count() == 1 && "0123456789¹²³".contains(n))
    {
        return Err("Это имя зарезервировано системой".into());
    }
    let name = format!("{stem}.replay");
    if name.encode_utf16().count() > 255 {
        return Err("Слишком длинное имя файла".into());
    }
    Ok(name)
}

pub(crate) fn check_directory(dir: &Path) -> io::Result<()> {
    let meta = dir.symlink_metadata()?;
    #[cfg(windows)]
    let link = {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0 // FILE_ATTRIBUTE_REPARSE_POINT, включая junction
    };
    #[cfg(not(windows))]
    let link = meta.is_symlink();
    if !meta.is_dir() || link {
        return Err(io::Error::other("Нужен обычный каталог для повторов"));
    }
    Ok(())
}

pub(crate) struct Entry {
    pub path: PathBuf,
    pub stem: String,
    pub modified: SystemTime,
}

pub(crate) fn list(dir: &Path) -> io::Result<Vec<Entry>> {
    match check_directory(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        result => result?,
    }
    let mut entries = Vec::new();
    for item in fs::read_dir(dir)? {
        let item = item?;
        let path = item.path();
        if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("replay"))
            && item.file_type()?.is_file()
        {
            entries.push(Entry {
                stem: path.file_stem().unwrap().to_string_lossy().into_owned(),
                modified: item.metadata()?.modified()?,
                path,
            });
        }
    }
    entries.sort_by_key(|e| std::cmp::Reverse(e.modified));
    Ok(entries)
}

pub(super) const CONFLICT: &str = "Такой повтор уже есть. Укажите другое имя";

pub(super) fn save(dir: &Path, input: &str, bytes: &[u8]) -> Result<(), String> {
    let name = filename(input)?;
    let replay = sim::Replay::decode(bytes).map_err(|_| "Не удалось прочитать повтор хоста")?;
    // decode допускает остаток после последнего поля. Хост пишет канонический bincode.
    if replay.encode().map_err(|_| "Ошибка проверки повтора")? != bytes {
        return Err("Некорректное содержимое повтора".into());
    }
    publish(dir, &name, bytes).map_err(|e| {
        if e.kind() == io::ErrorKind::AlreadyExists {
            CONFLICT.into()
        } else {
            format!("Ошибка записи: {e}")
        }
    })
}

fn publish(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    publish_with_link(dir, name, bytes, |from, to| fs::hard_link(from, to))
}

fn publish_with_link(
    dir: &Path,
    name: &str,
    bytes: &[u8],
    link: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    check_directory(dir)?;
    // Только своя новая времянка. hard_link публикует готовый файл атомарно
    // и откажет даже при появлении одноимённого файла в процессе загрузки.
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temp = dir.join(format!(".{}-{stamp}.tmp", std::process::id()));
    let mut file = File::create_new(&temp)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    let cleanup = || {
        if let Err(e) = fs::remove_file(&temp) {
            bevy::log::warn!("Не удалось убрать временный файл повтора: {e}");
        }
    };
    written.inspect_err(|_| cleanup())?;
    let target = dir.join(name);
    let result = link(&temp, &target);
    // На FAT/exFAT публикуем тем же способом, что и архив хоста.
    // После переноса имя temp уже свободно и может быть занято заново.
    #[cfg(windows)]
    if result
        .as_ref()
        .is_err_and(|e| e.kind() != io::ErrorKind::AlreadyExists)
    {
        return server::saves::publish_new(&temp, &target).inspect_err(|_| cleanup());
    }
    cleanup();
    result
}

#[cfg(all(test, windows))]
#[test]
fn export_without_hard_links_preserves_a_late_collision() {
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("replay-no-link-{}-{stamp}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let name = "Один.replay";
    let path = dir.join(name);
    publish_with_link(&dir, name, b"complete", |temp, dest| {
        assert_eq!(fs::read(temp).unwrap(), b"complete");
        assert!(!dest.exists());
        Err(io::ErrorKind::Unsupported.into())
    })
    .unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"complete");
    fs::remove_file(&path).unwrap();
    let error = publish_with_link(&dir, name, b"second", |_, dest| {
        fs::write(dest, b"occupied").unwrap();
        Err(io::ErrorKind::Unsupported.into())
    })
    .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read(&path).unwrap(), b"occupied");
    fs::remove_file(path).unwrap();
    fs::remove_dir(dir).unwrap();
}
