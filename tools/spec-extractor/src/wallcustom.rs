//! Точки строителя стен и ворот из `data/game/var/wallcustom.cfg`.

use anyhow::{bail, ensure, Context};
use std::{collections::BTreeMap, path::Path};

/// Координаты в тысячных тайла, в порядке записей BuilderPoints.
/// `country.script:4081-4106` считывает число дочерних записей секции.
pub fn parse(src: &str) -> anyhow::Result<BTreeMap<u8, Vec<[i64; 2]>>> {
    let mut table = BTreeMap::new();
    let mut depth = 0;
    let mut variation = None;
    let mut points = Vec::new();
    let mut coords = [None; 2];
    for (line, raw) in src.lines().enumerate() {
        let t = raw.split("//").next().unwrap_or("").trim();
        let t = t.trim_start_matches('\u{feff}');
        if t.is_empty() || t.starts_with("section.") {
            continue;
        }
        match (depth, t) {
            (0, "[*] : struct.begin") => depth = 1,
            (1, "BuilderPoints : struct.begin") => depth = 2,
            (2, "[*] : struct.begin") => {
                depth = 3;
                coords = [None; 2];
            }
            (3, "struct.end") => {
                let [Some(x), Some(y)] = coords else {
                    bail!("wallcustom.cfg:{}: неполная точка", line + 1);
                };
                points.push([x, y]);
                // gc_MaxWallBuilderPointsCount = 16 (dmscript.global:137).
                ensure!(points.len() <= 16, "слишком много точек стены");
                depth = 2;
            }
            (2, "struct.end") => depth = 1,
            (1, "struct.end") => {
                let v = variation.take().context("нет WallVariation")?;
                ensure!(
                    table.insert(v, std::mem::take(&mut points)).is_none(),
                    "повтор WallVariation {v}"
                );
                depth = 0;
            }
            _ => {
                let (key, value) = t
                    .split_once('=')
                    .with_context(|| format!("wallcustom.cfg:{}: {t}", line + 1))?;
                let (key, value) = (key.trim(), value.trim());
                match (depth, key) {
                    (1, "WallVariation") => {
                        let v: u8 = value.parse()?;
                        // misc.script:4062-4075 — допустимые номера 1..17.
                        ensure!((1..=17).contains(&v), "WallVariation {v} вне диапазона");
                        ensure!(variation.replace(v).is_none(), "повтор WallVariation");
                    }
                    (3, "x" | "y") => {
                        let (coord, exact) = crate::objcustom::scaled(value, 3)
                            .with_context(|| format!("wallcustom.cfg:{}: {value}", line + 1))?;
                        ensure!(exact, "координата {value} не помещается в тысячные");
                        let axis = usize::from(key == "y");
                        ensure!(coords[axis].replace(coord).is_none(), "повтор {key}");
                    }
                    _ => bail!("wallcustom.cfg:{}: неожиданный ключ {key}", line + 1),
                }
            }
        }
    }
    ensure!(depth == 0, "wallcustom.cfg: незакрытая структура");
    Ok(table)
}

/// Полная таблица поставки. Урезанный или испорченный cfg не заменяет кэш.
pub fn read(game_dir: &Path) -> anyhow::Result<BTreeMap<u8, Vec<[i64; 2]>>> {
    let path = game_dir.join("data/game/var/wallcustom.cfg");
    let src = crate::extract::read_lossy(&path)?;
    let table = parse(&src).with_context(|| format!("разбор {}", path.display()))?;
    ensure!(table.len() == 17, "ожидаются все 17 вариаций стен");
    Ok(table)
}

/// Вариативная маска нужна вместе с точками, иначе базовая маска ворот
/// (например eursga.prop:46-54) перекрывает подходы к реальным воротам.
pub(crate) fn attach(game_dir: &Path, db: &mut data::BuildingDb) -> anyhow::Result<()> {
    db.wall_builder_points = read(game_dir)?;
    for (key, spec) in &db.buildings {
        let sid = &key.1;
        if spec.extra.get("bgate").is_some_and(|v| *v != 0) && !db.gate_masks.contains_key(sid) {
            let masks = (14..=17)
                .filter_map(|v| {
                    let mask = crate::props::mask_for(game_dir, &format!("{sid}_{v}"));
                    (!mask.is_empty()).then_some((v, mask))
                })
                .collect();
            db.gate_masks.insert(sid.clone(), masks);
        }
    }
    Ok(())
}

/// Дополняет уже извлечённый buildings.ron, сохраняя остальной справочник.
pub fn refresh_cache(game_dir: &Path, path: &Path) -> anyhow::Result<()> {
    let mut db = data::BuildingDb::load(path)?;
    if db.wall_builder_points.is_empty() || db.gate_masks.is_empty() {
        attach(game_dir, &mut db)?;
        db.save(path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variable_count_and_file_order() {
        // Синтетическая запись, разные длины и точность до тысячных.
        let src = "section.begin\n[*] : struct.begin\nWallVariation = 2\n\
            BuilderPoints : struct.begin\n[*] : struct.begin\nx = 0.125\ny = -0.7\n\
            struct.end\n[*] : struct.begin\nx = -0.1\ny = 0\nstruct.end\n\
            struct.end\nstruct.end\n[*] : struct.begin\nWallVariation = 5\n\
            BuilderPoints : struct.begin\n[*] : struct.begin\nx = 1\ny = 0.25\n\
            struct.end\nstruct.end\nstruct.end\nsection.end";
        let table = parse(src).unwrap();
        assert_eq!(table[&2], [[125, -700], [-100, 0]]);
        assert_eq!(table[&5], [[1000, 250]]);
        assert!(parse(&src.replace("WallVariation = 5", "WallVariation = 2")).is_err());
        assert!(parse(&src.replace("y = 0.25", "x = 0.25")).is_err());
        assert!(parse(&src.replace("0.125", "0.1251")).is_err());
    }
}
