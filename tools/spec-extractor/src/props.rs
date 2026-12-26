//! Маски занятости зданий из `data/objects/buildings/<sid>.prop`.
//!
//! В `.prop` (текстовый формат движка) секция `collisionmaskproperty`
//! содержит блок
//!
//! ```text
//! Mask : struct.begin
//!    [*] = 00000111000000
//!    …
//! struct.end
//! ```
//!
//! — строки из '0'/'1', row-major. Ячейка маски = ПОЛТАЙЛА: это следует из
//! раскладки маски в мировые координаты в `data/scripts/units/building.inc/
//! initial.inc:20-38` (`x := posX+(j-(w-1)/2)/2` и снап `Floor(2*x)/2+0.25` —
//! шаг соседних ячеек ровно 1/2 мировой единицы, а центры ложатся строго в
//! центры полутайловых клеток).
//!
//! Здания повёрнуты на 45° (`directionupproperty.DefaultRollAngle = 45`),
//! поэтому маски в файлах имеют ромбовидную форму — это уже готовая
//! раскладка по осям игровой сетки, поворачивать ничего не нужно.

use std::path::Path;

/// Маска занятости: строки из '0'/'1' одинаковой длины (пусто, если в
/// `.prop` нет секции маски).
pub fn parse_mask(text: &str) -> Vec<String> {
    let mut rows: Vec<String> = Vec::new();
    let mut in_mask = false;
    for line in text.lines() {
        let t = line.trim();
        if !in_mask {
            // ищем начало блока `Mask : struct.begin`
            let lower = t.to_ascii_lowercase();
            if lower.starts_with("mask") && lower.contains("struct.begin") {
                in_mask = true;
            }
            continue;
        }
        if t.to_ascii_lowercase().starts_with("struct.end") {
            break;
        }
        let Some((_, value)) = t.split_once('=') else {
            continue;
        };
        let v = value.trim();
        if !v.is_empty() && v.bytes().all(|b| b == b'0' || b == b'1') {
            rows.push(v.to_string());
        }
    }
    // строки разной длины — данные битые, лучше отдать пусто, чем кривой footprint
    let w = rows.first().map(String::len).unwrap_or(0);
    if w == 0 || rows.iter().any(|r| r.len() != w) {
        return Vec::new();
    }
    rows
}

/// Маска здания, с наследованием файлового `refurl`, например
/// algsta.prop:1 → tursta.prop:46. Собственный Mask перекрывает родительский.
pub fn mask_for(game_dir: &Path, sid: &str) -> Vec<String> {
    mask_from_file(&buildings_path(game_dir, sid), 0)
}

fn mask_from_file(path: &Path, depth: u8) -> Vec<String> {
    if depth > 8 {
        return Vec::new();
    }
    let Ok(bytes) = std::fs::read(path) else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&bytes);
    if text.lines().any(|line| {
        let lower = line.trim().to_ascii_lowercase();
        lower.starts_with("mask") && lower.contains("struct.begin")
    }) {
        return parse_mask(&text);
    }
    match file_refurl(&text) {
        Some(target) => mask_from_file(&resolve_refurl(path, &target), depth + 1),
        None => Vec::new(),
    }
}
fn buildings_path(game_dir: &Path, sid: &str) -> std::path::PathBuf {
    game_dir
        .join("data")
        .join("objects")
        .join("buildings")
        .join(format!("{sid}.prop"))
}

/// `directionupproperty.DefaultRollAngle` из `.prop` здания — угол крена,
/// градусы, знаковый (`docs/spec/object-direction.md` §4.1). Все значения в
/// игре кратны 45° (0/45/90/135/180/225/270/315, изредка −45).
///
/// Семь алжирских зданий (`algaca/art/bar/bla/dip/sta/tem`) СВОЕЙ секции
/// `directionupproperty` не имеют и наследуют угол по ФАЙЛОВОМУ `refurl`
/// первой строки (`algbar.prop:1` → `turbar.prop`, спека §5.1). Обычные здания
/// тоже несут файловый `refurl` (на `refbuilding.prop`), но у них секция есть,
/// поэтому переход по `refurl` для них не срабатывает. Без своей секции и без
/// разрешимого `refurl` действует умолчание шаблона `refbuilding.prop:267` = 0.
pub fn roll_for(game_dir: &Path, sid: &str) -> i64 {
    roll_from_file(&buildings_path(game_dir, sid), 0)
}

fn roll_from_file(path: &Path, depth: u8) -> i64 {
    // Защита от циклов refurl: восемь переходов — с запасом (цепочка alg→tur).
    if depth > 8 {
        return 0;
    }
    let Ok(bytes) = std::fs::read(path) else {
        return 0;
    };
    let text = String::from_utf8_lossy(&bytes);
    if let Some(v) = parse_roll(&text) {
        return v;
    }
    // Своей секции нет — следуем файловому refurl на «культурный» оригинал.
    match file_refurl(&text) {
        Some(target) => roll_from_file(&resolve_refurl(path, &target), depth + 1),
        None => 0,
    }
}

/// `DefaultRollAngle = N` из текста `.prop` (ключ встречается только в
/// `directionupproperty`). `None` — ключа нет.
pub fn parse_roll(text: &str) -> Option<i64> {
    for line in text.lines() {
        let t = line.trim();
        if !t.to_ascii_lowercase().starts_with("defaultrollangle") {
            continue;
        }
        let (_, value) = t.split_once('=')?;
        // Значения целые (кратны 45°); читаем через f64 на случай `45.0`.
        let n: f64 = value.trim().parse().ok()?;
        return Some(n.round() as i64);
    }
    None
}

/// Путь из ФАЙЛОВОГО `refurl` первой строки (`{refurl=.\data\...\turbar.prop}`),
/// то есть до первого `section.begin`. Секционные `refurl` (на
/// `refbuilding.prop`) не в счёт — они внутри `mainproperty`/`directionupproperty`.
fn file_refurl(text: &str) -> Option<String> {
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        if t.to_ascii_lowercase().contains("section.begin") {
            break; // дошли до секций — файлового refurl больше не будет
        }
        if let Some(rest) = t.split_once("refurl=") {
            let val = rest.1;
            let end = val.find([';', '}']).unwrap_or(val.len());
            return Some(val[..end].trim().to_string());
        }
    }
    None
}

/// AABB коллизии здания из секции `collisionmeshproperty` его `.prop` —
/// `[minx, maxx, miny, maxy, minz, maxz]` в СОТЫХ мировой единицы.
///
/// Ключи в зданиях плоские: `CustomBoundingAABBMin.Y = 0.00`
/// (`turbar.prop:62-67`), в отличие от шаблонов, где они разложены на
/// `struct.begin` (`refbuilding.prop:85-94`). Читаем только плоскую форму:
/// файлов со струнной в `data/objects/buildings` нет ни одного (352 из 369
/// несут плоскую, у остальных семнадцати секции нет).
///
/// Секция может стоять в файле ДВАЖДЫ (шестьдесят стеновых `.prop`:
/// `eurswa_01.prop:37-45` задаёт весь короб, `:57-64` — только `Y 0…1.5`).
/// Движок применяет секции по порядку в ОДНО свойство, поэтому позднейший
/// ключ побеждает — здесь это делается само собой, разбор идёт по файлу
/// сверху вниз и переписывает уже прочитанное.
///
/// `None` — ни одного ключа: действует шаблон `refbuilding.prop:85-94`
/// (куб `±0.5`), а подставляет его уже потребитель.
pub fn parse_aabb(text: &str) -> Option<[i64; 6]> {
    // Порядок полей результата и суффиксы ключей.
    const KEYS: [(&str, usize); 6] = [
        ("customboundingaabbmin.x", 0),
        ("customboundingaabbmax.x", 1),
        ("customboundingaabbmin.y", 2),
        ("customboundingaabbmax.y", 3),
        ("customboundingaabbmin.z", 4),
        ("customboundingaabbmax.z", 5),
    ];
    let mut out = [0i64; 6];
    let mut seen = false;
    let mut inside = false;
    for line in text.lines() {
        let t = line.trim().to_ascii_lowercase();
        // Гейт секции: ключи габаритов читаем только внутри
        // `collisionmeshproperty` — соседние секции того же файла (маска,
        // масштаб, направление) своих `CustomBoundingAABB*` не несут, но
        // полагаться на уникальность имени ключа незачем.
        if t.contains("section.begin") {
            inside = t.starts_with("collisionmeshproperty");
            continue;
        }
        if t.starts_with("section.end") {
            inside = false;
            continue;
        }
        if !inside {
            continue;
        }
        let Some((key, value)) = t.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let Some((_, slot)) = KEYS.iter().find(|(k, _)| *k == key) else {
            continue;
        };
        let Some(v) = parse_hundredths(value.trim()) else {
            continue;
        };
        out[*slot] = v;
        seen = true;
    }
    seen.then_some(out)
}

/// Десятичное число файла → сотые, БЕЗ float: `-1.65` → `-165`, `0` → `0`,
/// `1.5` → `150`. Знаков после точки в габаритах зданий не больше двух
/// (проверено по всем 352 файлам), лишние отбрасываются усечением.
fn parse_hundredths(s: &str) -> Option<i64> {
    let s = s.trim();
    let (neg, body) = match s.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, s.strip_prefix('+').unwrap_or(s)),
    };
    let (int, frac) = match body.split_once('.') {
        Some((a, b)) => (a, b),
        None => (body, ""),
    };
    if int.is_empty() && frac.is_empty() {
        return None;
    }
    if !int.bytes().all(|b| b.is_ascii_digit()) || !frac.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut v: i64 = if int.is_empty() { 0 } else { int.parse().ok()? };
    v *= 100;
    let mut frac = frac.bytes();
    if let Some(d) = frac.next() {
        v += i64::from(d - b'0') * 10;
    }
    if let Some(d) = frac.next() {
        v += i64::from(d - b'0');
    }
    Some(if neg { -v } else { v })
}

/// AABB коллизии здания по sid: `<game>/data/objects/buildings/<sid>.prop`.
/// Файла нет или секции в нём нет — `None` (см. [`parse_aabb`]).
pub fn aabb_for(game_dir: &Path, sid: &str) -> Option<[i64; 6]> {
    let bytes = std::fs::read(buildings_path(game_dir, sid)).ok()?;
    parse_aabb(&String::from_utf8_lossy(&bytes))
}

/// `.\data\objects\buildings\turbar.prop` → абсолютный путь. `refurl` считается
/// от КОРНЯ игры, а не от файла: строим корень, отрезая `data/objects/buildings`
/// от каталога текущего `.prop`.
fn resolve_refurl(cur: &Path, target: &str) -> std::path::PathBuf {
    let rel = target
        .trim_start_matches(['.', '\\', '/'])
        .replace('\\', "/");
    // cur = <game>/data/objects/buildings/<sid>.prop → корень на три уровня выше.
    let root = cur
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .and_then(Path::parent);
    match root {
        Some(r) => r.join(rel),
        None => std::path::PathBuf::from(rel),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
collisionmaskproperty : section.begin {refurl=.\data\objects\ref\refbuilding.prop}
   Mask : struct.begin
      [*] = 00100
      [*] = 01110
      [*] = 11111
      [*] = 01110
      [*] = 00100
   struct.end
section.end

collisionmeshproperty : section.begin
   CustomBoundingAABBMin.X = -2.45
section.end
"#;

    #[test]
    fn reads_diamond_mask() {
        let m = parse_mask(SAMPLE);
        assert_eq!(m.len(), 5);
        assert_eq!(m[2], "11111");
        assert!(m.iter().all(|r| r.len() == 5));
    }

    #[test]
    fn no_mask_section_gives_empty() {
        assert!(
            parse_mask("mainproperty : section.begin\n   CustomName = x\nsection.end").is_empty()
        );
    }

    #[test]
    fn ragged_mask_is_rejected() {
        let bad = "Mask : struct.begin\n [*] = 0011\n [*] = 011\nstruct.end\n";
        assert!(parse_mask(bad).is_empty());
    }

    const ROLL_SAMPLE: &str = r#"{refurl=.\data\objects\ref\refbuilding.prop}

mainproperty : section.begin {refurl=.\data\objects\ref\refbuilding.prop; refkey=mainproperty}
   DefaultScale.Z = 0.359
section.end

directionupproperty : section.begin {refurl=.\data\objects\ref\refbuilding.prop; refkey=directionupproperty}
   DefaultRollAngle = 45
section.end
"#;

    #[test]
    fn reads_flat_aabb_of_a_building() {
        // Форма ключей `turbar.prop:62-67`.
        let text = r#"
collisionmaskproperty : section.begin
   Mask : struct.begin
      [*] = 11
   struct.end
section.end

collisionmeshproperty : section.begin
   CustomBoundingAABBMin.X = -1.65
   CustomBoundingAABBMin.Y = 0.00
   CustomBoundingAABBMin.Z = -2.20
   CustomBoundingAABBMax.X = 1.50
   CustomBoundingAABBMax.Y = 1.80
   CustomBoundingAABBMax.Z = 2.10
section.end
"#;
        assert_eq!(parse_aabb(text), Some([-165, 150, 0, 180, -220, 210]));
    }

    #[test]
    fn second_section_overrides_only_its_own_keys() {
        // `eurswa_01.prop:37-45` + `:57-64`: вторая секция правит только Y.
        let text = r#"
collisionmeshproperty : section.begin
   Static = False
   CustomBoundingAABBMin.X = -0.6
   CustomBoundingAABBMin.Y = 0.00
   CustomBoundingAABBMin.Z = -0.6
   CustomBoundingAABBMax.X = 0.6
   CustomBoundingAABBMax.Y = 1.65
   CustomBoundingAABBMax.Z = 0.6
section.end

collisionmeshproperty : section.begin
   CustomBoundingAABBMin.Y = 0
   CustomBoundingAABBMax.Y = 1.5
   CIIntersectRadius = 0.499
section.end
"#;
        assert_eq!(parse_aabb(text), Some([-60, 60, 0, 150, -60, 60]));
    }

    #[test]
    fn aabb_outside_the_collision_section_is_ignored() {
        let text = "someotherproperty : section.begin
   CustomBoundingAABBMax.Y = 9
section.end
";
        assert_eq!(parse_aabb(text), None);
    }

    #[test]
    fn hundredths_are_parsed_without_float() {
        assert_eq!(parse_hundredths("-1.65"), Some(-165));
        assert_eq!(parse_hundredths("0.00"), Some(0));
        assert_eq!(parse_hundredths("1.5"), Some(150));
        assert_eq!(parse_hundredths("2"), Some(200));
        assert_eq!(parse_hundredths("-.5"), Some(-50));
        assert_eq!(parse_hundredths("True"), None);
    }

    #[test]
    fn reads_roll_angle() {
        assert_eq!(parse_roll(ROLL_SAMPLE), Some(45));
        assert_eq!(parse_roll("DefaultRollAngle = -45\n"), Some(-45));
        assert_eq!(parse_roll("DefaultRollAngle = 135.0\n"), Some(135));
        assert_eq!(
            parse_roll("mainproperty : section.begin\nsection.end\n"),
            None
        );
    }

    /// Алжирское здание своей секции не имеет — берётся ФАЙЛОВЫЙ refurl первой
    /// строки (на `turbar.prop`), а не секционный (на `refbuilding.prop`).
    #[test]
    fn file_refurl_is_the_first_line_not_the_section_one() {
        let alg = "{refurl=.\\data\\objects\\buildings\\turbar.prop}\n\nmainproperty : section.begin {refurl=.\\data\\objects\\ref\\refbuilding.prop}\nsection.end\n";
        assert_eq!(
            file_refurl(alg).as_deref(),
            Some(".\\data\\objects\\buildings\\turbar.prop")
        );
        // У здания со своей секцией файловый refurl не понадобится (parse_roll
        // сработает раньше), но и читается он корректно.
        assert!(file_refurl(ROLL_SAMPLE).is_some());
    }
}
