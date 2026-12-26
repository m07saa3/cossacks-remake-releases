//! Точки выхода юнитов из зданий — `data/game/var/objcustom.cfg`.
//!
//! Файл описывает 244 объекта, у 175 из них есть секция `ExitPoints`:
//!
//! ```text
//! section.begin
//!    [*] : struct.begin
//!       sid = ausbar
//!       ExitPoints : struct.begin
//!          [*] : struct.begin
//!             x = -0.04
//!             y = 0
//!             z = 0.24
//!          struct.end
//!          [*] : struct.begin
//!             x = 1.98
//!             y = 0
//!             z = 2.26
//!          struct.end
//!       struct.end
//!       Decal : struct.begin … struct.end
//!       SmokePoints : struct.begin … struct.end
//!    struct.end
//! section.end
//! ```
//!
//! Движок берёт **последнюю** точку списка, а не первую:
//! `exitPoints[exitCount-1]` (`data/scripts/units/building.inc/
//! doprogressorders.inc:256-258`); при `exitCount = 0` юнит рождается в центре
//! здания (там же, ветка else). Плоскость мира — `(x, z)`; `y` это высота
//! (`px/py/pz` в соседней `SmokePoints` расставлены по той же оси).
//!
//! Хранение — в СОТЫХ мировой единицы: во всём файле у координат `ExitPoints`
//! не больше двух знаков после точки (проверено по всем 363 точкам), так что
//! перевод точен и float в `crates/data` не нужен.

use std::collections::BTreeMap;
use std::path::Path;

/// Точка выхода объекта: смещение от центра, сотые мировой единицы.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExitPoint {
    pub x: i64,
    pub z: i64,
    /// Сколько точек было в секции (движок берёт последнюю).
    pub count: usize,
    /// Все координаты легли в сотые без округления.
    pub exact: bool,
    /// ПРЕДПОСЛЕДНЯЯ точка секции, те же сотые; `None` при `count < 2`.
    /// Нужна для угла выхода: `angle := _misc_VectorAngle(1, 0,
    /// x[eCount-1] - x[eCount-2], z[eCount-1] - z[eCount-2])` и только при
    /// `eCount > 1` (`unit.script:4446-4451`).
    pub prev: Option<[i64; 2]>,
    /// ВЕСЬ список секции в порядке файла, те же сотые. Движок берёт из него
    /// не одну точку, а КОРИДОР: новорождённый телепортируется в `all[0]`
    /// внутрь контура здания и идёт наружу по всем точкам подряд
    /// (`progress/progress.inc/nothing.inc:219-266`, спека
    /// `unit-birth-exit.md` §3.1).
    pub all: Vec<[i64; 2]>,
}

/// Разобранный объект файла: точка выхода и ручные точки строителя.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ObjCustom {
    pub exit: Option<ExitPoint>,
    /// Секция `BuilderPoints` — смещения `[x, z]` в ТЫСЯЧНЫХ мировой единицы
    /// (ключи в файле — `x` и `y`, вторая ось это мировая z: у точек нет
    /// высоты, в отличие от `ExitPoints`). Непустой список подавляет расчёт
    /// точек по маске (`builderCount <> 0`, player.script:1143-1144).
    pub builder_points: Vec<[i64; 2]>,
    /// Секция `ResourcePoint` — ОДНА точка `[x, z]` в СОТЫХ мировой единицы
    /// (ключи `x`, `y`, `z`; `y` — высота, её движок обнуляет,
    /// country.script:4168). Это «дверь склада»: крестьянин с ношей идёт
    /// именно сюда, и сдача засчитывается по расстоянию до НЕЁ, а не до
    /// центра здания (unit.script:9591, 9626, 9702). Секции нет — движок
    /// оставляет нули глобала `gCustomObjPoints`, то есть центр здания.
    /// Во всём файле 27 таких секций, у всех координаты в двух знаках.
    pub resource_point: Option<[i64; 2]>,
    /// Секция `CustomAABB` при `buse = True` — `[minx, maxx, miny, maxy,
    /// minz, maxz]` в СОТЫХ мировой единицы, в порядке ключей файла. Габарит
    /// корпуса для луча «свой на линии огня» (`_misc_IsBuildingInRay`,
    /// misc.script:2343-2346, `gCustomObjPoints[cid][id].aabb`); в файле она
    /// есть у девяти кораблей (`objcustom.cfg:26606-27266`), у всех координаты
    /// в двух знаках. `None` — секции нет либо `buse = False`.
    pub custom_aabb: Option<[i64; 6]>,
}

/// Десятичное число файла -> `10^digits`-е доли. `Some((значение, точно_ли))`.
/// Округление — к ближайшему, от нуля при .5 (у `ExitPoints` не встречается:
/// больше двух знаков после точки там нет).
pub(crate) fn scaled(s: &str, digits: usize) -> Option<(i64, bool)> {
    let s = s.trim();
    let (sign, s) = match s.strip_prefix('-') {
        Some(rest) => (-1i64, rest),
        None => (1i64, s.strip_prefix('+').unwrap_or(s)),
    };
    let (int, frac) = s.split_once('.').unwrap_or((s, ""));
    if int.is_empty() || !int.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if !frac.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let int: i64 = int.parse().ok()?;
    let digit = |k: usize| i64::from(frac.as_bytes().get(k).copied().unwrap_or(b'0') - b'0');
    let scale = 10i64.checked_pow(digits as u32)?;
    let mut v = int.checked_mul(scale)?;
    for k in 0..digits {
        v += digit(k) * 10i64.pow((digits - 1 - k) as u32);
    }
    // следующий знак решает округление
    let exact = frac.len() <= digits || frac.as_bytes()[digits..].iter().all(|b| *b == b'0');
    if !exact && digit(digits) >= 5 {
        v += 1;
    }
    Some((sign * v, exact))
}

/// Какая секция объекта разбирается сейчас.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Exit,
    Builder,
    /// `ResourcePoint` — не список, а ОДНА структура: координаты лежат прямо
    /// в ней, на уровень выше точек `ExitPoints`/`BuilderPoints`.
    Resource,
    /// `CustomAABB` — тоже одна структура на уровне объекта: `buse` и шесть
    /// границ лежат прямо в ней.
    Aabb,
    Other,
}

fn section_of(stack: &[String]) -> Section {
    match stack.get(1) {
        Some(n) if n.eq_ignore_ascii_case("ExitPoints") => Section::Exit,
        Some(n) if n.eq_ignore_ascii_case("BuilderPoints") => Section::Builder,
        Some(n) if n.eq_ignore_ascii_case("ResourcePoint") => Section::Resource,
        Some(n) if n.eq_ignore_ascii_case("CustomAABB") => Section::Aabb,
        _ => Section::Other,
    }
}

/// Разбор `objcustom.cfg`: sid -> последняя точка `ExitPoints`, весь список
/// `BuilderPoints` и точка `ResourcePoint`. Объекты без всех трёх секций в
/// карту не попадают.
pub fn parse(src: &str) -> BTreeMap<String, ObjCustom> {
    let mut out: BTreeMap<String, ObjCustom> = BTreeMap::new();
    // имена открытых блоков: ["[*]"] — объект, ["[*]","<секция>","[*]"] — точка
    let mut stack: Vec<String> = Vec::new();
    let mut sid = String::new();
    let mut exits: Vec<(i64, i64, bool)> = Vec::new();
    let mut builders: Vec<[i64; 2]> = Vec::new();
    // `ResourcePoint` — одиночная структура, поэтому у неё своя пара координат,
    // а не общая с точками списков.
    let mut resource: Option<[i64; 2]> = None;
    let (mut rx, mut rz) = (0i64, 0i64);
    let (mut px, mut pz, mut pexact) = (0i64, 0i64, true);
    // `CustomAABB`: флаг `buse` и границы по X и Z (высоты не нужны).
    let mut aabb: Option<[i64; 6]> = None;
    let mut abuse = false;
    let mut abox = [0i64; 6];
    for line in src.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with("section.") {
            continue;
        }
        if t.eq_ignore_ascii_case("struct.end") {
            let Some(closed) = stack.pop() else {
                continue; // лишний struct.end — файл битый, не наше дело
            };
            if stack.len() == 1 && closed.eq_ignore_ascii_case("ResourcePoint") {
                resource = Some([rx, rz]);
            }
            if stack.len() == 1 && closed.eq_ignore_ascii_case("CustomAABB") {
                aabb = abuse.then_some(abox);
            }
            match (stack.len(), section_of(&stack)) {
                (2, Section::Exit) => exits.push((px, pz, pexact)),
                (2, Section::Builder) => builders.push([px, pz]),
                // закрылся объект — фиксируем ПОСЛЕДНЮЮ точку выхода
                (0, _) => {
                    if !sid.is_empty()
                        && (!exits.is_empty()
                            || !builders.is_empty()
                            || resource.is_some()
                            || aabb.is_some())
                    {
                        out.insert(
                            sid.clone(),
                            ObjCustom {
                                exit: exits.last().map(|&(x, z, exact)| ExitPoint {
                                    x,
                                    z,
                                    count: exits.len(),
                                    exact,
                                    // `eCount-2` (unit.script:4450) — есть
                                    // только при двух и более точках.
                                    prev: (exits.len() >= 2)
                                        .then(|| {
                                            exits.get(exits.len() - 2).map(|&(px, pz, _)| [px, pz])
                                        })
                                        .flatten(),
                                    all: exits.iter().map(|&(x, z, _)| [x, z]).collect(),
                                }),
                                builder_points: builders.clone(),
                                resource_point: resource,
                                custom_aabb: aabb,
                            },
                        );
                    }
                    sid.clear();
                    exits.clear();
                    builders.clear();
                    resource = None;
                    aabb = None;
                }
                _ => {}
            }
            continue;
        }
        if let Some(name) = t.strip_suffix("struct.begin") {
            let name = name.trim().trim_end_matches(':').trim();
            if stack.len() == 2 && section_of(&stack) != Section::Other {
                (px, pz, pexact) = (0, 0, true);
            }
            if stack.len() == 1 && name.eq_ignore_ascii_case("ResourcePoint") {
                (rx, rz) = (0, 0);
            }
            if stack.len() == 1 && name.eq_ignore_ascii_case("CustomAABB") {
                abuse = false;
                abox = [0; 6];
            }
            stack.push(name.to_string());
            continue;
        }
        let Some((key, value)) = t.split_once('=') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        if stack.len() == 1 && key.eq_ignore_ascii_case("sid") {
            sid = value.to_ascii_lowercase();
            continue;
        }
        // Координаты `ExitPoints`/`BuilderPoints` лежат на третьем уровне
        // (объект → секция → точка), а `ResourcePoint` — на втором: это одна
        // структура, а не список.
        let section = section_of(&stack);
        let depth = match section {
            Section::Resource | Section::Aabb => 2,
            _ => 3,
        };
        if stack.len() != depth {
            continue;
        }
        // `CustomAABB`: флаг и шесть границ, всё на втором уровне. Высоты
        // `miny`/`maxy` нужны «пробою» снаряда (`sim::impact`, кирпич
        // N-K142): без них крутая дуга «сталкивалась» бы с корпусом, над
        // которым проходит. Значение ненужной точности (больше двух знаков)
        // в файле не встречается.
        if section == Section::Aabb {
            if key.eq_ignore_ascii_case("buse") {
                abuse = value.eq_ignore_ascii_case("true");
                continue;
            }
            let slot = if key.eq_ignore_ascii_case("minx") {
                0
            } else if key.eq_ignore_ascii_case("maxx") {
                1
            } else if key.eq_ignore_ascii_case("miny") {
                2
            } else if key.eq_ignore_ascii_case("maxy") {
                3
            } else if key.eq_ignore_ascii_case("minz") {
                4
            } else if key.eq_ignore_ascii_case("maxz") {
                5
            } else {
                continue;
            };
            if let Some((v, _)) = scaled(value, 2) {
                abox[slot] = v;
            }
            continue;
        }
        // У `ExitPoints` и `ResourcePoint` вторая ось мира — ключ `z` (`y` это
        // высота), у `BuilderPoints` высоты нет вовсе и вторая ось названа `y`.
        let (second, digits) = match section {
            Section::Exit => ("z", 2usize),
            Section::Builder => ("y", 3usize),
            Section::Resource => ("z", 2usize),
            Section::Aabb | Section::Other => continue,
        };
        let axis = if key.eq_ignore_ascii_case("x") {
            0
        } else if key.eq_ignore_ascii_case(second) {
            1
        } else {
            continue;
        };
        let Some((v, exact)) = scaled(value, digits) else {
            if section != Section::Resource {
                pexact = false;
            }
            continue;
        };
        match section {
            Section::Resource => {
                if axis == 0 {
                    rx = v;
                } else {
                    rz = v;
                }
            }
            _ => {
                if axis == 0 {
                    px = v;
                } else {
                    pz = v;
                }
                pexact &= exact;
            }
        }
    }
    out
}

/// Кастомные точки из Steam-копии. Файла нет — пустая карта (не ошибка:
/// экстрактор обязан работать и на урезанной копии).
pub fn read(game_dir: &Path) -> BTreeMap<String, ObjCustom> {
    let path = game_dir
        .join("data")
        .join("game")
        .join("var")
        .join("objcustom.cfg");
    match std::fs::read(&path) {
        Ok(bytes) => parse(&String::from_utf8_lossy(&bytes)),
        Err(_) => BTreeMap::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Кусок реального `objcustom.cfg` (ausbar, начало файла).
    const SAMPLE: &str = r#"
section.begin
   [*] : struct.begin
      sid = ausbar
      ExitPoints : struct.begin
         [*] : struct.begin
            x = -0.04
            y = 0
            z = 0.24
         struct.end
         [*] : struct.begin
            x = 1.98
            y = 0
            z = 2.26
         struct.end
      struct.end
      Decal : struct.begin
         scale = 16.0
      struct.end
      SmokePoints : struct.begin
         [*] : struct.begin
            px = -0.741300582885742
            pz = 1.22769546508789
         struct.end
      struct.end
   struct.end
   [*] : struct.begin
      sid = eurmil
      Decal : struct.begin
         scale = 8.0
      struct.end
   struct.end
section.end
"#;

    /// Кусок реального `objcustom.cfg` с ручными точками строителя (eurcoa,
    /// objcustom.cfg:10154-10175) — их пять, координаты с тремя знаками.
    const SAMPLE_BUILDER: &str = r#"
section.begin
   [*] : struct.begin
      sid = eurcoa
      BuilderPoints : struct.begin
         [*] : struct.begin
            x = -2.45
            y = 0.97
         struct.end
         [*] : struct.begin
            x = -1.325
            y = 2.15
         struct.end
      struct.end
   struct.end
section.end
"#;

    #[test]
    fn takes_last_exit_point_and_ignores_smoke() {
        let m = parse(SAMPLE);
        assert_eq!(m.len(), 1, "eurmil без секций в карту не попадает");
        let e = m["ausbar"].exit.as_ref().unwrap();
        assert_eq!((e.x, e.z), (198, 226));
        assert_eq!(e.count, 2);
        assert!(e.exact);
        // Предпоследняя точка — та, от которой считается угол выхода
        // (`unit.script:4450`): у ausbar это (-0.04, 0.24).
        assert_eq!(e.prev, Some([-4, 24]));
        assert!(m["ausbar"].builder_points.is_empty());
    }

    /// Форма записи `ResourcePoint` — реальный `objcustom.cfg`: у мельницы
    /// `eurmil` точка сдачи `(-0.02, -1.61)`, у склада `eursto`
    /// `(0.20, -1.69)`. `y` — высота, движок её обнуляет
    /// (country.script:4168), поэтому в разбор она не идёт.
    const SAMPLE_RESOURCE: &str = r#"
section.begin
   [*] : struct.begin
      sid = eurmil
      ResourcePoint : struct.begin
         x = -0.02
         y = 0.35
         z = -1.61
      struct.end
      ExitPoints : struct.begin
         [*] : struct.begin
            x = 0.10
            y = 0
            z = -1.20
         struct.end
      struct.end
   struct.end
   [*] : struct.begin
      sid = eursto
      ResourcePoint : struct.begin
         x = 0.20
         y = 0
         z = -1.69
      struct.end
   struct.end
   [*] : struct.begin
      sid = spasto
      Decal : struct.begin
         scale = 8.0
      struct.end
   struct.end
section.end
"#;

    /// Форма записи `CustomAABB` и `ExitPoints` ЮНИТА — реальный
    /// `objcustom.cfg:26603-26640`: у `fishboat` нули при `buse = True`
    /// (намеренно — «ships would ignore fishboats in friendonline check»), у
    /// парома корпус `x ∈ [-1, 1]`, `z ∈ [-3.5, 3.5]` и две точки выхода —
    /// центр и конец аппарели `(5.5, 0)`.
    const SAMPLE_AABB: &str = r#"
section.begin
   [*] : struct.begin
      sid = fishboat
      CustomAABB : struct.begin
         // leave true, so ships would ignore fishboats in friendonline check
         buse = True
         minx = 0
         maxx = 0
         miny = 0
         maxy = 0
         minz = 0
         maxz = 0
      struct.end
   struct.end
   [*] : struct.begin
      sid = ferry
      CustomAABB : struct.begin
         buse = True
         minx = -1
         maxx = 1
         miny = -0.2
         maxy = 1
         minz = -3.5
         maxz = 3.5
      struct.end
      ExitPoints : struct.begin
         [*] : struct.begin
            x = 0
            y = 0
            z = 0
         struct.end
         [*] : struct.begin
            x = 5.5
            y = 0
            z = 0
         struct.end
      struct.end
   struct.end
   [*] : struct.begin
      sid = raft
      CustomAABB : struct.begin
         buse = False
         minx = -1
         maxx = 1
         minz = -1
         maxz = 1
      struct.end
   struct.end
section.end
"#;

    #[test]
    fn reads_custom_aabb_and_unit_exit_points() {
        let m = parse(SAMPLE_AABB);
        assert_eq!(m["fishboat"].custom_aabb, Some([0, 0, 0, 0, 0, 0]));
        assert_eq!(
            m["ferry"].custom_aabb,
            Some([-100, 100, -20, 100, -350, 350])
        );
        let e = m["ferry"].exit.as_ref().expect("аппарель парома");
        assert_eq!(e.all, vec![[0, 0], [550, 0]]);
        assert!(e.exact);
        // `buse = False` — секции как бы нет; объект без прочих секций в
        // карту не попадает вовсе.
        assert!(!m.contains_key("raft"));
    }

    #[test]
    fn reads_resource_point_in_hundredths() {
        let m = parse(SAMPLE_RESOURCE);
        assert_eq!(
            m["eurmil"].resource_point,
            Some([-2, -161]),
            "высота `y` в точку сдачи не входит"
        );
        // Объект без `ExitPoints`, но с `ResourcePoint`, обязан попасть в карту.
        assert_eq!(m["eursto"].resource_point, Some([20, -169]));
        assert!(m["eursto"].exit.is_none());
        // `spasto` секции не имеет — движок оставит нули глобала, то есть
        // центр здания; объект без единой секции в карту не попадает.
        assert!(!m.contains_key("spasto"));
        // Точка сдачи не сбивает разбор соседней секции точек выхода.
        assert_eq!(m["eurmil"].exit.as_ref().unwrap().x, 10);
    }

    #[test]
    fn reads_builder_points_in_thousandths() {
        let m = parse(SAMPLE_BUILDER);
        let o = &m["eurcoa"];
        assert!(o.exit.is_none());
        assert_eq!(o.builder_points, vec![[-2450, 970], [-1325, 2150]]);
    }

    #[test]
    fn decimal_to_hundredths() {
        let hundredths = |s: &str| scaled(s, 2);
        assert_eq!(hundredths("1.98"), Some((198, true)));
        assert_eq!(hundredths("-0.04"), Some((-4, true)));
        assert_eq!(hundredths("0"), Some((0, true)));
        assert_eq!(hundredths("2"), Some((200, true)));
        assert_eq!(hundredths("-2.5"), Some((-250, true)));
        // третий знак — округление к ближайшему, с пометкой «неточно»
        assert_eq!(hundredths("1.005"), Some((101, false)));
        assert_eq!(hundredths("1.004"), Some((100, false)));
        assert_eq!(hundredths("1.100"), Some((110, true)));
        assert_eq!(hundredths("x"), None);
        // тысячные: точки строителя (-1.325 → -1325)
        assert_eq!(scaled("-1.325", 3), Some((-1325, true)));
    }
}
