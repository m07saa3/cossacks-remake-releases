//! Построения отрядов: ФИГУРНЫЕ МАСКИ оригинала и геометрия сетки.
//!
//! Маски не строятся процедурно и не масштабируются под отряд: под число
//! солдат подбирается ГОТОВАЯ маска из списка офицера
//! (`showunitcontrol.inc:1563-1570`), а сами маски приезжают из
//! `data/game/var/formations.cfg` через [`data::formation::CATALOG`]
//! (транскрипция файла лежит в git — ядру нельзя ни I/O, ни разбора текста).
//! Спека — `docs/spec/formations.md`, разбор порта — `docs/design/
//! ya5-formations.md`.
//!
//! Геометрия целочисленная. Шаг ячейки `pitch = radius_px · 3.2`
//! (`group.script:134`, `141`: `unitRadius*0.8`, затем `GroupSetMinX =
//! unitRadius*4`) — ровно **32 px** у пехоты (радиус 10 px,
//! dmscript.global:665) и **48 px** у конницы с артиллерией (15 px,
//! dmscript.global:666-667). Смещение клетки (`writemove.inc:88-94`)
//!
//! ```text
//! вдоль hdir: (2i − cols + 1) · pitch/2
//! против dir: (2j + 1)        · pitch/2      // bCenter = false, приказ движения
//!             (2j − rows + 1) · pitch/2      // bCenter = true,  остановка
//! ```
//!
//! при чётном `pitch` целое В ПИКСЕЛЯХ, поэтому вся арифметика идёт в `i64`
//! пикселях и переводится в тайлы ровно один раз ([`px`]). `hdir` — `dir`,
//! повёрнутый на −90° (`writemove.inc:27`); строка 0 маски — ПЕРЕДНЯЯ шеренга.

use crate::fx::{Fx, V2};
use serde::{Deserialize, Serialize};

pub use data::formation::{has_commanders, Branch, FormationDef, OfficerFormations, CATALOG};

/// Тип строя = слот кнопки офицера (`formations[0..2]`,
/// `dmscript.global:718`). Имена — по ПЕХОТНЫМ маскам, но слот один и тот же
/// для всех родов войск: у кавалерии те же три кнопки дают `PRUS`/`TRI`/`SHER`
/// (`country.script:2497-2505`), у артиллерии живёт только слот 0
/// (`showunitcontrol.inc:1548`).
///
/// Порядок вариантов — часть формата реплея (`Command::FormSquad`), менять
/// нельзя; новые — только в конец.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FormationKind {
    /// Слот 0, хоткей `rank`: пехота — `LINE*`, кавалерия — `PRUS*`.
    Line,
    /// Слот 1, хоткей `column`: пехота — `SQUARE*`, кавалерия — `TRI*`.
    Square,
    /// Слот 2, хоткей `square`: пехота — `KARE*`, кавалерия — `SHER*`.
    Kare,
}

impl FormationKind {
    pub fn slot(self) -> usize {
        match self {
            FormationKind::Line => 0,
            FormationKind::Square => 1,
            FormationKind::Kare => 2,
        }
    }

    /// Обратное к [`FormationKind::slot`]: номер слота `formations[]` →
    /// кнопка. Нужен сборке отряда — она получает от панели ИМЯ МАСКИ
    /// (`stag = '<unitsid>|<maskSID>'`, `eventunitcontrol.inc:393-397`), а тип
    /// строя восстанавливает по тройке, в которой маска лежит
    /// ([`data::formation::mask_slot`]).
    pub fn from_slot(slot: usize) -> Option<FormationKind> {
        match slot {
            0 => Some(FormationKind::Line),
            1 => Some(FormationKind::Square),
            2 => Some(FormationKind::Kare),
            _ => None,
        }
    }
}

/// Радиус тела пехотинца, px (`gc_obj_radius_default`, dmscript.global:665).
pub const RADIUS_DEFAULT_PX: i64 = 10;
/// Радиус коня и орудия, px (`gc_obj_radius_horse`, `gc_obj_radius_artillery`,
/// dmscript.global:666-667).
pub const RADIUS_HORSE_PX: i64 = 15;

/// `_misc_PixelsToTiles` (`misc.script:462-466`): 1 тайл = 160/3 px. У нас
/// дробь точная, в отличие от `gc_pixels_to_tile = 53.3333333`.
pub fn px(v: i64) -> Fx {
    Fx::from_num(v * 3) / 160
}

/// Шаг ячейки строя в ПИКСЕЛЯХ: `radius_px · 3.2` (`group.script:134`, `141`).
/// Радиус приходит в тайлах, поэтому `px = radius·160/3`, и всё вместе —
/// `radius · 512/3`: у пехоты (3/16 тайла) ровно 32, у конницы (9/32) ровно 48.
pub fn pitch_px(radius: Fx) -> i64 {
    (radius * 512 / 3).round().to_num::<i64>()
}

/// Шаг ячейки в тайлах — тот же `pitch`, но для потребителей, которым нужны
/// мировые единицы (0.6 тайла у пехоты, 0.9 у конницы).
pub fn cell_step(radius: Fx) -> Fx {
    px(pitch_px(radius))
}

/// Шаг ячейки СБОРНОЙ ГРУППЫ (без отряда) в пикселях: `GroupSetMinX =
/// unitRadius*4` (`group.script:141-142`). Множитель 0.8 отсюда НЕ применяется
/// — он стоит в ветке `pSquad <> nil` (`group.script:134`), то есть только у
/// отряда. Потому свободная толпа стоит реже строя: 10 px → **40**, 15 px →
/// **60** (0.75 и 1.125 тайла).
pub fn group_pitch_px(radius: Fx) -> i64 {
    (radius * 640 / 3).round().to_num::<i64>()
}

/// Сетка сборной группы — `(cols, rows)` по числу юнитов
/// (`_group_CalcColsRows`, `group.script:43-88`).
///
/// Прямая транскрипция: база — `Lx = floor(sqrt(n)) div 2` строк и
/// `Ly = floor(sqrt(n))·2` колонок (`:46-48`), то есть строй ВЧЕТВЕРО шире,
/// чем глубже; меньше четырёх юнитов — одна шеренга (`:49-53`). Дальше не
/// больше двух шагов «дорастить» до `cols·rows >= n` (`:55-73`) и не больше
/// четырёх шагов «убрать лишнее» (`:75-84`). Возврат — `cols := Ly`,
/// `rows := Lx` (`:86-87`).
///
/// Инварианты (доказаны тестом `group_grid_always_fits_and_is_tight`):
/// клеток всегда хватает (`cols·rows >= n`, значит юнита без клетки не
/// бывает) и лишней шеренги не остаётся (`rows = ceil(n/cols)`).
pub fn group_cols_rows(count: u32) -> (u32, u32) {
    if count == 0 {
        return (0, 0);
    }
    let n = i64::from(count);
    let s = n.isqrt();
    // group.script:46-48 — Ly := Lx shl 1 берётся ДО Lx := Lx shr 1.
    let (mut lx, mut ly) = (s >> 1, s << 1);
    if n < 4 {
        // group.script:49-53
        lx = 1;
        ly = n;
    }
    for _ in 0..2 {
        // group.script:55-73
        let nn = lx * ly;
        if nn >= n {
            break;
        }
        if nn + lx >= n {
            ly += 1;
        } else if nn + ly >= n {
            lx += 1;
        } else {
            lx += 1;
            ly += 1;
        }
    }
    for _ in 0..4 {
        // group.script:75-84
        if lx * (ly - 1) >= n {
            ly -= 1;
        } else if (lx - 1) * ly >= n {
            lx -= 1;
        } else {
            break;
        }
    }
    (ly as u32, lx as u32)
}

/// Раскладка выбранной маски: размеры сетки и клетки в порядке ЗАПОЛНЕНИЯ
/// (с задней шеренги вперёд, `player.script:824-825`).
#[derive(Clone, Debug)]
pub struct Layout {
    /// Индекс маски в [`CATALOG`].
    pub formation: u16,
    pub cols: u32,
    pub rows: u32,
    /// Клетки `*` — места рядовых; их ровно `count_units` маски.
    pub soldier_cells: Vec<(u32, u32)>,
    /// Клетки `O` — офицер, затем барабанщик. У кавалерии и артиллерии пусто.
    pub officer_cells: Vec<(u32, u32)>,
}

impl Layout {
    pub fn def(&self) -> &'static FormationDef {
        &CATALOG[self.formation as usize]
    }
}

/// Раскладка маски по индексу каталога.
pub fn layout(formation: u16) -> Layout {
    let def = &CATALOG[formation as usize];
    Layout {
        formation,
        cols: def.width(),
        rows: def.height(),
        soldier_cells: def.fill_order(),
        officer_cells: def.officer_cells(),
    }
}

/// Маска под отряд: слот кнопки + запись офицера + число юнитов, претендующих
/// на клетки `*` (то есть [`roster_size`], а не длина списка солдат).
/// `None` — юнитов меньше самой малой маски, строй не собрать
/// (`showunitcontrol.inc:1670-1686`).
pub fn pick(entry: &OfficerFormations, kind: FormationKind, soldiers: u32) -> Option<u16> {
    data::formation::pick(entry.masks[kind.slot()], soldiers)
}

/// Сколько юнитов состава идёт в клетки маски: у записи с настоящими офицером
/// и барабанщиком — только рядовые, у «безофицерской» (конница, артиллерия,
/// пехота без офицера) — рядовые ВМЕСТЕ с парой, назначенной интерфейсом. Ею и
/// надо кормить [`pick`]: кав-отряд — ровно 40 всадников целиком
/// (`docs/port/tz-2026-08-14.md` §1, строка 7).
pub fn roster_size(entry: &OfficerFormations, soldiers: u32) -> u32 {
    data::formation::roster_size(entry, soldiers)
}

/// Смещение клетки в ПОЛОВИНАХ шага (`writemove.inc:88-94`): вдоль `hdir` и
/// против `dir`. `center` — тот самый `bCenter`: `false` у приказа движения
/// (`onmousedown.inc:858` — точка приказа это ПЕРЕДНЯЯ кромка строя),
/// `true` у остановки на месте (`player.script:582`).
pub fn cell_offsets(cols: u32, rows: u32, cell: (u32, u32), center: bool) -> (i64, i64) {
    let (row, col) = (i64::from(cell.0), i64::from(cell.1));
    let along = 2 * col - i64::from(cols) + 1;
    let back = if center {
        2 * row - i64::from(rows) + 1
    } else {
        2 * row + 1
    };
    (along, back)
}

/// Мировая позиция клетки: `anchor + hdir·a − dir·b`, где `a` и `b` — целые
/// пиксели (шаг чётный, половина шага тоже целая).
pub fn slot(
    anchor: V2,
    dir: V2,
    pitch_px: i64,
    cols: u32,
    rows: u32,
    cell: (u32, u32),
    center: bool,
) -> V2 {
    let (a, b) = cell_offsets(cols, rows, cell, center);
    let along = px(a * pitch_px / 2);
    let back = px(b * pitch_px / 2);
    let hdir = V2::new(dir.y, -dir.x); // dir, повёрнутый на −90°
    anchor + hdir.scale(along) - dir.scale(back)
}

/// Сортировка оригинала — **двоичная вставка** `_misc_SortListByTagFloat`
/// (`misc.script:1834-1880`), повторённая дословно, включая её кривизну.
///
/// Зачем дословно: раздачу клеток строя (`_squad_FullRebuildGrid`,
/// `squad.script:229-249`) оригинал делает именно ею, а она **не устойчива** —
/// сравнение с найденной позицией строгое (`if tag > tag1 then maxInd :=
/// maxInd+1`, `misc.script:1869`), поэтому элемент с РАВНЫМ ключом ложится
/// ПЕРЕД равными и серия ничьих переворачивается. Любая устойчивая сортировка
/// даёт другое отображение «юнит → клетка» на каждой ничьей, а ничьи здесь не
/// экзотика: группа, уже стоящая прямоугольником, даёт целые столбцы с равной
/// проекцией. Решение владельца от 2026-08-15 — следовать единственному
/// имеющемуся свидетельству скрипта.
///
/// Двоичный поиск оригинала (`:1841-1863`) сам по себе не «нижняя граница»: он
/// обрывается по `break` и оставляет `maxInd` там, где остановился, поэтому
/// результат на сериях равных не сводится к простому «вставить перед первым
/// равным». Отсюда и требование транскрипции, а не эквивалента.
pub fn sort_by_tag<T: Copy>(list: &mut [T], tag: impl Fn(T) -> Fx) {
    // curInd := minIndex to maxIndex; у нас диапазон = весь срез, minIndex = 0.
    for cur in 0..list.len() as isize {
        let key = tag(list[cur as usize]);
        let mut min_ind: isize = 0;
        let mut max_ind: isize = cur - 1;
        // misc.script:1841-1863
        while max_ind - min_ind > 0 {
            let ind = min_ind + (max_ind - min_ind) / 2;
            if key > tag(list[ind as usize]) {
                if ind < max_ind {
                    min_ind = ind + 1;
                } else {
                    break;
                }
            } else if ind > min_ind {
                max_ind = ind - 1;
            } else {
                max_ind = min_ind;
                break;
            }
        }
        // misc.script:1865-1879: строгое сравнение — вот он, переворот ничьих.
        if max_ind >= 0 {
            if key > tag(list[max_ind as usize]) {
                max_ind += 1;
            }
            if max_ind < cur {
                // for i := curInd downto maxInd+1 do swap(list[i-1], list[i])
                list[max_ind as usize..=cur as usize].rotate_right(1);
            }
        }
    }
}

/// `_misc_SortListByDirection` (`misc.script:1885-1906`): ключом становится
/// проекция позиции на `dir`, отсчитанная от `origin`
/// (`cos(angle)·distance` оригинала — это и есть скалярное произведение с
/// единичным `dir`), после чего список сортируется [`sort_by_tag`].
pub fn sort_by_direction<T: Copy>(list: &mut [T], origin: V2, dir: V2, pos: impl Fn(T) -> V2) {
    sort_by_tag(list, |e| {
        let d = pos(e) - origin;
        dir.x * d.x + dir.y * d.y
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use data::formation::index_of;

    fn find(sid: &str) -> Layout {
        layout(index_of(sid).expect(sid))
    }

    /// Шаг сетки — ровно 32 px у пехоты и 48 px у конницы
    /// (`docs/spec/formations.md` §16.2).
    #[test]
    fn pitch_is_exactly_32_and_48_px() {
        let inf = px(RADIUS_DEFAULT_PX);
        let horse = px(RADIUS_HORSE_PX);
        assert_eq!(inf, Fx::from_num(3) / 16, "10 px = 0.1875 тайла");
        assert_eq!(horse, Fx::from_num(9) / 32, "15 px = 0.28125 тайла");
        assert_eq!(pitch_px(inf), 32);
        assert_eq!(pitch_px(horse), 48);
        assert_eq!(cell_step(inf), Fx::from_num(3) / 5, "0.6 тайла");
        assert_eq!(cell_step(horse), Fx::from_num(9) / 10, "0.9 тайла");
    }

    /// Маска LINE36 (18×4) и контрольные координаты спеки §16.3:
    /// клетка (0,0) → −272 px по hdir и −16 px по dir; (1,17) → +272 и −48;
    /// офицерские (3,4) и (3,13) → ∓144 и −112.
    #[test]
    fn line36_cell_coordinates_match_spec() {
        let l = find("LINE36");
        assert_eq!((l.cols, l.rows), (18, 4));
        assert_eq!(l.soldier_cells.len(), 36);
        assert_eq!(l.officer_cells, vec![(3, 4), (3, 13)]);

        let anchor = V2::ZERO;
        let dir = V2::new(Fx::ZERO, Fx::ONE); // hdir = (1, 0)
        let at = |cell| slot(anchor, dir, 32, l.cols, l.rows, cell, false);
        assert_eq!(at((0, 0)), V2::new(px(-272), px(-16)));
        assert_eq!(at((1, 17)), V2::new(px(272), px(-48)));
        assert_eq!(at((3, 4)), V2::new(px(-144), px(-112)));
        assert_eq!(at((3, 13)), V2::new(px(144), px(-112)));
    }

    /// Заполнение идёт С ЗАДНЕЙ шеренги (`player.script:824`): 20 солдат в
    /// LINE36 дают 18 во второй строке и 2 в первой (спека §16.8).
    #[test]
    fn fill_starts_from_the_rear_rank() {
        let l = find("LINE36");
        assert_eq!(l.soldier_cells[0], (1, 0), "первым занимается тыл");
        assert_eq!(l.soldier_cells[17], (1, 17));
        assert_eq!(l.soldier_cells[18], (0, 0), "и только потом фронт");
        let first20 = &l.soldier_cells[..20];
        assert_eq!(first20.iter().filter(|(r, _)| *r == 1).count(), 18);
        assert_eq!(first20.iter().filter(|(r, _)| *r == 0).count(), 2);
    }

    /// Строка 0 — передняя шеренга: она ближе к точке приказа, чем тыл.
    #[test]
    fn row_zero_is_the_front_rank() {
        let l = find("LINE36");
        let dir = V2::new(Fx::ONE, Fx::ZERO);
        let front = slot(V2::ZERO, dir, 32, l.cols, l.rows, (0, 0), false);
        let back = slot(V2::ZERO, dir, 32, l.cols, l.rows, (3, 0), false);
        assert!(front.x > back.x, "front={front:?} back={back:?}");
    }

    /// `bCenter`: приказ движения кладёт строй ЗА точкой приказа, остановка —
    /// вокруг неё (`writemove.inc:88` против `:93`).
    #[test]
    fn center_flag_shifts_the_whole_grid() {
        let l = find("LINE36");
        let dir = V2::new(Fx::ONE, Fx::ZERO);
        let moved = slot(V2::ZERO, dir, 32, l.cols, l.rows, (0, 0), false);
        let stopped = slot(V2::ZERO, dir, 32, l.cols, l.rows, (0, 0), true);
        // Передняя шеренга: при движении — полшага ЗА точкой приказа
        // (2·0+1 = 1), при остановке — полторы шеренги ПЕРЕД центром
        // (2·0−4+1 = −3). Разница ровно rows/2 шага = 64 px.
        assert_eq!(moved.x, px(-16));
        assert_eq!(stopped.x, px(48));
    }

    /// LINE15: две пустые передние строки маски сохраняются — шеренга стоит
    /// на 2.5 шага позади точки приказа (спека §11.4).
    #[test]
    fn line15_keeps_empty_front_rows() {
        let l = find("LINE15");
        assert_eq!((l.cols, l.rows), (15, 5));
        assert!(
            l.soldier_cells.iter().all(|(r, _)| *r == 2),
            "все 15 мест — в третьей строке"
        );
        let dir = V2::new(Fx::ONE, Fx::ZERO);
        let s = slot(V2::ZERO, dir, 32, l.cols, l.rows, (2, 7), false);
        assert_eq!(s.x, px(-80), "2.5 шага = 80 px позади");
    }

    /// Шаг сборной группы — `unitRadius*4` БЕЗ множителя 0.8
    /// (`group.script:141-142` против `:134`): 40 px у пехоты, 60 у конницы.
    #[test]
    fn loose_group_pitch_is_wider_than_squad_pitch() {
        assert_eq!(group_pitch_px(px(RADIUS_DEFAULT_PX)), 40);
        assert_eq!(group_pitch_px(px(RADIUS_HORSE_PX)), 60);
        assert_eq!(pitch_px(px(RADIUS_DEFAULT_PX)), 32, "у отряда теснее");
    }

    /// Контрольные размеры сетки сборной группы (`_group_CalcColsRows`,
    /// прогон транскрипции по скрипту): один юнит — 1×1 (`orders.md` §7.5),
    /// меньше четырёх — одна шеренга, дальше строй вчетверо шире, чем глубже.
    #[test]
    fn group_cols_rows_matches_the_script() {
        assert_eq!(group_cols_rows(0), (0, 0));
        assert_eq!(group_cols_rows(1), (1, 1));
        assert_eq!(group_cols_rows(2), (2, 1));
        assert_eq!(group_cols_rows(3), (3, 1));
        assert_eq!(group_cols_rows(4), (4, 1));
        assert_eq!(group_cols_rows(5), (5, 1));
        assert_eq!(group_cols_rows(9), (5, 2));
        assert_eq!(group_cols_rows(12), (6, 2));
        assert_eq!(group_cols_rows(13), (7, 2));
        assert_eq!(group_cols_rows(16), (8, 2));
        assert_eq!(group_cols_rows(24), (8, 3));
        assert_eq!(group_cols_rows(35), (12, 3));
        assert_eq!(group_cols_rows(100), (20, 5));
        assert_eq!(group_cols_rows(110), (19, 6));
    }

    /// Клеток хватает всем (юнита без слота не бывает) и лишней шеренги нет.
    #[test]
    fn group_grid_always_fits_and_is_tight() {
        for n in 1..=2000u32 {
            let (cols, rows) = group_cols_rows(n);
            assert!(cols >= 1 && rows >= 1, "n={n}: {cols}x{rows}");
            assert!(cols * rows >= n, "n={n}: клеток {cols}x{rows} мало");
            assert_eq!(rows, n.div_ceil(cols), "n={n}: лишняя шеренга");
        }
    }

    /// Двоичная вставка скрипта НЕ устойчива: серия равных ключей
    /// ПЕРЕВОРАЧИВАЕТСЯ (`if tag > tag1`, misc.script:1869). Ручные прогоны
    /// оригинала: `[a,b]` → `[b,a]`, `[a,b,c]` → `[c,b,a]`.
    #[test]
    fn script_sort_reverses_ties() {
        let flat = |_: char| Fx::ZERO;
        let mut two = ['a', 'b'];
        sort_by_tag(&mut two, flat);
        assert_eq!(two, ['b', 'a']);
        let mut three = ['a', 'b', 'c'];
        sort_by_tag(&mut three, flat);
        assert_eq!(three, ['c', 'b', 'a']);
    }

    /// Полный перебор коротких списков: транскрипция скрипта — это в точности
    /// сортировка по возрастанию ключа с ПЕРЕВЁРНУТЫМИ сериями равных
    /// («анти-устойчивая»). Проверка нужна потому, что двоичный поиск
    /// оригинала (misc.script:1841-1863) обрывается по `break` и на глаз не
    /// сводится к «вставить перед первым равным»; тест доказывает, что
    /// сводится — и заодно ловит опечатку в транскрипции.
    #[test]
    fn script_sort_is_ascending_with_reversed_ties() {
        for len in 1..=6usize {
            let alphabet = 3i64;
            for code in 0..alphabet.pow(len as u32) {
                // Элемент = (порядковый номер, ключ): номер делает равные
                // элементы различимыми.
                let mut input: Vec<(usize, i64)> = Vec::new();
                let mut rest = code;
                for i in 0..len {
                    input.push((i, rest % alphabet));
                    rest /= alphabet;
                }
                let mut got = input.clone();
                sort_by_tag(&mut got, |e| Fx::from_num(e.1));
                // Эталон: устойчивая сортировка ВХОДА, развёрнутого задом
                // наперёд, — это и есть «равный ложится перед равными».
                let mut want = input.clone();
                want.reverse();
                want.sort_by_key(|e| e.1);
                assert_eq!(got, want, "len={len} code={code} вход={input:?}");
            }
        }
    }

    /// Тот самый спорный случай из `docs/port/questions.md`: квадрат 3×3
    /// фронтом на восток. Проекция на `−dir` у целой колонки одинакова, и
    /// скрипт кладёт колонку В ОБРАТНОМ порядке, поэтому передняя шеренга
    /// (первые `cols = 5` элементов) — **{8,5,2,7,4}**, а не {2,5,8,1,4},
    /// который дала бы устойчивая сортировка.
    #[test]
    fn square_of_nine_deals_the_front_rank_as_the_script_does() {
        let half = Fx::from_num(1) / 2;
        let pos = |k: i64| {
            V2::new(
                Fx::from_num(5 + k % 3) + half,
                Fx::from_num(20 + k / 3) + half,
            )
        };
        let goal = V2::new(Fx::from_num(40) + half, Fx::from_num(21) + half);
        let dir = V2::new(Fx::ONE, Fx::ZERO); // фронт на восток
        let back = V2::new(-dir.x, -dir.y);
        let mut order: Vec<i64> = (0..9).collect();
        sort_by_direction(&mut order, goal, back, pos);
        assert_eq!(order, vec![8, 5, 2, 7, 4, 1, 6, 3, 0]);

        // Внутри шеренги — вторая сортировка, по `hdir` (squad.script:247).
        let hdir = V2::new(dir.y, -dir.x);
        let (cols, rows) = group_cols_rows(9);
        assert_eq!((cols, rows), (5, 2));
        let mut ranks = order.chunks_mut(cols as usize);
        let front = ranks.next().unwrap();
        sort_by_direction(front, goal, hdir, pos);
        assert_eq!(front, [7, 8, 4, 5, 2]);
        let rear = ranks.next().unwrap();
        sort_by_direction(rear, goal, hdir, pos);
        assert_eq!(rear, [6, 3, 0, 1]);
    }

    /// Кавалерийский клин: 34×8, 160 мест, офицерских клеток нет.
    #[test]
    fn cavalry_wedge_has_no_officer_cells() {
        let l = find("TRI");
        assert_eq!((l.cols, l.rows), (34, 8));
        assert_eq!(l.soldier_cells.len(), 160);
        assert!(l.officer_cells.is_empty());
        assert!(!l.def().can_hold(), "кавалерия в hold не входит");
    }
}
