use super::*;
use data::starting::MaskPoints;
use data::terrainwater::WaterMask;

fn with_masks(name: &str, test: impl FnOnce(&Path, &Path)) {
    let dir = std::env::temp_dir().join(format!("m4-d1a-{}-{name}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let points = dir.join("startpoints.ron");
    let water = dir.join("terrainwater.bin");
    test(&points, &water);
    for path in [points, water] {
        if path.exists() {
            fs::remove_file(path).unwrap();
        }
    }
    fs::remove_dir(dir).unwrap(); // В том числе проверка уборки временных файлов.
}

fn sample() -> Result<(StartPointsDb, TerrainWaterDb)> {
    let m = MaskPoints {
        root: MASK_ROOT_DLC5.into(),
        terrain: "islands".into(),
        file: "2pl_test.tga".into(),
        players: 2,
        width: 3,
        height: 1,
        points: vec![[0, 0], [2, 0]],
    };
    let w = WaterMask::pack(&m.root, &m.terrain, &m.file, 3, 1, &[0, 255, 0], 0)?;
    Ok((
        StartPointsDb { masks: vec![m] },
        TerrainWaterDb { masks: vec![w] },
    ))
}

#[test]
fn rebuild_missing_stale_and_broken_masks() {
    with_masks("rebuild", |points, water| {
        ensure_masks(points, water, sample).unwrap();
        let (p, w) = sample().unwrap();
        for state in [
            "no_points",
            "no_water",
            "empty",
            "legacy",
            "key",
            "size",
            "blue",
            "broken",
        ] {
            let mut old_p = p.clone();
            let mut old_w = w.clone();
            match state {
                "no_points" => fs::remove_file(points).unwrap(),
                "no_water" => fs::remove_file(water).unwrap(),
                "broken" => fs::write(water, [255]).unwrap(),
                _ => {
                    match state {
                        "empty" => old_w.masks.clear(),
                        "legacy" => {
                            old_p.masks[0].root = MASK_ROOT_LEGACY.into();
                            old_w.masks[0].root = MASK_ROOT_LEGACY.into();
                        }
                        "key" => old_w.masks[0].file = "2pl_old.tga".into(),
                        "size" => old_p.masks[0].width += 1,
                        _ => old_w.masks[0].blue_zstd.clear(),
                    }
                    old_p.save(points).unwrap();
                    old_w.save(water).unwrap();
                }
            }
            ensure_masks(points, water, sample).unwrap();
            assert_eq!(
                StartPointsDb::load(points).unwrap().masks,
                p.masks,
                "{state}"
            );
            assert_eq!(
                TerrainWaterDb::load(water).unwrap().masks,
                w.masks,
                "{state}"
            );
            ensure_masks(points, water, || panic!("повторное извлечение")).unwrap();
        }
    });
}

#[test]
fn missing_water_keeps_valid_points_untouched() {
    with_masks("partial", |points, water| {
        sample().unwrap().0.save(points).unwrap();
        let original = format!("{}\n", fs::read_to_string(points).unwrap());
        fs::write(points, &original).unwrap();
        ensure_masks(points, water, sample).unwrap();
        assert_eq!(fs::read_to_string(points).unwrap(), original);
        assert_eq!(
            TerrainWaterDb::load(water).unwrap().masks,
            sample().unwrap().1.masks
        );
    });
}

#[test]
fn mask_failures_leave_old_files_in_place() {
    with_masks("failure", |points, water| {
        fs::write(points, [42]).unwrap();
        fs::write(water, [43]).unwrap();
        assert!(ensure_masks(points, water, || anyhow::bail!("ошибка чтения")).is_err());
        assert!(ensure_masks(points, water, || Ok(Default::default())).is_err());
        assert_eq!(fs::read(points).unwrap(), [42]);
        assert_eq!(fs::read(water).unwrap(), [43]);
        // Публикация второго файла невозможна, первый должен откатиться.
        fs::remove_file(water).unwrap();
        fs::create_dir(water).unwrap();
        assert!(ensure_masks(points, water, sample).is_err());
        assert_eq!(fs::read(points).unwrap(), [42]);
        fs::remove_file(points).unwrap();
        assert!(ensure_masks(points, water, sample).is_err());
        assert!(!points.exists());
        fs::remove_dir(water).unwrap();
    });
}

#[test]
#[ignore = "требуется локальная установка игры"]
fn installed_island_masks() {
    let game = crate::config::resolve_game_dir().expect("папка установки");
    with_masks("installed", |points, water| {
        assert!(!points.starts_with(env!("CARGO_MANIFEST_DIR")));
        let start = std::time::Instant::now();
        ensure_masks(points, water, || extract_masks(&game)).unwrap();
        let cold = start.elapsed();
        let start = std::time::Instant::now();
        ensure_masks(points, water, || panic!("повторное извлечение")).unwrap();
        let warm = start.elapsed();
        let p = StartPointsDb::load(points).unwrap();
        let w = TerrainWaterDb::load(water).unwrap();
        let m = p.pick(data::terrainwater::terrain_folder(3), 2, 0).unwrap();
        assert_eq!(m.terrain, "islands");
        assert!(m.points.len() >= 2);
        let island = w.find(&m.root, &m.terrain, &m.file).unwrap();
        let blue = island.blue().unwrap();
        let wet = blue.iter().filter(|&&b| b > 0).count();
        assert_eq!(wet, island.wet_pixels as usize);
        assert!(wet > 0 && wet < blue.len());
        println!(
            "{} cold={cold:?} warm={warm:?} masks={}/{} file={} points={} wet={wet}/{}",
            points.display(),
            p.masks.len(),
            w.masks.len(),
            m.file,
            m.points.len(),
            blue.len()
        );
    });
}
