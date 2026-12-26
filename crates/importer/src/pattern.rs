//! Таблицы паттернов ландшафта — `data/pattern/pattern.lib`.
//!
//! Паттерн («штамп») — это готовая расстановка объектов, которую генератор
//! карты ставит целиком: одна залежь золота в оригинале не меш, а **штамп из
//! 7…15 объектов** — воронка `minegold` плюс кусты, подорожник, папоротник и
//! ёлочки, каждый со своим зафиксированным поворотом и масштабом
//! (`docs/spec/nature-deposits.md` §3.1, §4.1).
//!
//! Здесь разбирается ТОЛЬКО текстовая часть библиотеки — список объектов.
//! Бинарные `*.pattern` рядом (тайлы, поле высот, коллизия) к этому модулю
//! отношения не имеют: у всех пятнадцати «шахтных» паттернов поле высот
//! нулевое (`docs/spec/terrain-relief.md` §3.5), то есть яму под залежь
//! оригинал НЕ копает, и клиенту нужен только состав штампа.
//!
//! Формат секции (30 МБ на 680 записей, поэтому разбор кэшируется):
//!
//! ```text
//! section.begin
//!    Name = mng_1
//!    Width = 8
//!    Height = 10
//!    ...
//!    Objects : struct.begin
//!       [*] : struct.begin
//!          RaceName = env
//!          BaseName = bushes
//!          Position : struct.begin
//!             X = 0.48 / Y = 0 / Z = 3.05 / W = 1
//!          struct.end
//!          Direction : struct.begin   // всегда (0,1,0,0) — «вверх» мира
//!          Up : struct.begin          // единичный вектор в плоскости XZ
//!          Scaling : struct.begin     // УЖЕ разыгранный масштаб, не множитель
//!       struct.end
//!    struct.end
//! section.end
//! ```

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::{actor, cache_dir, text, RACE_ENV};

/// v1 — первый формат кэша паттернов (список объектов + разрешённый sid).
pub const PATTERN_CACHE_VERSION: u32 = 1;

/// Один объект штампа: где, как повёрнут и какого размера.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PatternObject {
    /// `RaceName` записи (у всех объектов залежей — `env`).
    pub race: String,
    /// `BaseName` записи — имя ОБЪЕКТА игры, а не файла (`plantain.3`).
    pub base: String,
    /// Имя `.prop`-файла, отвечающего этому `BaseName` (`plantain3`): у 354
    /// объектов `data/objects/env` `BaseName` уникален, но с именем файла
    /// совпадает не всегда (`plantain.3` → `plantain3.prop`,
    /// `firsmall1` → `firsmall.prop`). Разрешается при импорте, чтобы клиент
    /// не держал у себя таблицу соответствий.
    pub sid: String,
    /// Позиция относительно ЦЕНТРА штампа, в тайлах: `[X, Y (высота), Z]`.
    pub pos: [f32; 3],
    /// Поворот вокруг вертикали, радианы: `atan2(Up.Z, Up.X)`. Это тот же
    /// вектор направления, что даёт `DefaultRollAngle` объекта
    /// (`dir = (Up.X, Up.Z)`, `docs/spec/object-direction.md` §3.1).
    pub yaw: f32,
    /// `Scaling.X` — ПОЛНЫЙ масштаб объекта, уже включающий его
    /// `DefaultScale` и разыгранный редактором множитель
    /// (`dogenerate.inc:1990-2024` его только зажимает в вилку).
    pub scale: f32,
}

/// Штамп целиком.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pattern {
    pub name: String,
    /// `Width`/`Height` заголовка — число ВЕРШИН по осям; тайлов на единицу
    /// меньше (`docs/spec/terrain-relief.md` §3.3).
    pub width: u32,
    pub height: u32,
    pub objects: Vec<PatternObject>,
}

impl Pattern {
    /// Объект-«воронка» штампа залежи (`minegold`/`mineiron`/`minecoal` и их
    /// пустынные формы) — единственный объект категории `resources` в штампе.
    pub fn funnel(&self) -> Option<&PatternObject> {
        self.objects.iter().find(|o| o.base.starts_with("mine"))
    }
}

/// Боевые паттерны залежей: по пять на ресурс, `Freq = 1` у каждого
/// (`data/game/var/generator.cfg:67-154`). «Лесные» `mng4`/`mni4`/`mnc4`
/// генератор не берёт (`Freq = 0`), пустынные — отдельная группа.
pub const MINE_PATTERNS: [&str; 15] = [
    "mng_1", "mng_2", "mng_3", "mng_4", "mng_5", "mni_1", "mni_2", "mni_3", "mni_4", "mni_5",
    "mnc_1", "mnc_2", "mnc_3", "mnc_4", "mnc_5",
];

/// Пять паттернов ресурса по префиксу вида залежи (`minegold` → `mng`).
pub fn mine_patterns_of(deposit_sid: &str) -> [&'static str; 5] {
    match deposit_sid {
        "mineiron" => ["mni_1", "mni_2", "mni_3", "mni_4", "mni_5"],
        "minecoal" => ["mnc_1", "mnc_2", "mnc_3", "mnc_4", "mnc_5"],
        _ => ["mng_1", "mng_2", "mng_3", "mng_4", "mng_5"],
    }
}

/// Группы паттернов генератора: имя группы → её `PatternList`.
///
/// Генератор карты не ставит паттерн по имени — он берёт ГРУППУ
/// (`_misc_SetupPatternsByType(pGenerator, envplHnd, 'plain_small', freq)`,
/// `dogenerate.inc:1906`) и разыгрывает внутри неё имя по весам `Freq`
/// (`_misc_GetPatternNameByParser`). Сами группы описаны в
/// `data/game/var/generator.cfg`, секция `Patterns`.
///
/// **Имя группы не уникально**: `plain_medium` объявлена дважды — на
/// `:288` (поляны) и на `:1762` (в пустынном блоке, куда её вписали по
/// ошибке, там перечислены `desert_plain_*`). Оригинал берёт ПЕРВУЮ:
/// `_misc_SelectPatternListParser` идёт по списку и выходит по `break` на
/// первом совпадении имени (`lib/misc.script:3573-3580`). Поэтому и здесь
/// первая запись выигрывает, а повтор отбрасывается.
pub fn generator_groups(game_dir: &Path) -> BTreeMap<String, Vec<(String, f32)>> {
    let cfg = game_dir
        .join("data")
        .join("game")
        .join("var")
        .join("generator.cfg");
    // Конфигурация лежит в cp1251 (русские `hint` у типов рельефа), поэтому
    // читается байтами и декодируется тем же путём, что скрипты игры.
    let Ok(bytes) = fs::read(&cfg) else {
        return BTreeMap::new();
    };
    parse_generator_groups(&crate::editor::cp1251_to_string(&bytes))
}

/// Разбор секции `Patterns` конфигурации генератора. Чистая функция — на ней
/// тест; формат плоский, поэтому хватает построчного прохода: `Name = X`,
/// сразу за которым идёт `PatternList : struct.begin`, открывает группу, а
/// пары `Pattern`/`Freq` наполняют её до следующего `Name`.
pub fn parse_generator_groups(raw: &str) -> BTreeMap<String, Vec<(String, f32)>> {
    let mut out: BTreeMap<String, Vec<(String, f32)>> = BTreeMap::new();
    let lines: Vec<&str> = raw.lines().map(str::trim).collect();
    let mut cur: Option<String> = None;
    for (i, line) in lines.iter().enumerate() {
        if let Some(name) = line.strip_prefix("Name = ") {
            let opens = lines
                .get(i + 1)
                .is_some_and(|n| n.starts_with("PatternList"));
            // Группа с уже занятым именем игнорируется целиком: следующие
            // `Pattern =` не должны попасть в первую (`cur = None`).
            cur = match (opens, out.contains_key(name.trim())) {
                (true, false) => {
                    out.insert(name.trim().to_string(), Vec::new());
                    Some(name.trim().to_string())
                }
                _ => None,
            };
            continue;
        }
        let Some(group) = cur.as_ref() else { continue };
        if let Some(pat) = line.strip_prefix("Pattern = ") {
            if let Some(list) = out.get_mut(group) {
                list.push((pat.trim().to_string(), 1.0));
            }
        } else if let Some(freq) = line.strip_prefix("Freq = ") {
            if let Some(last) = out.get_mut(group).and_then(|l| l.last_mut()) {
                last.1 = freq.trim().parse().unwrap_or(1.0);
            }
        }
    }
    out
}

/// Группы «полян» — те, что генератор ставит на НЕпустынной карте
/// (`dogenerate.inc:1854-1906`): `plain_big`, `plain_medium` — по два раза,
/// `plain_huge` — один, `plain_small` — последним двадцатым вызовом.
///
/// Это и есть «детали травы»: из 2712 объектов их 69 штампов **1997 (73 %)
/// не дерево и не камень** — подорожник, ромашка, лопух, папоротник, кусты,
/// трава, — то есть ровно то, чего у нас на поле нет (баг владельца №15).
/// Ресурсными узлами становятся только оставшиеся 715.
pub const PLAIN_GROUPS: [&str; 4] = ["plain_huge", "plain_big", "plain_medium", "plain_small"];

/// Произвольные штампы библиотеки: разбор + разрешение `BaseName` → имя
/// `.prop`. Порядок результата — как в `wanted`; ненайденные пропускаются.
pub fn load_patterns(game_dir: &Path, wanted: &[&str]) -> Result<Vec<Pattern>> {
    let lib = game_dir.join("data").join("pattern").join("pattern.lib");
    let raw = fs::read_to_string(&lib)
        .with_context(|| format!("не читается библиотека паттернов {}", lib.display()))?;
    let mut found = parse_lib(&raw, wanted);
    let index = env_base_index(game_dir);
    for p in found.values_mut() {
        for o in &mut p.objects {
            if o.race.eq_ignore_ascii_case(RACE_ENV) {
                if let Some(sid) = index.get(&o.base.to_ascii_lowercase()) {
                    o.sid = sid.clone();
                }
            }
        }
    }
    Ok(wanted
        .iter()
        .filter_map(|n| found.get(*n).cloned())
        .collect())
}

/// Пятнадцать штампов залежей с кэшем: второй запуск читает bincode из
/// `asset-cache/`, а не 30 МБ библиотеки.
pub fn load_mine_patterns(game_dir: &Path) -> Result<Vec<Pattern>> {
    let cache_file = cache_dir().join("patterns-mine.bin");
    if let Ok(bytes) = fs::read(&cache_file) {
        if let Ok(((ver, pats), _)) = bincode::serde::decode_from_slice::<(u32, Vec<Pattern>), _>(
            &bytes,
            bincode::config::standard(),
        ) {
            if ver == PATTERN_CACHE_VERSION && pats.len() == MINE_PATTERNS.len() {
                return Ok(pats);
            }
        }
    }
    // Порядок как в MINE_PATTERNS — по нему клиент выбирает штамп индексом.
    let pats = load_patterns(game_dir, &MINE_PATTERNS)?;
    anyhow::ensure!(
        pats.len() == MINE_PATTERNS.len(),
        "в {} нашлось {} паттернов залежей из {}",
        game_dir
            .join("data")
            .join("pattern")
            .join("pattern.lib")
            .display(),
        pats.len(),
        MINE_PATTERNS.len()
    );
    if fs::create_dir_all(cache_dir()).is_ok() {
        if let Ok(bytes) = bincode::serde::encode_to_vec(
            (PATTERN_CACHE_VERSION, &pats),
            bincode::config::standard(),
        ) {
            let _ = fs::write(&cache_file, bytes);
        }
    }
    Ok(pats)
}

/// `BaseName` → имя `.prop`-файла для всех объектов `data/objects/env`.
/// Ключ приведён к нижнему регистру.
pub fn env_base_index(game_dir: &Path) -> BTreeMap<String, String> {
    let dir = game_dir.join("data").join("objects").join(RACE_ENV);
    let mut out = BTreeMap::new();
    let Ok(entries) = fs::read_dir(&dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("prop"))
        {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let kv = text::parse_kv(&raw);
        if let Some(base) = text::kv_get(&kv, "BaseName") {
            out.entry(base.to_ascii_lowercase())
                .or_insert_with(|| stem.to_string());
        }
    }
    out
}

/// Масштаб объекта окружения из его `.prop` (для пересчёта «масштаб паттерна →
/// множитель к запечённому мешу»). Отдельная обёртка, чтобы клиент не тянул
/// расу строкой.
pub fn env_scale(game_dir: &Path, sid: &str) -> crate::ObjectScale {
    crate::default_scale(game_dir, RACE_ENV, sid)
}

/// Разбор библиотеки: секции с именем из `wanted` → штампы. Чистая функция —
/// на ней тесты.
pub fn parse_lib(raw: &str, wanted: &[&str]) -> BTreeMap<String, Pattern> {
    let mut out: BTreeMap<String, Pattern> = BTreeMap::new();
    let mut cur: Option<Pattern> = None;
    let mut obj: Option<Raw> = None;
    let mut sub: Option<Sub> = None;
    for line in raw.lines() {
        let line = line.trim();
        if line == "section.begin" || line.starts_with("section.begin ") {
            cur = None;
            obj = None;
            sub = None;
            continue;
        }
        if line == "section.end" {
            if let Some(mut p) = cur.take() {
                push_obj(&mut p, obj.take());
                out.insert(p.name.clone(), p);
            }
            obj = None;
            sub = None;
            continue;
        }
        let Some(p) = cur.as_mut() else {
            // Вне интересной секции ждём только строку имени.
            if let Some(name) = line.strip_prefix("Name = ") {
                let name = name.trim();
                if wanted.contains(&name) {
                    cur = Some(Pattern {
                        name: name.to_string(),
                        width: 0,
                        height: 0,
                        objects: Vec::new(),
                    });
                }
            }
            continue;
        };
        if line == "[*] : struct.begin" {
            push_obj(p, obj.take());
            obj = Some(Raw::default());
            sub = None;
            continue;
        }
        if line == "struct.end" {
            sub = None;
            continue;
        }
        if let Some(head) = line.strip_suffix(" : struct.begin") {
            sub = match head {
                "Position" => Some(Sub::Pos),
                "Up" => Some(Sub::Up),
                "Scaling" => Some(Sub::Scale),
                _ => None,
            };
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        match (obj.as_mut(), sub) {
            (None, _) => match key {
                "Width" => p.width = value.parse().unwrap_or(0),
                "Height" => p.height = value.parse().unwrap_or(0),
                _ => {}
            },
            (Some(o), None) => match key {
                "RaceName" => o.race = value.to_string(),
                "BaseName" => o.base = value.to_string(),
                _ => {}
            },
            (Some(o), Some(s)) => {
                let Ok(v) = value.parse::<f32>() else {
                    continue;
                };
                let slot = match (s, key) {
                    (Sub::Pos, "X") => Some(&mut o.pos[0]),
                    (Sub::Pos, "Y") => Some(&mut o.pos[1]),
                    (Sub::Pos, "Z") => Some(&mut o.pos[2]),
                    (Sub::Up, "X") => Some(&mut o.up[0]),
                    (Sub::Up, "Z") => Some(&mut o.up[1]),
                    (Sub::Scale, "X") => Some(&mut o.scale),
                    _ => None,
                };
                if let Some(slot) = slot {
                    *slot = v;
                }
            }
        }
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sub {
    Pos,
    Up,
    Scale,
}

/// Накопитель записи объекта до вычисления yaw.
struct Raw {
    race: String,
    base: String,
    pos: [f32; 3],
    /// `Up.X`, `Up.Z` — горизонтальная проекция вектора направления.
    up: [f32; 2],
    scale: f32,
}

impl Default for Raw {
    fn default() -> Self {
        Raw {
            race: String::new(),
            base: String::new(),
            pos: [0.0; 3],
            up: [1.0, 0.0],
            scale: 1.0,
        }
    }
}

fn push_obj(p: &mut Pattern, raw: Option<Raw>) {
    let Some(r) = raw else { return };
    if r.base.is_empty() {
        return;
    }
    p.objects.push(PatternObject {
        race: r.race,
        sid: r.base.clone(),
        base: r.base,
        pos: r.pos,
        yaw: r.up[1].atan2(r.up[0]),
        scale: r.scale,
    });
}

/// Развёрнутый `.prop` объекта окружения — нужен клиенту, чтобы узнать
/// `DefaultScale` объекта штампа (масштаб из паттерна ПОЛНЫЙ, поэтому меш
/// печётся единичным, а множителем идёт `Scaling`).
pub fn env_prop_flat(game_dir: &Path, sid: &str) -> Vec<(String, String)> {
    let path = game_dir
        .join("data")
        .join("objects")
        .join(RACE_ENV)
        .join(format!("{sid}.prop"));
    if !path.is_file() {
        return Vec::new();
    }
    actor::flatten_prop_with_refurl(game_dir, &path)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Точная форма записи из `pattern.lib:713286+` (первые два объекта
    /// `mng_1`, спека `nature-deposits.md` §4.2).
    const LIB: &str = "\
section.begin
   Name = other
   Width = 4
   Height = 4
   Objects : struct.begin
      [*] : struct.begin
         RaceName = env
         BaseName = shouldnotappear
      struct.end
   struct.end
section.end

section.begin
   Name = mng_1
   Width = 8
   Height = 10
   RotationAngle = 0
   Objects : struct.begin
      [*] : struct.begin
         RaceName = env
         BaseName = plant
         Position : struct.begin
            X = 1.86904740333557
            Y = 0
            Z = 2.27169799804687
            W = 1
         struct.end
         Direction : struct.begin
            X = 0
            Y = 1
            Z = 0
            W = 0
         struct.end
         Up : struct.begin
            X = 1
            Y = 0
            Z = 0
            W = 0
         struct.end
         Scaling : struct.begin
            X = 0.277886390686035
            Y = 0.277886390686035
            Z = 0.277886390686035
            W = 0
         struct.end
      struct.end
      [*] : struct.begin
         RaceName = env
         BaseName = minegold
         Position : struct.begin
            X = 0
            Y = 0
            Z = -0.25
            W = 1
         struct.end
         Up : struct.begin
            X = 1
            Y = 0
            Z = 0
            W = 0
         struct.end
         Scaling : struct.begin
            X = 0.315200001001358
            Y = 0.315200001001358
            Z = 0.315200001001358
            W = 0
         struct.end
      struct.end
   struct.end
section.end
";

    #[test]
    fn parse_picks_only_wanted_sections() {
        let got = parse_lib(LIB, &["mng_1"]);
        assert_eq!(got.len(), 1);
        let p = &got["mng_1"];
        assert_eq!((p.width, p.height), (8, 10));
        assert_eq!(p.objects.len(), 2);
        assert_eq!(p.objects[0].base, "plant");
        assert!((p.objects[0].pos[0] - 1.869_047_4).abs() < 1e-6);
        assert!((p.objects[0].pos[2] - 2.271_698).abs() < 1e-6);
        assert!((p.objects[0].scale - 0.277_886_4).abs() < 1e-6);
        // Up = (1,0) → yaw 0.
        assert_eq!(p.objects[0].yaw, 0.0);
    }

    #[test]
    fn funnel_is_found_with_fixed_scale() {
        let got = parse_lib(LIB, &["mng_1"]);
        let f = got["mng_1"].funnel().expect("воронка в штампе");
        assert_eq!(f.base, "minegold");
        assert_eq!(f.yaw, 0.0, "у золота угол воронки строго 0");
        assert!((f.scale - 0.3152).abs() < 1e-6);
        assert!((f.pos[2] + 0.25).abs() < 1e-6);
    }

    /// Пятнадцать боевых штампов реальной библиотеки: состав и углы воронки
    /// сверены со спекой `nature-deposits.md` §4.1 (планка `data`, допуск ноль
    /// по числу объектов и 0.01° по углу). Пропуск без копии игры.
    #[test]
    fn real_mine_patterns_match_spec() {
        let Ok(dir) = crate::find_game_dir(None) else {
            return;
        };
        let pats = load_mine_patterns(&dir).unwrap();
        assert_eq!(pats.len(), 15);
        // (имя, объектов, угол воронки в градусах, масштаб воронки)
        let expect: [(&str, usize, f32, f32); 15] = [
            ("mng_1", 11, 0.0, 0.3152),
            ("mng_2", 15, 0.0, 0.3152),
            ("mng_3", 7, 0.0, 0.3152),
            ("mng_4", 13, 0.0, 0.3152),
            ("mng_5", 13, 0.0, 0.3152),
            ("mni_1", 14, -90.0, 0.3152),
            ("mni_2", 12, -90.0, 0.3152),
            ("mni_3", 8, -90.0, 0.3152),
            ("mni_4", 11, -90.0, 0.3152),
            ("mni_5", 7, -90.0, 0.3152),
            ("mnc_1", 13, 100.0, 0.3231),
            ("mnc_2", 10, 100.0, 0.3231),
            ("mnc_3", 9, 100.0, 0.3231),
            ("mnc_4", 11, 100.0, 0.3231),
            ("mnc_5", 8, 100.0, 0.3231),
        ];
        for (p, (name, n, deg, scale)) in pats.iter().zip(expect) {
            assert_eq!(p.name, name);
            assert_eq!(p.objects.len(), n, "{name}: число объектов штампа");
            assert_eq!((p.width, p.height), (8, 10), "{name}: размер штампа");
            let f = p.funnel().unwrap_or_else(|| panic!("{name}: нет воронки"));
            assert!(
                (f.yaw.to_degrees() - deg).abs() < 0.01,
                "{name}: угол воронки {} вместо {deg}",
                f.yaw.to_degrees()
            );
            assert!(
                (f.scale - scale).abs() < 1e-4,
                "{name}: масштаб воронки {} вместо {scale}",
                f.scale
            );
        }
        // `BaseName` с точкой разрешается в имя файла (`plantain.3` →
        // `plantain3.prop`), группа хвои — в свой файл (`firsmall1` →
        // `firsmall.prop`).
        let all: Vec<&PatternObject> = pats.iter().flat_map(|p| p.objects.iter()).collect();
        let p3 = all.iter().find(|o| o.base == "plantain.3").unwrap();
        assert_eq!(p3.sid, "plantain3");
        let fs1 = all.iter().find(|o| o.base == "firsmall1").unwrap();
        assert_eq!(fs1.sid, "firsmall");
        assert!(all.iter().all(|o| o.race == "env"));
    }

    /// Группа генератора: `Name`, за которым идёт `PatternList`, открывает
    /// список; `Freq` пишется в последнюю запись; ПОВТОРНОЕ имя отбрасывается
    /// целиком вместе со своими `Pattern` (`misc.script:3573-3580` — `break`
    /// на первом совпадении).
    #[test]
    fn generator_groups_take_the_first_name_and_keep_frequencies() {
        const CFG: &str = "generator : section.begin
   Patterns : struct.begin
      [*] : struct.begin
         Name = plain_small
         PatternList : struct.begin
            [*] : struct.begin
               Pattern = k_small_plain_1
               Freq = 1
            struct.end
            [*] : struct.begin
               Pattern = k_small_plain_18
               Freq = 0.25
            struct.end
         struct.end
      struct.end
      [*] : struct.begin
         Name = plain_small
         PatternList : struct.begin
            [*] : struct.begin
               Pattern = desert_plain_6
               Freq = 1
            struct.end
         struct.end
      struct.end
   struct.end
section.end
";
        let groups = parse_generator_groups(CFG);
        assert_eq!(groups.len(), 1);
        assert_eq!(
            groups["plain_small"],
            vec![
                ("k_small_plain_1".to_string(), 1.0),
                ("k_small_plain_18".to_string(), 0.25),
            ]
        );
    }

    /// Живые `generator.cfg` и `pattern.lib`: состав «полян», которые
    /// генератор ставит на непустынной карте. Планка `data`, допуск ноль.
    ///
    /// Главное число теста — доля декора: из 2712 объектов 67 существующих
    /// штампов деревьев и камней только 715, остальные 1997 — подорожник,
    /// ромашка, лопух, папоротник, кусты и трава. Именно они пропадают у нас
    /// (`push` экстрактора оставляет в кэше лишь дерево и камень), и поле
    /// выходит голым — баг владельца №15. Пропуск без копии игры.
    #[test]
    fn real_plain_groups_are_mostly_decor() {
        let Ok(dir) = crate::find_game_dir(None) else {
            return;
        };
        let groups = generator_groups(&dir);
        // Размеры групп и то, что `plain_medium` взята ПЕРВАЯ (`:288`), а не
        // одноимённая пустынная (`:1762`).
        let sizes: Vec<usize> = PLAIN_GROUPS.iter().map(|g| groups[*g].len()).collect();
        assert_eq!(sizes, vec![13, 13, 24, 19]);
        assert_eq!(groups["plain_medium"][0].0, "k_small_plain_7");
        assert_eq!(groups["plain_small"][0].0, "k_small_plain_1");
        // `k_small_plain_18` объявлен с весом 0.25 — вчетверо реже прочих.
        let small = &groups["plain_small"];
        let rare = small.iter().find(|(n, _)| n == "k_small_plain_18").unwrap();
        assert!((rare.1 - 0.25).abs() < 1e-6, "вес {} вместо 0.25", rare.1);

        let names: Vec<&str> = PLAIN_GROUPS
            .iter()
            .flat_map(|g| groups[*g].iter().map(|(n, _)| n.as_str()))
            .collect();
        assert_eq!(names.len(), 69);
        let pats = load_patterns(&dir, &names).unwrap();
        // Двух имён генератора в библиотеке нет вовсе — `k_plain_mid_12a`
        // и `k_plain_mid_12b`: оригинал молча их пропускает.
        assert_eq!(pats.len(), 67, "штампов найдено");
        let objs: Vec<&PatternObject> = pats.iter().flat_map(|p| p.objects.iter()).collect();
        assert_eq!(objs.len(), 2712, "объектов во всех штампах полян");
        let count = |base: &str| objs.iter().filter(|o| o.base == base).count();
        assert_eq!(count("plantain"), 477);
        assert_eq!(count("chamomile.1"), 284);
        assert_eq!(count("plant"), 151);
        assert_eq!(count("bushes"), 136);
        assert_eq!(count("fern"), 82);
        // Мелкий штамп поляны целиком: три подорожника, ёлочка, две сосенки.
        let one = pats.iter().find(|p| p.name == "k_small_plain_1").unwrap();
        assert_eq!((one.width, one.height), (8, 9));
        assert_eq!(one.objects.len(), 6);
        assert_eq!(
            one.objects.iter().filter(|o| o.base == "plantain").count(),
            3
        );
        // Декор — обычные объекты `data/objects/env`, sid разрешается так же,
        // как у штампов залежей.
        let p3 = objs.iter().find(|o| o.base == "plantain.3").unwrap();
        assert_eq!(p3.sid, "plantain3");
    }
}
