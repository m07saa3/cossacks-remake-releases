//! Общая подготовка случайной карты перед запуском хост-потока из меню и CLI.

use crate::GameDirRes;
use anyhow::{ensure, Context, Result};
use bevy::prelude::{info, warn};
use data::patterns::PatternDb;
use data::starting::{StartPointsDb, MASK_ROOT_DLC5, MASK_ROOT_LEGACY};
use data::terrainwater::TerrainWaterDb;
use std::{collections::BTreeMap, fs, path::Path};

pub(crate) fn prepare_match(game_dir: &GameDirRes) {
    crate::editor::ensure_specs(&game_dir.0);
    super::ensure_starting(&game_dir.0);
    let Some(game) = game_dir.0.as_deref() else {
        return;
    };
    let path = data::patterns::cache_path();
    if let Err(e) = ensure_patterns(&path, || spec_extractor::patternlib::read(game)) {
        warn!("партия: не удалось обновить {}: {e:#}", path.display());
    }
    let points = data::cache_path("startpoints.ron");
    let water = data::terrainwater::cache_path();
    if let Err(e) = ensure_masks(&points, &water, || extract_masks(game)) {
        warn!(
            "партия: не удалось обновить {} и {}: {e:#}",
            points.display(),
            water.display()
        );
    }
}

fn extract_masks(game: &Path) -> Result<(StartPointsDb, TerrainWaterDb)> {
    // Оба корня за один обход, как spec-extractor --startpoints.
    spec_extractor::tga::read(game, &[MASK_ROOT_DLC5, MASK_ROOT_LEGACY])
        .with_context(|| format!("извлечение масок из {}", game.display()))
}

fn validate_masks(points: &StartPointsDb, water: &TerrainWaterDb) -> Result<()> {
    // У формата нет версии. Хост выбирает точки из DLC5, а воду ищет
    // по ключу выбранной маски независимо от порядка записей в .bin.
    ensure!(
        points.masks.iter().any(|m| m.root == MASK_ROOT_DLC5),
        "нет стартовых масок {MASK_ROOT_DLC5}"
    );
    ensure!(
        points.masks.len() == water.masks.len(),
        "разное число масок точек и воды"
    );
    let mut by_key: BTreeMap<_, _> = water
        .masks
        .iter()
        .map(|m| ((&m.root, &m.terrain, &m.file), m))
        .collect();
    for m in &points.masks {
        let w = by_key
            .remove(&(&m.root, &m.terrain, &m.file))
            .with_context(|| format!("нет воды для {}/{}/{}", m.root, m.terrain, m.file))?;
        ensure!(
            (m.width, m.height) == (w.width, w.height)
                && !m.points.is_empty()
                && m.points.iter().all(|&[x, y]| x < m.width && y < m.height),
            "неверные размеры или точки {}",
            m.file
        );
        w.blue()?;
    }
    Ok(())
}

fn ensure_masks(
    points: &Path,
    water: &Path,
    extract: impl FnOnce() -> Result<(StartPointsDb, TerrainWaterDb)>,
) -> Result<()> {
    let old_points = StartPointsDb::load(points);
    let old_water = TerrainWaterDb::load(water);
    match (&old_points, &old_water) {
        (Ok(p), Ok(w)) => match validate_masks(p, w) {
            Ok(()) => return Ok(()),
            Err(e) => info!("партия: пересборка масок ({e:#})"),
        },
        (Err(e), _) | (_, Err(e)) => info!("партия: пересборка масок ({e:#})"),
    }
    let (p, w) = extract()?;
    validate_masks(&p, &w)?;
    let replace_points = !old_points.is_ok_and(|old| old.masks == p.masks);
    let replace_water = !old_water.is_ok_and(|old| old.masks == w.masks);

    let dir = points.parent().context("не указан каталог масок")?;
    fs::create_dir_all(dir)?;
    let tmp = dir.join(format!("masks.{}.tmp", std::process::id()));
    fs::create_dir(&tmp).with_context(|| format!("создание {}", tmp.display()))?;
    let new_points = tmp.join("startpoints.ron");
    let new_water = tmp.join("terrainwater.bin");
    let backup = tmp.join("previous.ron");
    let mut keep_backup = false;
    let result = (|| -> Result<()> {
        if replace_points {
            p.save(&new_points)?;
            ensure!(
                StartPointsDb::load(&new_points)?.masks == p.masks,
                "проверка записи точек"
            );
        }
        if replace_water {
            w.save(&new_water)?;
            ensure!(
                TerrainWaterDb::load(&new_water)?.masks == w.masks,
                "проверка записи воды"
            );
        }
        // Обе записи проверены. При сбое второго rename возвращаем первый
        // файл, сохраняя исходный RON байт в байт, даже если он не читался.
        let restore = replace_points && replace_water && points.try_exists()?;
        if restore {
            fs::copy(points, &backup).context("резервная копия точек")?;
        }
        if replace_points {
            fs::rename(&new_points, points).context("замена точек")?;
        }
        if replace_water {
            if let Err(e) = fs::rename(&new_water, water) {
                if restore {
                    keep_backup = true;
                    fs::rename(&backup, points).with_context(|| {
                        format!("сбой замены воды ({e}), копия точек в {}", backup.display())
                    })?;
                } else if replace_points {
                    fs::remove_file(points).context("откат создания точек")?;
                }
                return Err(e).context("замена воды");
            }
        }
        info!(
            "партия: {} масок точек и воды в {}",
            p.masks.len(),
            dir.display()
        );
        Ok(())
    })();
    let _ = fs::remove_file(new_points);
    let _ = fs::remove_file(new_water);
    if !keep_backup {
        let _ = fs::remove_file(backup);
    }
    let _ = fs::remove_dir(tmp);
    result
}

fn read_patterns(path: &Path) -> Result<PatternDb> {
    let db = PatternDb::load(path)?;
    ensure!(!db.stamps.is_empty(), "пустой каталог {}", path.display());
    Ok(db)
}

fn ensure_patterns(path: &Path, extract: impl FnOnce() -> Result<PatternDb>) -> Result<()> {
    match read_patterns(path) {
        Ok(_) => return Ok(()),
        Err(e) => info!("партия: пересборка штампов ({e:#})"),
    }
    let db = extract().context("извлечение штампов")?;
    let dir = path.parent().context("не указан каталог кэша")?;
    fs::create_dir_all(dir)?;
    // У каждого процесса свой соседний файл. Читающий хост видит либо прежний
    // каталог, либо полностью проверенный новый, в том числе при сбое записи.
    let tmp = dir.join(format!("patterns.{}.tmp", std::process::id()));
    fs::File::create_new(&tmp).with_context(|| format!("создание {}", tmp.display()))?;
    let result = (|| -> Result<()> {
        db.save(&tmp)?;
        ensure!(read_patterns(&tmp)? == db, "проверка записи штампов");
        fs::rename(&tmp, path).context("замена кэша штампов")
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result?;
    info!("партия: {} штампов в {}", db.stamps.len(), path.display());
    Ok(())
}

#[cfg(test)]
mod masks_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use data::patterns::{Stamp, CACHE_VERSION};

    fn with_cache(name: &str, test: impl FnOnce(&Path)) {
        let dir = std::env::temp_dir().join(format!("m4-s5-{}-{name}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("patterns.bin");
        test(&path);
        fs::remove_file(path).unwrap();
        // Остаток временного файла тоже должен уронить тест.
        fs::remove_dir(dir).unwrap();
    }

    fn sample() -> PatternDb {
        PatternDb {
            version: CACHE_VERSION,
            stamps: vec![Stamp::default()],
            ..Default::default()
        }
    }

    #[test]
    fn missing_stale_and_damaged_cache_are_rebuilt_once() {
        with_cache("rebuild", |path| {
            for state in ["missing", "stale", "damaged", "empty"] {
                match state {
                    "missing" => assert!(!path.exists()),
                    "stale" => PatternDb {
                        version: CACHE_VERSION - 1,
                        ..sample()
                    }
                    .save(path)
                    .unwrap(),
                    "damaged" => fs::write(path, [0]).unwrap(),
                    _ => PatternDb {
                        version: CACHE_VERSION,
                        ..Default::default()
                    }
                    .save(path)
                    .unwrap(),
                }
                ensure_patterns(path, || Ok(sample())).unwrap();
                assert_eq!(PatternDb::load(path).unwrap(), sample(), "{state}");
                ensure_patterns(path, || panic!("повторное извлечение")).unwrap();
            }
        });
    }

    #[test]
    fn failed_extraction_or_invalid_replacement_preserves_old_file() {
        with_cache("failure", |path| {
            let old = [0];
            fs::write(path, old).unwrap();
            assert!(ensure_patterns(path, || anyhow::bail!("нет источника")).is_err());
            assert_eq!(fs::read(path).unwrap(), old);
            assert!(ensure_patterns(path, || Ok(PatternDb::default())).is_err());
            assert_eq!(fs::read(path).unwrap(), old);
            let occupied = path.with_file_name(format!("patterns.{}.tmp", std::process::id()));
            fs::write(&occupied, [42]).unwrap();
            assert!(ensure_patterns(path, || Ok(sample())).is_err());
            assert_eq!(fs::read(path).unwrap(), old);
            assert_eq!(fs::read(&occupied).unwrap(), [42]);
            fs::remove_file(occupied).unwrap();
        });
    }

    #[test]
    #[ignore = "требуется локальная установка игры"]
    fn installed_patterns_round_trip() {
        let game = crate::config::resolve_game_dir().expect("папка установки");
        with_cache("installed", |path| {
            ensure_patterns(path, || spec_extractor::patternlib::read(&game)).unwrap();
            let db = read_patterns(path).unwrap();
            assert!(!db.groups.is_empty());
            ensure_patterns(path, || panic!("повторное извлечение")).unwrap();
            assert_eq!(PatternDb::load(path).unwrap(), db);
            println!("groups={} stamps={}", db.groups.len(), db.stamps.len());
        });
    }
}
