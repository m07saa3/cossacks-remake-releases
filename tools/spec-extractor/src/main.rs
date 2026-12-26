//! CLI экстрактора спецификаций юнитов (веха M0).
//!
//! `spec-extractor [--game <папка игры>] [--out <файл RON>]`
//! Дефолты: игра из Steam-библиотеки, выход `extracted/units.ron`.

use anyhow::{bail, Context};
use std::path::PathBuf;

const DEFAULT_GAME: &str = r"D:\SteamLibrary\steamapps\common\Cossacks 3";
const DEFAULT_OUT: &str = "extracted/units.ron";
const DEFAULT_OUT_BUILDINGS: &str = "extracted/buildings.ron";
const DEFAULT_OUT_STARTING: &str = "extracted/starting.ron";
/// Стартовые точки — производное от АССЕТА (TGA-маски), поэтому в кэш
/// ассетов, а не в `extracted/` (там разбор скриптов и конфигов игры).
/// См. `docs/spec/start-layout.md` §3.2.
const DEFAULT_OUT_STARTPOINTS: &str = "asset-cache/startpoints.ron";
const DEFAULT_OUT_FORMATIONS: &str = "extracted/formations.ron";
/// Сгенерированная таблица строёв — единственный выход экстрактора, который
/// КОММИТИТСЯ: `extracted/` в git не идёт, а ядру маски нужны без Steam-копии
/// (см. `crates/data/src/formation.rs`).
const DEFAULT_OUT_FORMATIONS_RS: &str = "crates/data/src/formation_table.rs";
/// Дерево апгрейдов всех наций — второй КОММИТЯЩИЙСЯ выход экстрактора
/// (разбор — `tools/spec-extractor/src/upgrades.rs`): `extracted/` в git не
/// идёт, а ядру дерево нужно без Steam-копии.
const DEFAULT_OUT_UPGRADES: &str = "crates/data/src/upgrades.txt";
/// Штампы лесов и камней — производное от АССЕТА (`pattern.lib`, `*.pattern`),
/// поэтому в кэш ассетов (`docs/spec/wood-stone-gathering.md` §3.11).
const DEFAULT_OUT_PATTERNS: &str = data::patterns::CACHE_PATH;
/// Папки масок в `data/gen`. DLC5 — рабочая при `gRecordGeneratorVersion >= 91`
/// (dogenerate.inc:1547-1561), базовая оставлена для старых записей.
const MASK_ROOTS: [&str; 2] = ["terrainmasks.dlc5", "terrainmasks"];

/// Что извлекаем.
#[derive(Clone, Copy, PartialEq, Eq)]
enum What {
    Units,
    Buildings,
    Starting,
    StartPoints,
    Formations,
    FormationsRust,
    Patterns,
    Upgrades,
}

fn main() -> anyhow::Result<()> {
    let mut game = PathBuf::from(DEFAULT_GAME);
    let mut out: Option<PathBuf> = None;
    let mut what = What::Units;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--game" => game = PathBuf::from(args.next().context("--game: нет значения")?),
            "--out" => out = Some(PathBuf::from(args.next().context("--out: нет значения")?)),
            "--buildings" => what = What::Buildings,
            "--starting" => what = What::Starting,
            "--startpoints" => what = What::StartPoints,
            "--formations" => what = What::Formations,
            "--formations-rs" => what = What::FormationsRust,
            "--patterns" => what = What::Patterns,
            "--upgrades" => what = What::Upgrades,
            "--help" | "-h" => {
                println!("spec-extractor [--game <папка игры>] [--buildings|--starting|--startpoints|--formations|--formations-rs] [--out <файл>]");
                println!("  --game        папка Cossacks 3 (дефолт: {DEFAULT_GAME})");
                println!("  --buildings   извлекать здания (дефолт: {DEFAULT_OUT_BUILDINGS})");
                println!(
                    "  --starting    наборы стартовой расстановки (дефолт: {DEFAULT_OUT_STARTING})"
                );
                println!("  --startpoints стартовые точки из TGA-масок (дефолт: {DEFAULT_OUT_STARTPOINTS})");
                println!(
                    "  --formations  строи из formations.cfg (дефолт: {DEFAULT_OUT_FORMATIONS})"
                );
                println!("  --formations-rs таблица строёв для crates/data (дефолт: {DEFAULT_OUT_FORMATIONS_RS})");
                println!("  --patterns    штампы лесов и камней из pattern.lib (дефолт: {DEFAULT_OUT_PATTERNS})");
                println!("  --out         куда писать (дефолт: {DEFAULT_OUT})");
                return Ok(());
            }
            other => bail!("неизвестный аргумент: {other}"),
        }
    }
    let out = out.unwrap_or_else(|| {
        PathBuf::from(match what {
            What::Units => DEFAULT_OUT,
            What::Buildings => DEFAULT_OUT_BUILDINGS,
            What::Starting => DEFAULT_OUT_STARTING,
            What::StartPoints => DEFAULT_OUT_STARTPOINTS,
            What::Formations => DEFAULT_OUT_FORMATIONS,
            What::FormationsRust => DEFAULT_OUT_FORMATIONS_RS,
            What::Patterns => DEFAULT_OUT_PATTERNS,
            What::Upgrades => DEFAULT_OUT_UPGRADES,
        })
    });
    let buildings = what == What::Buildings;
    if let Some(dir) = out.parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir)
                .with_context(|| format!("создание каталога {}", dir.display()))?;
        }
    }

    if what == What::Starting {
        let db = spec_extractor::starting::read(&game);
        if db.settings.is_empty() {
            bail!(
                "startingsettings.cfg не прочитан из {} — наборов нет",
                game.display()
            );
        }
        db.save(&out)?;
        let with_masks = db
            .settings
            .iter()
            .filter(|s| s.countries.iter().any(|g| !g.mask.is_empty()))
            .count();
        println!(
            "spec-extractor: извлечено {} записей наборов -> {} (с масками: {with_masks})",
            db.settings.len(),
            out.display(),
        );
        return Ok(());
    }

    if what == What::Formations || what == What::FormationsRust {
        let db = spec_extractor::formations::read(&game);
        if db.formations.is_empty() {
            bail!(
                "formations.cfg не прочитан из {} — строёв нет",
                game.display()
            );
        }
        let units: u32 = db.formations.iter().map(|f| f.count_units()).sum();
        if what == What::FormationsRust {
            std::fs::write(&out, spec_extractor::formations::emit_rust(&db))
                .with_context(|| format!("запись таблицы {}", out.display()))?;
            println!(
                "spec-extractor: {} строёв -> {} (не забыть cargo fmt)",
                db.formations.len(),
                out.display(),
            );
        } else {
            db.save(&out)?;
            println!(
                "spec-extractor: {} строёв -> {} (всего мест: {units})",
                db.formations.len(),
                out.display(),
            );
        }
        return Ok(());
    }

    if what == What::Upgrades {
        let all = spec_extractor::upgrades::read_all(&game)?;
        let text = spec_extractor::upgrades::emit(&all);
        std::fs::write(&out, &text).with_context(|| format!("запись таблицы {}", out.display()))?;
        let recs: usize = all.iter().map(|n| n.upgrades.len().saturating_sub(1)).sum();
        let links: usize = all.iter().map(|n| n.links.len()).sum();
        let unresolved: usize = all.iter().map(|n| n.unresolved).sum();
        println!(
            "spec-extractor: апгрейдов {recs}, связей {links} -> {} ({} КБ, неразрешённых {unresolved})",
            out.display(),
            text.len() / 1024,
        );
        for n in &all {
            println!(
                "  {:<4} записей {:>4}, связей {:>4}, приватных {:>3}",
                n.csid,
                n.upgrades.len().saturating_sub(1),
                n.links.len(),
                n.private.len()
            );
        }
        return Ok(());
    }

    if what == What::Patterns {
        let db = spec_extractor::patternlib::read(&game)?;
        db.save(&out)?;
        let trees: usize = db.stamps.iter().map(|s| s.trees()).sum();
        let stones: usize = db.stamps.iter().map(|s| s.stones()).sum();
        let decor: usize = db.stamps.iter().map(|s| s.decor()).sum();
        let masked = db.stamps.iter().filter(|s| !s.mask.is_empty()).count();
        println!(
            "spec-extractor: {} групп, {} штампов -> {} (деревьев {trees}, камней {stones}, \
             декора {decor}, с маской занятости {masked})",
            db.groups.len(),
            db.stamps.len(),
            out.display(),
        );
        for g in &db.groups {
            let stamps: Vec<_> = g.entries.iter().filter_map(|e| db.stamp(e.stamp)).collect();
            let n: usize = stamps.iter().map(|s| s.objects.len()).sum();
            let range = |f: fn(&data::patterns::Stamp) -> usize| {
                let lo = stamps.iter().map(|s| f(s)).min().unwrap_or(0);
                let hi = stamps.iter().map(|s| f(s)).max().unwrap_or(0);
                format!("{lo}..{hi}")
            };
            println!(
                "  {:<24} штампов {:>2}, объектов {n:>4} (дерево {:>7}, камень {:>6}, декор {:>7})",
                g.name,
                g.entries.len(),
                range(|s| s.trees()),
                range(|s| s.stones()),
                range(|s| s.decor()),
            );
        }
        // Сводка рельефа: замер `docs/spec/terrain-relief.md` §3.5 проверяется
        // этой строкой глазами — тайлы, занятые печёной коллизией, и диапазон
        // СЫРОГО поля высот (до `HeightFieldScale`).
        let unit = (1i64 << data::patterns::HEIGHT_FRAC_BITS) as f64;
        for g in &db.groups {
            let stamps: Vec<_> = g.entries.iter().filter_map(|e| db.stamp(e.stamp)).collect();
            let tiles: usize = stamps
                .iter()
                .map(|s| (s.tiles_x() * s.tiles_z()) as usize)
                .sum();
            let busy: usize = stamps
                .iter()
                .map(|s| {
                    s.collision
                        .chunks(data::patterns::STAMP_COLLISION_PER_TILE)
                        .filter(|c| c.iter().any(|t| *t != 0))
                        .count()
                })
                .sum();
            let hs: Vec<i64> = stamps
                .iter()
                .filter_map(|s| s.height_field.as_ref())
                .flat_map(|h| h.heights.iter().copied())
                .collect();
            let lo = hs.iter().copied().min().unwrap_or(0) as f64 / unit;
            let hi = hs.iter().copied().max().unwrap_or(0) as f64 / unit;
            println!(
                "  {:<24} тайлов {tiles:>6}, занято коллизией {busy:>6}, сырая высота {lo:>6.2} .. {hi:>5.2}",
                g.name,
            );
        }
        return Ok(());
    }

    if what == What::StartPoints {
        let (db, water) = spec_extractor::tga::read(&game, &MASK_ROOTS)?;
        if db.masks.is_empty() {
            bail!("масок местности не найдено в {}", game.display());
        }
        db.save(&out)?;
        let points: usize = db.masks.iter().map(|m| m.points.len()).sum();
        println!(
            "spec-extractor: разобрано {} масок, {points} стартовых точек -> {}",
            db.masks.len(),
            out.display(),
        );
        // Синий канал тех же файлов — вода карты (`docs/spec/terrain.md` §3.6).
        // Кладётся рядом, отдельным двоичным кэшем: в RON 190 МБ не лезут.
        let wpath = PathBuf::from(data::terrainwater::CACHE_PATH);
        water.save(&wpath)?;
        let wet: u64 = water.masks.iter().map(|m| u64::from(m.wet_pixels)).sum();
        let total: u64 = water
            .masks
            .iter()
            .map(|m| u64::from(m.width) * u64::from(m.height))
            .sum();
        let red: u64 = water.masks.iter().map(|m| u64::from(m.red_pixels)).sum();
        println!(
            "spec-extractor: водные плоскости {} масок -> {} (вода {:.1} % пикселей)",
            water.masks.len(),
            wpath.display(),
            100.0 * wet as f64 / total.max(1) as f64,
        );
        if red > 0 {
            println!(
                "spec-extractor: ВНИМАНИЕ — {red} пикселей с ненулевым красным каналом: \
                 маски несут рельеф, а формула высот берёт только воду \
                 (docs/spec/mapgen-resources.md §3.2)"
            );
        }
        return Ok(());
    }

    if buildings {
        let db = spec_extractor::extract_buildings(&game)
            .with_context(|| format!("извлечение зданий из {}", game.display()))?;
        db.save(&out)?;
        let with_mask = db.buildings.values().filter(|b| !b.mask.is_empty()).count();
        let with_notes = db
            .buildings
            .values()
            .filter(|b| !b.notes.is_empty())
            .count();
        println!(
            "spec-extractor: извлечено {} зданий -> {} (с маской: {with_mask}, с пометками: {with_notes})",
            db.buildings.len(),
            out.display(),
        );
        return Ok(());
    }

    let db = spec_extractor::extract_game(&game)
        .with_context(|| format!("извлечение спеков из {}", game.display()))?;
    db.save(&out)?;

    let with_notes = db.units.values().filter(|u| !u.notes.is_empty()).count();
    println!(
        "spec-extractor: извлечено {} sid -> {} (с пометками о вариациях: {})",
        db.units.len(),
        out.display(),
        with_notes
    );
    Ok(())
}
