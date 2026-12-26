//! Конфиг клиента: путь к Steam-копии Cossacks 3.
//!
//! Формат — RON, файл `%APPDATA%\cossacks-remake\config.ron` (нет APPDATA —
//! `cossacks-remake-config.ron` в рабочей папке). Пишется только с экрана
//! первого запуска; порядок поиска папки игры на старте:
//! конфиг → `COSSACKS3_DIR`/стандартные пути (importer::find_game_dir).

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Default, Debug, Clone)]
pub struct Config {
    /// Папка Cossacks 3 (валидировалась на момент записи).
    pub game_dir: Option<String>,
}

pub fn config_path() -> PathBuf {
    match std::env::var_os("APPDATA") {
        Some(base) => Path::new(&base).join("cossacks-remake").join("config.ron"),
        None => PathBuf::from("cossacks-remake-config.ron"),
    }
}

pub fn load() -> Config {
    match std::fs::read_to_string(config_path()) {
        Ok(s) => ron::from_str(&s).unwrap_or_default(),
        Err(_) => Config::default(),
    }
}

pub fn save(cfg: &Config) -> anyhow::Result<()> {
    save_at(&config_path(), cfg)
}

fn save_at(path: &Path, cfg: &Config) -> anyhow::Result<()> {
    let s = ron::ser::to_string_pretty(cfg, ron::ser::PrettyConfig::default())?;
    server::saves::write_atomic(path, s.as_bytes())
}

/// Папка игры на старте: конфиг (если всё ещё валиден) → env/дефолты
/// importer'а. None — нужен экран первого запуска (или диски-фолбэки).
pub fn resolve_game_dir() -> Option<PathBuf> {
    if let Some(dir) = load().game_dir.as_deref() {
        if let Ok(p) = importer::find_game_dir(Some(Path::new(dir))) {
            return Some(p);
        }
    }
    importer::find_game_dir(None).ok()
}

#[test]
fn config_survives_failed_replacement_and_can_be_saved_again() {
    use std::fs;
    use std::time::SystemTime;
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("client-config-{}-{stamp}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let dir = root.join("profile");
    let path = dir.join("config.ron");
    let obstacle = dir.join("config.ron.tmp");
    let mut cfg = Config {
        game_dir: Some("путь 1".into()),
    };
    save_at(&path, &cfg).unwrap();
    let before = fs::read(&path).unwrap();
    fs::create_dir(&obstacle).unwrap();
    cfg.game_dir = Some("путь 2".into());
    assert!(save_at(&path, &cfg).is_err());
    assert_eq!(fs::read(&path).unwrap(), before);
    fs::remove_dir(&obstacle).unwrap();
    save_at(&path, &cfg).unwrap();
    let saved: Config = ron::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(saved.game_dir, cfg.game_dir);
    fs::remove_file(path).unwrap();
    fs::remove_dir(dir).unwrap();
    fs::remove_dir(root).unwrap();
}
