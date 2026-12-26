//! Правила перехода между блоками земли из tilesmooth_scripts.cfg.

use std::path::Path;

/// Уровни группы и варианты внутри каждого уровня в исходном порядке.
/// Повторы имени значимы (tilesmooth_scripts.cfg:849,873).
pub type SmoothGroup = Vec<Vec<SmoothTile>>;

#[derive(Debug, Clone, PartialEq)]
pub struct SmoothTile {
    pub name: String,
    /// Ненормированный вес. Нулевой вариант участвует в поиске пары
    /// (smoothtiles.inc:95–137, tilesmooth_scripts.cfg:55–63).
    pub weight: f32,
}

/// Оба сезона в порядке файла, включая пустые группы. При отсутствии
/// или повреждении правил клиент оставляет исходную окраску земли.
pub fn smooth_groups(dir: &Path) -> Vec<SmoothGroup> {
    std::fs::read_to_string(dir.join("data/gen/tilesmooth_scripts.cfg"))
        .ok()
        .and_then(|text| parse_groups(&text))
        .unwrap_or_default()
}

// Список состоит из обёрток [*] внутри именованной структуры.
// Пустые и закомментированные списки занимают свою позицию.
fn list<'a, T, I: Iterator<Item = &'a str>>(
    lines: &mut I,
    key: &str,
    item: impl Fn(&mut I) -> Option<T>,
) -> Option<Vec<T>> {
    let (name, kind) = lines.next()?.split_once(':')?;
    if name.trim() != key || kind.trim() != "struct.begin" {
        return None;
    }
    let mut result = Vec::new();
    loop {
        let line = lines.next()?;
        if line == "struct.end" {
            return Some(result);
        }
        let (name, kind) = line.split_once(':')?;
        if name.trim() != "[*]" || kind.trim() != "struct.begin" {
            return None;
        }
        result.push(item(lines)?);
        if lines.next()? != "struct.end" {
            return None;
        }
    }
}

fn parse_groups(text: &str) -> Option<Vec<SmoothGroup>> {
    let mut lines = text
        .trim_start_matches('\u{feff}')
        .lines()
        .map(|line| {
            line.split_once("//")
                .map_or(line, |(value, _)| value)
                .trim()
        })
        .filter(|line| !line.is_empty());
    if lines.next()? != "section.begin" {
        return None;
    }
    // smoothtiles.inc:34–59. Не пропускаем повреждённый уровень:
    // такой пропуск изменил бы расстояния в оставшейся части группы.
    let groups = list(&mut lines, "TileSmoothLists", |lines| {
        list(lines, "SmoothTiles", |lines| {
            list(lines, "TileNames", |lines| {
                let (a, b) = (lines.next()?, lines.next()?);
                let (name, weight) = if let Some(name) = super::value_of(a, "TileName") {
                    (name, super::value_of(b, "Prob")?)
                } else {
                    (super::value_of(b, "TileName")?, super::value_of(a, "Prob")?)
                };
                let weight = weight.parse::<f32>().ok()?;
                (!name.is_empty() && weight.is_finite() && weight >= 0.0).then(|| SmoothTile {
                    name: name.to_owned(),
                    weight,
                })
            })
        })
    })?;
    (lines.next()? == "section.end" && lines.next().is_none()).then_some(groups)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RULES: &str = "\u{feff}section.begin
TileSmoothLists: struct.begin
[*]: struct.begin
SmoothTiles : struct.begin
// [*] : struct.begin
struct.end
struct.end
[*] : struct.begin
SmoothTiles : struct.begin
[*] : struct.begin
TileNames : struct.begin
[*] : struct.begin
TileName = path
Prob = 0
struct.end
[*] : struct.begin
Prob = 2.5 // raw weight
TileName = path
struct.end
struct.end
struct.end
struct.end
struct.end
struct.end
section.end";

    #[test]
    fn preserves_order_empty_groups_repeated_names_and_raw_weights() {
        let groups = parse_groups(RULES).unwrap();
        assert_eq!(groups.len(), 2);
        assert!(groups[0].is_empty());
        assert_eq!(groups[1].len(), 1);
        let level = &groups[1][0];
        assert_eq!(level.len(), 2);
        assert_eq!(level[0].name, "path");
        assert_eq!(level[1].name, "path");
        assert_eq!((level[0].weight, level[1].weight), (0.0, 2.5));
    }

    #[test]
    fn rejects_partial_or_invalid_rules_as_a_whole() {
        for invalid in ["-1", "NaN", "inf", "", "cheese"] {
            assert!(parse_groups(&RULES.replace("2.5", invalid)).is_none());
        }
        assert!(parse_groups(&RULES.replacen("struct.end", "", 1)).is_none());
        assert!(parse_groups(&RULES.replace("TileName = path", "TileName = ")).is_none());
    }

    #[test]
    fn shipped_rules_match_across_seasons() {
        let Ok(dir) = crate::find_game_dir(None) else {
            return;
        };
        let groups = smooth_groups(&dir);
        // Активные записи data/gen/tilesmooth_scripts.cfg:1–1863.
        assert_eq!(groups.len(), 22);
        assert_eq!(groups.iter().filter(|g| g.is_empty()).count(), 2);
        assert_eq!(groups.iter().flatten().count(), 118);
        let tiles: Vec<_> = groups.iter().flatten().flatten().collect();
        assert_eq!(tiles.len(), 282);
        let names: std::collections::BTreeSet<_> = tiles.iter().map(|t| &t.name).collect();
        assert_eq!(names.len(), 86);
        // tilesmooth_scripts.cfg:98–159, пример второго уровня второй группы.
        assert_eq!(groups[1][1][0].name, "sandsea5");
        assert_eq!(groups[1][1][0].weight, 0.7);
        assert_eq!(groups[1][1][1].name, "sandsea6");
        assert_eq!(groups[1][1][1].weight, 0.3);
        let (summer, winter) = groups.split_at(11);
        let mut normalized = winter.to_vec();
        for tile in normalized.iter_mut().flatten().flatten() {
            tile.name = tile.name.strip_suffix("_winter").unwrap().to_owned();
        }
        assert_eq!(summer, normalized);
    }
}
