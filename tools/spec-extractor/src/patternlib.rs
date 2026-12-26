//! Извлечение штампов лесов и камней: `data/game/var/generator.cfg` (группы) +
//! `data/pattern/pattern.lib` (объекты) + `data/pattern/<имя>.pattern` (маска).
//!
//! Что берётся:
//!
//! * **группы** — секция `Patterns` файла `generator.cfg:67-2367`: `Name` и
//!   список `PatternList[*].Pattern` / `Freq` (умолчание `Freq = 1`,
//!   misc.script:3550-3552). Нужны только ресурсные группы
//!   ([`data::patterns::RESOURCE_GROUPS`]);
//! * **объекты** — секции `pattern.lib` с этими именами: `Width`, `Height` и
//!   `Objects[*]` с `BaseName` и `Position.X/Z`. Позиции — дробные тайлы от
//!   центра штампа, здесь округляются до тысячных тайла;
//! * **маска занятости** — первые `8 + w*h` байт двоичного `<имя>.pattern`:
//!   `uint32 w`, `uint32 h`, дальше по байту на клетку. Размер файла — чистая
//!   функция `8 + 4·w·h + 54·(w-1)·(h-1)` (`match-map.md` §3.3), остальное
//!   (тайлы и высоты) нам не нужно.
//!
//! Классификация объекта в ресурс — буквальная транскрипция
//! `env/env.inc/initial.inc:47-68`; см. [`classify`].

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{Context, Result};
use data::patterns::{
    GroupEntry, HeightField, PatternDb, Stamp, StampGroup, StampMatrix, StampObject, StampWater,
    CACHE_VERSION, FREQ_MICRO, HEIGHT_ONE_BITS, MILLI_TILE, RESOURCE_GROUPS, STAMP_STONE,
    STAMP_WOOD,
};

/// Умолчания ключей `HeightField*`, которые подставляет движок, когда ключа в
/// записи нет (`cossacks.exe` FUN_0075c388 @0x0075c388: третий аргумент
/// читалок — `HeightFieldStand` 1, `Replace` 0, `SmoothOffset` 2, масштабы
/// 1.0).
fn default_height_field() -> HeightField {
    HeightField {
        stand: true,
        replace: false,
        replace_for_water: false,
        scale_bits: HEIGHT_ONE_BITS,
        terrain_scale_bits: HEIGHT_ONE_BITS,
        min_bits: 0,
        offset_bits: 0,
        smooth: false,
        smooth_radius: 0,
        smooth_factor: 0,
        smooth_offset: 2,
        heights: Vec::new(),
    }
}

/// Вид ресурса объекта окружения по его `BaseName` —
/// `env/env.inc/initial.inc:47-68`.
///
/// Порядок проверок в оригинале жёсткий, и подстроки в нём именно такие:
///
/// ```text
/// case basename of
///    'field'                            : food
///    'minegold','minegolds'             : gold      (и mineiron/minecoal)
///    else
///       if (StrExists('stones') or StrExists('rocks')) and not StrExists('sea')
///          -> stone
///       else if StrExists('broken') or StrExists('leaftree'|'spruce'|'fir'|
///                                                'burch'|'pine'|'oak'|'drytree')
///          -> wood
///       else if (StrExists('palm') and not StrExists('palmsmall'))
///               or StrExists('desert')
///          -> wood
///       else коллизия выключается — объект вообще не ресурс
/// ```
///
/// Обрати внимание на `'broken'` в ветке дерева: в живом коде отрицание
/// закомментировано (`if ({not }StrExists(basename,'broken')) or ...`), то есть
/// сломанное дерево — ТОЖЕ дерево. Транскрибируется как есть.
///
/// Возвращает [`STAMP_WOOD`]/[`STAMP_STONE`] либо `None` для декора и залежей
/// (залежи ставит `SetupMines`, они в этих группах не встречаются).
pub fn classify(basename: &str) -> Option<u8> {
    let b = basename.to_ascii_lowercase();
    if b == "field"
        || b.starts_with("minegold")
        || b.starts_with("mineiron")
        || b.starts_with("minecoal")
    {
        return None;
    }
    if (b.contains("stones") || b.contains("rocks")) && !b.contains("sea") {
        return Some(STAMP_STONE);
    }
    const TREES: [&str; 7] = [
        "leaftree", "spruce", "fir", "burch", "pine", "oak", "drytree",
    ];
    if b.contains("broken") || TREES.iter().any(|t| b.contains(t)) {
        return Some(STAMP_WOOD);
    }
    if (b.contains("palm") && !b.contains("palmsmall")) || b.contains("desert") {
        return Some(STAMP_WOOD);
    }
    None
}

/// Каталог штампов ресурсных групп из Steam-копии.
pub fn read(game: &Path) -> Result<PatternDb> {
    let cfg = game
        .join("data")
        .join("game")
        .join("var")
        .join("generator.cfg");
    let raw = std::fs::read(&cfg).with_context(|| format!("чтение {}", cfg.display()))?;
    // Ресурсные группы плюс группы ЗАЛЕЖЕЙ: у последних ресурсных объектов
    // нет вовсе (воронка и декор классификацию не проходят), но генератору
    // нужны их имена, частоты и маска 8×10 — залежь у оригинала ставится
    // штампом целиком, а не одной воронкой (`dogenerate.inc:546-553`).
    let wanted_groups: Vec<&str> = RESOURCE_GROUPS
        .iter()
        .chain(data::patterns::MINE_GROUPS.iter())
        // Группы РЕЛЬЕФА (dogenerate.inc:1757-1765): ресурсных объектов у
        // части из них нет вовсе, зато есть поле высот и печёная коллизия —
        // ради них штамп и берётся (N-K86).
        .chain(data::patterns::RELIEF_GROUPS.iter())
        // Пустыня (`gen.season = 3`, N-K133): те же три пласта своими именами
        // (`dogenerate.inc:552-553`, `:733-741`, `:1747-1753`, `:1803-1832`).
        // Часть имён в поставке битая — `filter_map` ниже выкидывает их сам, и
        // группа приезжает ПУСТОЙ; так же молчит и оригинал (§3.8 спеки).
        .chain(data::patterns::DESERT_MINE_GROUPS.iter())
        .chain(data::patterns::DESERT_RESOURCE_GROUPS.iter())
        .chain(data::patterns::DESERT_RELIEF_GROUPS.iter())
        .copied()
        .collect();
    let groups = parse_groups(&String::from_utf8_lossy(&raw), &wanted_groups);
    anyhow::ensure!(
        !groups.is_empty(),
        "в {} не нашлось ни одной ресурсной группы",
        cfg.display()
    );

    let wanted: BTreeSet<String> = groups
        .iter()
        .flat_map(|(_, list)| list.iter().map(|(n, _)| n.clone()))
        .collect();
    let lib = game.join("data").join("pattern").join("pattern.lib");
    let raw = std::fs::read(&lib).with_context(|| format!("чтение {}", lib.display()))?;
    let mut stamps = parse_lib(&String::from_utf8_lossy(&raw), &wanted);

    // Маска занятости, поле высот и печёная коллизия — из двоичного соседа.
    for (name, stamp) in stamps.iter_mut() {
        let path = game
            .join("data")
            .join("pattern")
            .join(format!("{name}.pattern"));
        if let Some(file) = read_pattern(&path) {
            // Габарит обязан совпасть с заголовком секции: иначе штамп и его
            // занятость разъедутся, и молчать об этом нельзя.
            anyhow::ensure!(
                file.w == stamp.width && file.h == stamp.height,
                "{name}: файл {}x{} против {}x{} в pattern.lib",
                file.w,
                file.h,
                stamp.width,
                stamp.height
            );
            stamp.mask = file.mask;
            stamp.collision = file.collision;
            if let Some(hf) = stamp.height_field.as_mut() {
                hf.heights = file.heights;
            }
        }
        // Записи без файла поле высот не ставят: пустой массив высот молча
        // положил бы нули на всю площадь штампа.
        if stamp
            .height_field
            .as_ref()
            .is_some_and(|h| h.heights.is_empty())
        {
            stamp.height_field = None;
        }
    }

    // Индексы штампов — по порядку имён (детерминированно: BTreeMap).
    let order: Vec<String> = stamps.keys().cloned().collect();
    let index: BTreeMap<&str, u32> = order
        .iter()
        .enumerate()
        .map(|(i, n)| (n.as_str(), i as u32))
        .collect();
    let db = PatternDb {
        version: CACHE_VERSION,
        groups: groups
            .into_iter()
            .map(|(name, list)| StampGroup {
                name,
                entries: list
                    .into_iter()
                    .filter_map(|(pat, freq)| {
                        index.get(pat.as_str()).map(|i| GroupEntry {
                            stamp: *i,
                            freq_micro: freq,
                        })
                    })
                    .collect(),
            })
            .collect(),
        stamps: order
            .iter()
            .map(|n| stamps.remove(n).expect("имя из того же набора"))
            .collect(),
    };
    Ok(db)
}

/// Секция `Patterns` конфига генератора: `имя группы -> [(паттерн, freq)]`.
/// Берутся только группы из `wanted`, порядок записей — файла.
///
/// Запись списка закрывается ОТЛОЖЕННО: `Freq` идёт ПОСЛЕ `Pattern`, поэтому
/// накопленная пара кладётся в список на следующем `Pattern`, на смене группы
/// и в конце файла.
///
/// **Побеждает ПЕРВОЕ определение группы.** В поставке `plain_medium` объявлен
/// дважды: `generator.cfg:288` — БОЕВОЙ список из 24 паттернов
/// `k_small_plain_*`, и `:1762` — семь пустынных `desert_plain_*` внутри
/// пустынного блока, между `desert_plain_small` и `desert_plain_big`, где явно
/// должно было стоять `desert_plain_medium`. Это описка GSC: слить второй
/// список с первым значит подмешать пустыню в летнюю карту.
/// `_misc_SelectPatternListParser` ищет по имени
/// линейно и отдаёт первое совпадение (misc.script:3556-3570), поэтому второй
/// список мёртв — здесь он так же игнорируется.
pub fn parse_groups(raw: &str, wanted: &[&str]) -> Vec<(String, Vec<(String, i64)>)> {
    let mut out: Vec<(String, Vec<(String, i64)>)> = Vec::new();
    let mut cur: Option<String> = None;
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut pending: Option<(String, i64)> = None;
    fn flush(
        cur: &Option<String>,
        pending: &mut Option<(String, i64)>,
        out: &mut Vec<(String, Vec<(String, i64)>)>,
    ) {
        let (Some(name), Some(p)) = (cur.as_ref(), pending.take()) else {
            return;
        };
        match out.iter_mut().find(|(n, _)| n == name) {
            Some((_, list)) => list.push(p),
            None => out.push((name.clone(), vec![p])),
        }
    }
    for line in raw.lines() {
        let Some((key, value)) = line.trim().split_once('=') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        match key {
            "Name" => {
                flush(&cur, &mut pending, &mut out);
                cur = (wanted.contains(&value) && seen.insert(value.to_string()))
                    .then(|| value.to_string());
            }
            "Pattern" => {
                flush(&cur, &mut pending, &mut out);
                if cur.is_some() {
                    // Умолчание `Freq = 1` (misc.script:3550-3552).
                    pending = Some((value.to_string(), FREQ_MICRO));
                }
            }
            "Freq" => {
                if let Some(p) = pending.as_mut() {
                    // Миллионные, а не тысячные (N-K134): `0.5625` поставки
                    // в тысячных резалось до `0.562`.
                    p.1 = parse_fixed(value, FREQ_MICRO);
                }
            }
            _ => {}
        }
    }
    flush(&cur, &mut pending, &mut out);
    out
}

/// `1`, `0`, `0.5` → тысячные.
fn parse_milli(v: &str) -> i64 {
    parse_fixed(v, MILLI_TILE)
}

/// Десятичная строка → целое в единицах `unit` (степень десяти), без float:
/// дробная часть усекается до `log10(unit)` знаков.
fn parse_fixed(v: &str, unit: i64) -> i64 {
    let digits = unit.ilog10() as usize;
    let (int, frac) = v.split_once('.').unwrap_or((v, ""));
    let sign = if int.starts_with('-') { -1 } else { 1 };
    let int: i64 = int.trim_start_matches('-').parse().unwrap_or(0);
    let mut f = frac
        .chars()
        .filter(|c| c.is_ascii_digit())
        .collect::<String>();
    f.truncate(digits);
    while f.len() < digits {
        f.push('0');
    }
    sign * (int * unit + f.parse::<i64>().unwrap_or(0))
}

/// Шапка штампа. Умолчания GameObjectsStand, ObjectsScale, IgnoreMatrix
/// по 0x75c402, 0x75c4bc и 0x75c5af (N-K137 §3.1).
struct Placement {
    stand: bool,
    scale: f64,
    ignore_matrix: bool,
}

impl Default for Placement {
    fn default() -> Self {
        Self {
            stand: true,
            scale: 1.0,
            ignore_matrix: false,
        }
    }
}

#[derive(Default)]
struct Object<'a> {
    base: &'a str,
    pos: (i64, i64),
    scaling: [Option<f64>; 3],
    up: [Option<f64>; 3],
    direction: [Option<f64>; 3],
}

impl Object<'_> {
    fn matrix(&self, placement: &Placement) -> Option<StampMatrix> {
        if placement.ignore_matrix {
            return None;
        }
        // pattern.lib:338482–338506. Все три оси масштабируются при
        // установке объекта, до коррекций скрипта (0x75bd15–51).
        let [x, y, z] = self.scaling;
        let [dx, dy, dz] = self.direction;
        let [ux, uy, uz] = self.up;
        Some(StampMatrix {
            scaling: [x?, y?, z?].map(|v| height_bits(v * placement.scale)),
            direction: [dx?, dy?, dz?].map(height_bits),
            up: [ux?, uy?, uz?].map(height_bits),
        })
    }
}

/// N-K136. Разбор блока Waters отделён от Objects, чтобы Position поля
/// не подменяла позицию последнего дерева. Размер всех полей в desert_lake
/// равен 2×2 (pattern.lib:1068879–1068889 и далее). Name при размещении
/// присваивается готовому полю, его координаты не участвуют (0x75c11f–c14a).
fn read_waters<'a>(lines: &mut impl Iterator<Item = &'a str>, out: &mut Vec<StampWater>) {
    let mut depth = 0;
    let mut size = [None; 2];
    let mut pos = [None; 3];
    let mut position = false;
    for line in lines {
        if let Some(name) = line.strip_suffix(" : struct.begin") {
            depth += 1;
            if depth == 1 {
                size = [None; 2];
                pos = [None; 3];
            }
            position = depth == 2 && name == "Position";
        } else if line == "struct.end" {
            if depth == 0 {
                return;
            }
            depth -= 1;
            position = false;
            if depth == 0 && size == [Some(2); 2] {
                if let [Some(x_bits), Some(y_bits), Some(z_bits)] = pos {
                    out.push(StampWater {
                        x_bits,
                        y_bits,
                        z_bits,
                    });
                }
            }
        } else if let Some((key, value)) = line.split_once('=') {
            let value = value.trim();
            match key.trim() {
                "Width" if depth == 1 => size[0] = value.parse::<u32>().ok(),
                "Height" if depth == 1 => size[1] = value.parse::<u32>().ok(),
                axis @ ("X" | "Y" | "Z") if position => {
                    let i = usize::from(axis.as_bytes()[0] - b'X');
                    pos[i] = value
                        .parse::<f32>()
                        .ok()
                        .filter(|v| v.is_finite())
                        .map(|v| height_bits(f64::from(v)));
                }
                _ => {}
            }
        }
    }
}

/// Секции `pattern.lib` с именами из `wanted` → штампы (без маски).
pub fn parse_lib(raw: &str, wanted: &BTreeSet<String>) -> BTreeMap<String, Stamp> {
    let mut out: BTreeMap<String, Stamp> = BTreeMap::new();
    let mut cur: Option<Stamp> = None;
    let mut placement = Placement::default();
    let mut object = Object::default();
    let mut vector = "";
    // Габарит штампа лежит ТОЛЬКО в шапке секции, до первого вложенного
    // `struct.begin`. Ниже те же ключи `Width`/`Height` встречаются ещё раз —
    // у клеток воды: `desert_lake_1` носит 41x38 в шапке и 91 запись
    // `Waters : struct.begin` с `Width = 2` (`pattern.lib:1066348` и
    // `:1068882`). Без этого флага штамп «сжимался» до 2x2, и проверка
    // габарита против `<имя>.pattern` валила сборку кэша.
    let mut in_header = false;
    let mut lines = raw.lines().map(str::trim);
    while let Some(line) = lines.next() {
        if line == "section.begin" {
            cur = None;
            object = Object::default();
            placement = Placement::default();
            vector = "";
            continue;
        }
        if line == "section.end" {
            if let Some(mut s) = cur.take() {
                push(&mut s, &object, &placement);
                out.insert(s.name.clone(), s);
            }
            continue;
        }
        let Some(s) = cur.as_mut() else {
            if let Some(name) = line.strip_prefix("Name = ") {
                let name = name.trim();
                if wanted.contains(name) {
                    cur = Some(Stamp {
                        name: name.to_string(),
                        // `CollisionStand` в поставке не пишется у части
                        // записей, а умолчание движка — `True`.
                        collision_stand: true,
                        height_field: Some(default_height_field()),
                        ..Stamp::default()
                    });
                    in_header = true;
                }
            }
            continue;
        };
        if line == "Waters : struct.begin" {
            in_header = false;
            vector = "";
            read_waters(&mut lines, &mut s.waters);
            continue;
        }
        if line == "[*] : struct.begin" {
            push(s, &object, &placement);
            object = Object::default();
            vector = "";
            in_header = false;
            continue;
        }
        if let Some(head) = line.strip_suffix(" : struct.begin") {
            vector = head;
            in_header = false;
            continue;
        }
        if line == "struct.end" {
            vector = "";
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        match key {
            "Width" if in_header => s.width = value.parse().unwrap_or(0),
            "Height" if in_header => s.height = value.parse().unwrap_or(0),
            "BaseName" => object.base = value,
            "X" if vector == "Position" => object.pos.0 = parse_milli(value),
            "Z" if vector == "Position" => object.pos.1 = parse_milli(value),
            "X" | "Y" | "Z" => {
                let components = match vector {
                    "Scaling" => &mut object.scaling,
                    "Direction" => &mut object.direction,
                    "Up" => &mut object.up,
                    _ => continue,
                };
                let index = usize::from(key.as_bytes()[0] - b'X');
                components[index] = value.parse::<f64>().ok().filter(|v| v.is_finite());
            }
            "CollisionStand" if in_header => s.collision_stand = parse_bool(value, true),
            "GameObjectsStand" if in_header => placement.stand = parse_bool(value, true),
            "ObjectsScale" if in_header => {
                placement.scale = value
                    .parse::<f64>()
                    .ok()
                    .filter(|v| v.is_finite())
                    .unwrap_or(1.0)
            }
            "IgnoreMatrix" if in_header => placement.ignore_matrix = parse_bool(value, false),
            _ => {}
        }
        // Ключи `HeightField*` живут только в шапке секции, до `Objects`;
        // `in_header` разводит их с координатами объекта. Умолчания
        // выставлены заранее — те, что подставляет движок при чтении записи
        // (`cossacks.exe` FUN_0075c388 @0x0075c388).
        if !in_header {
            continue;
        }
        let Some(hf) = s.height_field.as_mut() else {
            continue;
        };
        match key {
            "HeightFieldStand" => hf.stand = parse_bool(value, true),
            "HeightFieldReplace" => hf.replace = parse_bool(value, false),
            "HeightFieldReplaceForWater" => hf.replace_for_water = parse_bool(value, false),
            // Масштабы читаются ПОЛНЫМ числом, не тысячными: в поставке
            // записано `HeightFieldScale = 0.649999976158142` (`hil1`,
            // `pattern.lib:33094`), и усечение до трёх знаков уводит высоту
            // холма на 0.004 тайла — а это state-hash.
            "HeightFieldScale" => hf.scale_bits = parse_height_bits(value),
            "TerrainScale" => hf.terrain_scale_bits = parse_height_bits(value),
            "HeightFieldMin" => hf.min_bits = parse_height_bits(value),
            "HeightFieldOffset" => hf.offset_bits = parse_height_bits(value),
            "HeightFieldSmooth" => hf.smooth = parse_bool(value, false),
            "HeightFieldSmoothRadius" => hf.smooth_radius = value.parse().unwrap_or(0),
            "HeightFieldSmoothFactor" => hf.smooth_factor = value.parse().unwrap_or(0),
            "HeightFieldSmoothOffset" => hf.smooth_offset = value.parse().unwrap_or(2),
            _ => {}
        }
    }
    out
}

/// Объект штампа в кэш. Кроме вида ресурса запоминается ПОРОДА — индекс
/// [`data::patterns::ENV_ART`]: `pine1` и `spruce1` для ядра оба «дерево», но
/// рисуются разными мешами, и без породы лес выходит из одной сосны (баги
/// владельца 11 и 12).
///
/// В кэш идёт и ДЕКОР ([`data::patterns::STAMP_DECOR`]) — подорожник, ромашка,
/// кустик, папоротник: классификацию `initial.inc:47-68` он не проходит и
/// ресурсом не становится, но это 45 % содержимого штампов, и без него земля
/// выходит голой (баг владельца 15). Не идут только два «служебных» имени:
/// клетка поля `field` и воронка залежи `minegold`/`mineiron`/`minecoal` — их
/// ставит не штамп, а `SetupMines` и посев, и у клиента для них свой путь.
fn push(s: &mut Stamp, object: &Object<'_>, placement: &Placement) {
    let base = object.base;
    if !placement.stand || base.is_empty() || is_special(base) {
        return;
    }
    let kind = classify(base).unwrap_or(data::patterns::STAMP_DECOR);
    s.objects.push(StampObject {
        kind,
        art: data::patterns::art_index(base),
        x: object.pos.0 as i32,
        z: object.pos.1 as i32,
        matrix: object.matrix(placement),
    });
}

/// Клетка поля и воронка залежи: в штампе они есть, но ставит их не штамп.
fn is_special(base: &str) -> bool {
    let b = base.to_ascii_lowercase();
    b == "field"
        || b.starts_with("minegold")
        || b.starts_with("mineiron")
        || b.starts_with("minecoal")
}

/// Разобранный двоичный `<имя>.pattern`.
pub struct PatternFile {
    /// Вершин по X и по Z (те же `Width`/`Height`, что в `pattern.lib`).
    pub w: u32,
    pub h: u32,
    /// Маска занятости по ТАЙЛАМ, `(w-1)·(h-1)` байт.
    pub mask: Vec<u8>,
    /// Сырое поле высот по вершинам, `w·h` значений в битах `Fx`.
    pub heights: Vec<i64>,
    /// Печёная коллизия: 4 байта на тайл, нормализованные к
    /// `0`/[`data::patterns::STAMP_COLLISION_TAG`].
    pub collision: Vec<u8>,
}

/// Двоичный `<имя>.pattern` целиком (`docs/spec/terrain-relief.md` §3.3):
///
/// ```text
/// 0        i32 W            вершин по X
/// 4        i32 H            вершин по Z
/// 8        T   байт         маска занятости, T = (W-1)*(H-1) ТАЙЛОВ
/// 8+T      4·W·H            поле высот, f32 ПО ВЕРШИНАМ, построчно
/// 8+T+4WH  24·T             запись тайла (4×u8 + i32 индекс + 4×f32)
/// 8+25T+4WH  16·T           КОЛЛИЗИЯ: 4×i32 на тайл (порядок colind)
/// 8+41T+4WH  13·T           хвост, не разобран
/// ```
///
/// Размер файла — чистая функция `8 + 54·T + 4·W·H`, точная на всех 711
/// файлах поставки; несовпадение размера значит, что раскладка другая, и
/// молчать об этом нельзя — такой файл отбрасывается целиком.
fn read_pattern(path: &Path) -> Option<PatternFile> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() < 8 {
        return None;
    }
    let w = u32::from_le_bytes(bytes[0..4].try_into().ok()?);
    let h = u32::from_le_bytes(bytes[4..8].try_into().ok()?);
    if w < 2 || h < 2 {
        return None;
    }
    let (wu, hu) = (w as usize, h as usize);
    let tiles = (wu - 1).checked_mul(hu - 1)?;
    let verts = wu.checked_mul(hu)?;
    if bytes.len() != 8 + 54 * tiles + 4 * verts {
        return None;
    }
    let mask = bytes[8..8 + tiles].to_vec();
    let hoff = 8 + tiles;
    let heights = (0..verts)
        .map(|i| {
            let raw = f32::from_le_bytes(
                bytes[hoff + i * 4..hoff + i * 4 + 4]
                    .try_into()
                    .expect("4 байта f32"),
            );
            height_bits(raw as f64)
        })
        .collect();
    let coff = 8 + 25 * tiles + 4 * verts;
    let collision = (0..tiles * data::patterns::STAMP_COLLISION_PER_TILE)
        .map(|i| {
            let tag = i32::from_le_bytes(
                bytes[coff + i * 4..coff + i * 4 + 4]
                    .try_into()
                    .expect("4 байта i32"),
            );
            // Решение владельца «Рельеф-4» (`docs/port/tz-2026-08-14.md:67`):
            // 100, 99, 200 и мусор редактора нормализуются к одному тегу.
            // Все они больше и порога пути (70), и порога топологии (90),
            // поэтому ведут себя как 101 (`terrain-relief.md` §3.3).
            if tag == 0 {
                0
            } else {
                data::patterns::STAMP_COLLISION_TAG
            }
        })
        .collect();
    Some(PatternFile {
        w,
        h,
        mask,
        heights,
        collision,
    })
}

/// Высота из файла в БИТЫ `Fx` (Q32.32) — единственная точка перевода float в
/// целое во всём пласте рельефа.
fn height_bits(v: f64) -> i64 {
    let scaled = v * (1i64 << data::patterns::HEIGHT_FRAC_BITS) as f64;
    scaled.round() as i64
}

/// Число из `pattern.lib` в биты `Fx`.
fn parse_height_bits(v: &str) -> i64 {
    height_bits(v.trim().parse::<f64>().unwrap_or(0.0))
}

/// `True`/`False` из `pattern.lib`; всё прочее — `default`.
fn parse_bool(v: &str, default: bool) -> bool {
    match v.trim() {
        "True" | "true" | "1" => true,
        "False" | "false" | "0" => false,
        _ => default,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Классификация — та же, что у движка: подстроки, а не полный список имён.
    #[test]
    fn classification_follows_initial_inc() {
        assert_eq!(classify("stones"), Some(STAMP_STONE));
        assert_eq!(classify("smallstones"), Some(STAMP_STONE));
        assert_eq!(classify("rocks2"), Some(STAMP_STONE));
        // `sea` снимает камень (`seastones` — декор берега).
        assert_eq!(classify("seastones"), None);
        assert_eq!(classify("pine1"), Some(STAMP_WOOD));
        assert_eq!(classify("firsmall1"), Some(STAMP_WOOD));
        assert_eq!(classify("spruce3"), Some(STAMP_WOOD));
        assert_eq!(classify("leaftree2"), Some(STAMP_WOOD));
        // «Сломанное» дерево — тоже дерево: `not` в оригинале закомментирован.
        assert_eq!(classify("brokentree"), Some(STAMP_WOOD));
        // Декор ресурсом не считается.
        assert_eq!(classify("bushes"), None);
        assert_eq!(classify("plantain.3"), None);
        // Залежи в ресурсные группы не входят и в кэш не идут.
        assert_eq!(classify("minegold"), None);
    }

    const CFG: &str = "\
   Patterns : struct.begin
      [*] : struct.begin
         Name = stones
         PatternList : struct.begin
            [*] : struct.begin
               Pattern = d_stn_0
               Freq = 0
            struct.end
            [*] : struct.begin
               Pattern = d_stn_1
               Freq = 1
            struct.end
            [*] : struct.begin
               Pattern = d_stn_2
            struct.end
         struct.end
      struct.end
      [*] : struct.begin
         Name = mng
         PatternList : struct.begin
            [*] : struct.begin
               Pattern = mng_1
               Freq = 1
            struct.end
         struct.end
      struct.end
      [*] : struct.begin
         Name = stones
         PatternList : struct.begin
            [*] : struct.begin
               Pattern = dubl_ne_dolzhen_popast
               Freq = 1
            struct.end
         struct.end
      struct.end
   struct.end
";

    #[test]
    fn groups_keep_order_and_default_freq() {
        let got = parse_groups(CFG, &["stones"]);
        assert_eq!(got.len(), 1, "чужие группы не берутся");
        let (name, list) = &got[0];
        assert_eq!(name, "stones");
        assert_eq!(
            list,
            &vec![
                ("d_stn_0".into(), 0),
                ("d_stn_1".into(), FREQ_MICRO),
                // Freq не указан — умолчание 1 (misc.script:3550-3552).
                ("d_stn_2".into(), FREQ_MICRO),
            ],
            "последняя запись списка не должна теряться; \
             второе определение группы (описка GSC в plain_medium) игнорируется"
        );
    }

    const LIB: &str = "\
section.begin
   Name = chuzhoi
   Width = 4
   Height = 4
   Objects : struct.begin
      [*] : struct.begin
         RaceName = env
         BaseName = pine1
      struct.end
   struct.end
section.end

section.begin
   Name = d_stn_1
   Width = 20
   Height = 18
   Objects : struct.begin
      [*] : struct.begin
         RaceName = env
         BaseName = bushes
         Position : struct.begin
            X = 1.5
            Y = 0
            Z = -2.25
            W = 1
         struct.end
         Scaling : struct.begin
            X = 0.5
         struct.end
      struct.end
      [*] : struct.begin
         RaceName = env
         BaseName = stones
         Position : struct.begin
            X = -3.125
            Y = 0
            Z = 4.5
            W = 1
         struct.end
      struct.end
      [*] : struct.begin
         RaceName = env
         BaseName = pine1
         Position : struct.begin
            X = 0.5
            Y = 0
            Z = 0.25
            W = 1
         struct.end
      struct.end
   struct.end
section.end
";

    #[test]
    fn lib_takes_only_resource_objects_of_wanted_sections() {
        let wanted: BTreeSet<String> = ["d_stn_1".to_string()].into_iter().collect();
        let got = parse_lib(LIB, &wanted);
        assert_eq!(got.len(), 1, "чужая секция не берётся");
        let s = &got["d_stn_1"];
        assert_eq!((s.width, s.height), (20, 18));
        // Все три объекта на месте: куст — ДЕКОР, а не мусор, и последний
        // объект секции не теряется (он закрывается по `section.end`).
        assert_eq!(s.objects.len(), 3);
        assert_eq!(s.stones(), 1);
        assert_eq!(s.trees(), 1);
        assert_eq!(s.decor(), 1);
        assert_eq!((s.objects[0].x, s.objects[0].z), (1500, -2250));
        assert_eq!((s.objects[1].x, s.objects[1].z), (-3125, 4500));
        assert_eq!((s.objects[2].x, s.objects[2].z), (500, 250));
        // Порода едет вместе с видом.
        assert_eq!(data::patterns::art_base(s.objects[0].art), Some("bushes"));
        assert_eq!(data::patterns::art_base(s.objects[1].art), Some("stones"));
        assert_eq!(data::patterns::art_base(s.objects[2].art), Some("pine1"));
    }

    /// `HeightFieldScale` читается ПОЛНЫМ числом, а не тысячными.
    ///
    /// Планка `data`, допуск ноль: у `hil1` в поставке записано
    /// `HeightFieldScale = 0.649999976158142` (`pattern.lib:33094`), и
    /// усечение до `0.649` уводит вершину холма с 2.50985 на 2.50598 тайла —
    /// в высоты карты и в state-hash. Умолчание (ключа в записи нет) — `1.0`
    /// (`cossacks.exe` FUN_0075c388 @0x0075c388).
    #[test]
    fn height_field_scale_keeps_every_digit() {
        const RAW: &str = "section.begin
   Name = hil1
   Width = 25
   Height = 41
   HeightFieldScale = 0.649999976158142
   TerrainScale = 1
section.end
";
        let wanted: BTreeSet<String> = ["hil1".to_string()].into_iter().collect();
        let got = parse_lib(RAW, &wanted);
        let hf = got["hil1"].height_field.as_ref().expect("поле высот");
        assert_eq!(hf.scale_bits, 2_791_728_640, "0.649999976158142 в битах Fx");
        assert_eq!(hf.terrain_scale_bits, data::patterns::HEIGHT_ONE_BITS);
        // Тысячные дали бы 0.649 — вот та самая разница, ради которой тест.
        assert_eq!(parse_milli("0.649999976158142"), 649, "усечение круга 1");
        let milli_bits = 649 * data::patterns::HEIGHT_ONE_BITS / 1000;
        assert_ne!(hf.scale_bits, milli_bits);
    }

    #[test]
    fn waters_keep_local_positions_separate_from_objects_and_names() {
        let raw = "section.begin
Name = sample
Width = 5
Height = 4
Objects : struct.begin
[*] : struct.begin
BaseName = pine1
Position : struct.begin
X = 1
Z = -1
struct.end
struct.end
struct.end
Waters : struct.begin
[*] : struct.begin
Name = x99y72
Width = 2
Height = 2
Position : struct.begin
X = -1.5
Y = -0.75
Z = 0.5
struct.end
struct.end
struct.end
section.end";
        let db = parse_lib(raw, &BTreeSet::from(["sample".into()]));
        let stamp = &db["sample"];
        assert_eq!((stamp.width, stamp.height), (5, 4));
        assert_eq!((stamp.objects[0].x, stamp.objects[0].z), (1000, -1000));
        assert_eq!(
            stamp.waters,
            [StampWater {
                x_bits: -3 * HEIGHT_ONE_BITS / 2,
                y_bits: -3 * HEIGHT_ONE_BITS / 4,
                z_bits: HEIGHT_ONE_BITS / 2,
            }]
        );
    }

    #[test]
    fn desert_lake_fields_match_all_twelve_sections() {
        let path = std::env::var_os("COSSACKS3_DIR").map(std::path::PathBuf::from);
        let game = path
            .as_deref()
            .unwrap_or(Path::new(r"D:\SteamLibrary\steamapps\common\Cossacks 3"));
        if path.is_none() && !game.join("data/pattern/pattern.lib").exists() {
            return;
        }
        let db = read(game).unwrap();
        let group = db.group("desert_lake").unwrap();
        // generator.cfg:2314–2361, pattern.lib:1068879–1087546.
        let counts = [91, 57, 86, 82, 50, 29, 60, 85, 51, 29, 55, 54];
        assert_eq!(group.entries.len(), counts.len());
        for (i, (entry, count)) in group.entries.iter().zip(counts).enumerate() {
            let s = db.stamp(entry.stamp).unwrap();
            assert_eq!(s.name, format!("desert_lake_{}", i + 1));
            assert_eq!(s.waters.len(), count);
            assert!(s.waters.iter().all(|w| w.y_bits == -3_582_002_688));
            assert!(s.height_field.as_ref().unwrap().stand);
        }
        // Position в pattern.lib:1068884–1068888. Имя x24y39 не задаёт центр.
        let first = &db.stamp(group.entries[0].stamp).unwrap().waters[0];
        assert_eq!(first.x_bits, -3 * HEIGHT_ONE_BITS);
        assert_eq!(first.z_bits, 19 * HEIGHT_ONE_BITS / 2);
    }

    /// Ни одна порода живой `pattern.lib` не должна оказаться незнакомой
    /// таблице [`data::patterns::ENV_ART`]: неизвестная порода тихо
    /// вырождается в фолбэк клиента (сосна вместо ели), и заметить это на
    /// глаз нельзя. Без Steam-копии тест пропускается.
    #[test]
    fn real_pattern_lib_has_no_unknown_species() {
        let game = std::path::Path::new(r"D:\SteamLibrary\steamapps\common\Cossacks 3");
        if !game
            .join("data")
            .join("pattern")
            .join("pattern.lib")
            .exists()
        {
            eprintln!("skip: нет Steam-копии игры");
            return;
        }
        let db = read(game).expect("чтение штампов");
        let mut unknown: BTreeSet<String> = BTreeSet::new();
        let mut total = 0usize;
        for s in &db.stamps {
            for o in &s.objects {
                total += 1;
                if o.art == 0 {
                    unknown.insert(format!("{} в {}", o.kind, s.name));
                }
            }
        }
        assert!(total > 1000, "штампы пусты: разобрано {total} объектов");
        // Декор — не меньше трети содержимого: он и есть «детали травы».
        let decor = db
            .stamps
            .iter()
            .flat_map(|s| s.objects.iter())
            .filter(|o| o.kind == data::patterns::STAMP_DECOR)
            .count();
        assert!(decor * 3 > total, "декора {decor} из {total} объектов");
        assert!(
            unknown.is_empty(),
            "породы вне ENV_ART: {unknown:?} (пересобрать таблицу)"
        );
        // Вид ресурса таблицы обязан сходиться с `classify`.
        for s in &db.stamps {
            for o in &s.objects {
                assert_eq!(
                    data::patterns::art_kind(o.art),
                    o.kind,
                    "порода {:?} и classify разошлись",
                    data::patterns::art_base(o.art)
                );
            }
        }
    }

    #[test]
    fn milli_parses_sign_and_truncates() {
        assert_eq!(parse_milli("1"), 1000);
        assert_eq!(parse_milli("0"), 0);
        assert_eq!(parse_milli("-3.125"), -3125);
        assert_eq!(parse_milli("2.271697998046875"), 2271);
        // N-K134: `Freq` — в миллионных, шестнадцатые поставки точны.
        assert_eq!(parse_fixed("0.5625", FREQ_MICRO), 562_500);
        assert_eq!(parse_fixed("5.0625", FREQ_MICRO), 5_062_500);
        assert_eq!(parse_fixed("1000", FREQ_MICRO), 1_000_000_000);
    }

    #[test]
    fn stamp_vectors_are_local_to_one_object_and_one_header() {
        let section = |name: &str, header: &str| {
            format!(
                "section.begin
Name = {name}
{header}
[*] : struct.begin
BaseName = pine1
Scaling : struct.begin
X = 0.375
Y = 0.5
Z = 0.125
struct.end
Direction : struct.begin
X = 0
Y = 0.75
Z = -0.25
struct.end
Up : struct.begin
X = 0.25
Y = -0.5
Z = 0
struct.end
struct.end
[*] : struct.begin
BaseName = pine1
Scaling : struct.begin
X = 1
Y = 1
struct.end
struct.end
section.end
"
            )
        };
        let raw = section("scaled", "ObjectsScale = 2")
            + &section("ignored", "IgnoreMatrix = True")
            + &section("off", "GameObjectsStand = False")
            + &section("plain", "");
        let wanted = ["scaled", "ignored", "off", "plain"].map(str::to_owned);
        let db = parse_lib(&raw, &wanted.into());
        let m = db["scaled"].objects[0].matrix.unwrap();
        assert_eq!(m.scaling, [0.75, 1.0, 0.25].map(height_bits));
        assert_eq!(m.direction, [0.0, 0.75, -0.25].map(height_bits));
        assert_eq!(m.up, [0.25, -0.5, 0.0].map(height_bits));
        assert_eq!(db["scaled"].objects[1].matrix, None);
        assert_eq!(db["ignored"].objects[0].matrix, None);
        assert!(db["off"].objects.is_empty());
        assert_eq!(
            db["plain"].objects[0].matrix.unwrap().scaling,
            [0.375, 0.5, 0.125].map(height_bits)
        );
    }

    #[test]
    fn real_stamp_matrices_match_each_mountain_instance() {
        let game = Path::new(r"D:\SteamLibrary\steamapps\common\Cossacks 3");
        let file = game.join("data/pattern/pattern.lib");
        if !file.exists() {
            eprintln!("skip: нет Steam-копии игры");
            return;
        }
        let bytes = std::fs::read(file).unwrap();
        let raw = String::from_utf8_lossy(&bytes);
        let db = read(game).unwrap();
        // Читаем независимо по порядку строк шаблона (pattern.lib:338482–338506).
        // N-K137 §4: две группы генератора, а не все i_mnt_* в каталоге.
        let mut counts = [0; 2];
        let sections: BTreeMap<_, _> = raw
            .split("section.begin")
            .filter_map(|s| {
                let name = s.trim_start().lines().next()?.strip_prefix("Name = ")?;
                Some((name.trim(), s))
            })
            .collect();
        for stamp in &db.stamps {
            let section = sections[stamp.name.as_str()];
            let mut found = stamp.objects.iter().filter(|o| {
                data::patterns::art_base(o.art).is_some_and(|b| b.starts_with("terrainmesh"))
            });
            for record in section
                .split("BaseName = ")
                .filter(|s| s.starts_with("terrainmesh"))
            {
                let mut lines = record.lines();
                let name = lines.next().unwrap().trim();
                let values = lines
                    .take(24)
                    .filter_map(|line| line.split_once(" = ").map(|(_, v)| v.trim()))
                    .collect::<Vec<_>>();
                let axis = |offset: usize| {
                    [0, 1, 2].map(|n| height_bits(values[offset + n].parse().unwrap()))
                };
                let o = found.next().unwrap();
                assert_eq!(o.art, data::patterns::art_index(name));
                assert_eq!(
                    (i64::from(o.x), i64::from(o.z)),
                    (parse_milli(values[0]), parse_milli(values[2]))
                );
                let m = o.matrix.unwrap();
                assert_eq!(m.direction, axis(4));
                assert_eq!(m.up, axis(8));
                assert_eq!(m.scaling, axis(12));
                let desert = usize::from(name.starts_with("terrainmeshdesert"));
                counts[desert] += 1;
                assert_eq!(o.kind, [data::patterns::STAMP_DECOR, STAMP_WOOD][desert]);
            }
            assert!(found.next().is_none());
        }
        assert_eq!(counts, [22, 23]);
        let object = |stamp: &str, x: i32, z: i32| {
            db.stamps
                .iter()
                .find(|s| s.name == stamp)
                .unwrap()
                .objects
                .iter()
                .find(|o| (o.x, o.z) == (x, z))
                .unwrap()
                .matrix
                .unwrap()
        };
        // pattern.lib:338482–338506, 338874–338898, 726–749.
        let a = object("g_mnt_1", -8986, 5622);
        assert_eq!(a.scaling, [height_bits(0.575703918933868); 3]);
        assert_eq!(
            a.up,
            [0.939692616462707, 0.0, -0.342020153999329].map(height_bits)
        );
        let b = object("g_mnt_1", -3244, 1823);
        assert_eq!(b.scaling, [height_bits(0.509999871253967); 3]);
        assert_eq!(b.up, [HEIGHT_ONE_BITS, 0, 0]);
        assert_eq!(
            object("plt1", -2713, 18918).scaling,
            [HEIGHT_ONE_BITS / 2; 3]
        );
    }

    /// Спека §8.1-8.2: раскладка `.pattern` и кэш экстремумов заголовка.
    ///
    /// 1. Размер файла — `8 + 54·(W-1)·(H-1) + 4·W·H` для ВСЕХ файлов
    ///    `data/pattern/`; голдены `mng_1.pattern` = 3730 Б,
    ///    `plt1.pattern` = 111 960 Б.
    /// 2. `HeightFieldMin`/`HeightFieldMax` записи равны минимуму и максимуму
    ///    СЫРОГО поля высот: `plt1` −0.0949412 / 3.4966981, `hil1` 0 /
    ///    3.8613024. Разъедься смещение поля высот на байт — сойтись это не
    ///    может.
    ///
    /// Без Steam-копии тест пропускается.
    #[test]
    fn real_pattern_files_match_the_layout() {
        let game = std::path::Path::new(r"D:\SteamLibrary\steamapps\common\Cossacks 3");
        let dir = game.join("data").join("pattern");
        if !dir.join("pattern.lib").exists() {
            eprintln!("skip: нет Steam-копии игры");
            return;
        }
        let mut checked = 0usize;
        for entry in std::fs::read_dir(&dir).expect("чтение data/pattern") {
            let path = entry.expect("запись каталога").path();
            if path.extension().and_then(|e| e.to_str()) != Some("pattern") {
                continue;
            }
            let bytes = std::fs::read(&path).expect("чтение .pattern");
            assert!(bytes.len() > 8, "{}: файл короче заголовка", path.display());
            let w = u32::from_le_bytes(bytes[0..4].try_into().expect("4 байта")) as usize;
            let h = u32::from_le_bytes(bytes[4..8].try_into().expect("4 байта")) as usize;
            assert_eq!(
                bytes.len(),
                8 + 54 * (w - 1) * (h - 1) + 4 * w * h,
                "{}: размер не по формуле при {w}x{h}",
                path.display()
            );
            checked += 1;
        }
        assert!(checked > 700, "разобрано лишь {checked} файлов .pattern");
        assert_eq!(
            std::fs::metadata(dir.join("mng_1.pattern"))
                .expect("mng_1")
                .len(),
            3730
        );
        assert_eq!(
            std::fs::metadata(dir.join("plt1.pattern"))
                .expect("plt1")
                .len(),
            111_960
        );

        let db = read(game).expect("чтение штампов");
        let unit = (1i64 << data::patterns::HEIGHT_FRAC_BITS) as f64;
        for (name, min, max) in [
            ("plt1", -0.094_941_2_f64, 3.496_698_1_f64),
            ("hil1", 0.0, 3.861_302_4),
        ] {
            let s = db
                .stamps
                .iter()
                .find(|s| s.name == name)
                .unwrap_or_else(|| panic!("{name} нет в каталоге"));
            let hf = s.height_field.as_ref().expect("поле высот");
            let lo = *hf.heights.iter().min().expect("не пусто") as f64 / unit;
            let hi = *hf.heights.iter().max().expect("не пусто") as f64 / unit;
            assert!(
                (lo - min).abs() < 1e-6 && (hi - max).abs() < 1e-6,
                "{name}: поле высот {lo}..{hi}, заголовок {min}..{max}"
            );
            // Тот же минимум движок кладёт в `HeightFieldMin` — им же он
            // масштабирует поле (`sim::map::stamp`).
            assert!(
                (hf.min_bits as f64 / unit - lo).abs() < 1e-6,
                "{name}: HeightFieldMin {} против минимума поля {lo}",
                hf.min_bits as f64 / unit
            );
        }
    }

    /// Печёная коллизия групп рельефа — те самые числа, что снимала разведка
    /// (`docs/spec/terrain-relief.md` §3.5): холмы проходимы целиком, у гор
    /// занят каждый пятый тайл. Ими же проверяется смещение блока коллизии в
    /// файле.
    #[test]
    fn real_relief_groups_carry_the_measured_collision() {
        let game = std::path::Path::new(r"D:\SteamLibrary\steamapps\common\Cossacks 3");
        if !game
            .join("data")
            .join("pattern")
            .join("pattern.lib")
            .exists()
        {
            eprintln!("skip: нет Steam-копии игры");
            return;
        }
        let db = read(game).expect("чтение штампов");
        // (группа, тайлов, занято коллизией) — замер §3.5.
        for (group, tiles, busy) in [
            ("mountains", 9_700usize, 2_106usize),
            ("plateau_big", 22_268, 3_765),
            ("plain_huge", 42_364, 0),
            ("ravine_big", 44_287, 5_818),
            ("plateau", 12_192, 2_481),
            ("plateau_small", 19_290, 3_664),
            ("hills_dark", 4_699, 0),
            ("hills_light", 15_198, 58),
        ] {
            let g = db.group(group).unwrap_or_else(|| panic!("{group} нет"));
            let stamps: Vec<_> = g.entries.iter().filter_map(|e| db.stamp(e.stamp)).collect();
            let got_tiles: usize = stamps
                .iter()
                .map(|s| (s.tiles_x() * s.tiles_z()) as usize)
                .sum();
            let got_busy: usize = stamps
                .iter()
                .map(|s| {
                    s.collision
                        .chunks(data::patterns::STAMP_COLLISION_PER_TILE)
                        .filter(|c| c.iter().any(|t| *t != 0))
                        .count()
                })
                .sum();
            assert_eq!((group, got_tiles, got_busy), (group, tiles, busy));
        }
    }
}
