//! Куда встанет здание под курсором: подтяжка призрака к ближайшей допустимой
//! полуклетке и привязка шахты к залежи.
//!
//! Разбор — `docs/spec/build-ghost.md` §6, §6.1 и `docs/spec/mines-fields.md`
//! §3.4 (находки 5 и 6 ревизии `docs/spec/revision-lib-vs-sim.md` §8).
//!
//! Оригинал ведёт призрака каждый кадр GUI (`_misc_GUIProgressPickedBldUID`,
//! `lib/miscext2.script:1023-1199`) и разветвляется по `usage`:
//!
//! * стена и ворота (`:1043-1095`) — своя ломаная `gWallCluster`, подтяжкой не
//!   пользуются вовсе (у нас — [`crate::logic::walls`]);
//! * шахта (`:1098-1133`) — призрак ПРЫГАЕТ в центр найденной залежи
//!   ([`find_mine_position`]), а не нашлось — стоит в клетке под курсором и
//!   красный (`:1130-1131`);
//! * всё остальное (`:1135-1140`) — `_misc_GetAdjustedBuildingPos`
//!   ([`adjusted_anchor`]); не подошла ни одна из 25 клеток — призрак садится
//!   в СЫРУЮ точку курсора, без дискретизации (`:1139`, комментарий автора
//!   оригинала — `// experiment`).
//!
//! Тот же разбор повторяется при клике (`gui/menu.inc/onmousedown.inc:147-267`),
//! причём позиция берётся С ПРИЗРАКА (`:154-155`), а класс шахты подменяется по
//! типу залежи (`:229-231`). Поэтому здесь ОДНА функция [`plan`] на оба места:
//! разъехавшись, призрак врал бы про место и про само здание.
//!
//! Bevy и ассетов тут нет — только правило; рисование — `buildings.rs`,
//! отправка команды — `unitpanel.rs`.

use sim::economy::{RES_COAL, RES_GOLD, RES_IRON};
use sim::{building, Fx, PlaceError, World, V2};

/// Смещения подбора соседней полуклетки, В ПОЛУКЛЕТКАХ и ровно в том порядке,
/// в каком их перебирает `_misc_GetAdjustedBuildingPos`
/// (`lib/miscext2.script:981-1017`): первое подошедшее выигрывает.
///
/// В оригинале смещения записаны в тайлах (`inx-0.5`, `inx+1`), а координата к
/// этому моменту уже дискретизирована в центр полуклетки
/// (`miscext2.script:1030-1031`), поэтому полтайла — это ровно одна полуклетка,
/// а тайл — две. Считаем в целых полуклетках: так подбор не зависит от
/// округления дробей и ложится на сетку, на которой ядро держит здания
/// ([`sim::building::half_cell_of`]).
///
/// Порядок ВАЖЕН и проверяется тестом: при двух одинаково пригодных клетках
/// игрок оригинала видит призрак слева, а не справа.
pub const ADJUST_OFFSETS: [(i32, i32); 25] = [
    // (0,0) — сама клетка курсора (miscext2.script:981)
    (0, 0),
    // ±0.5 по одной оси (:990-993)
    (-1, 0),
    (1, 0),
    (0, -1),
    (0, 1),
    // ±0.5 по обеим (:995-998)
    (-1, -1),
    (-1, 1),
    (1, -1),
    (1, 1),
    // ±1 по одной оси (:1000-1003)
    (-2, 0),
    (2, 0),
    (0, -2),
    (0, 2),
    // 1 и 0.5 вперемешку (:1005-1012)
    (-2, -1),
    (-2, 1),
    (-1, -2),
    (1, -2),
    (2, -1),
    (2, 1),
    (-1, 2),
    (1, 2),
    // ±1 по обеим (:1014-1017)
    (-2, -2),
    (-2, 2),
    (2, -2),
    (2, 2),
];

/// Радиус поиска залежи под шахту: `gc_gameplay_findminepositionradius = 1.5`
/// тайла (`dmscript.global:206`; вызовы — `miscext2.script:1102`,
/// `onmousedown.inc:215`).
pub fn mine_search_radius() -> Fx {
    Fx::from_num(3) / 2
}

/// sid шахты по типу залежи: `gc_basename_minegold/mineiron/minecoal`
/// (`dmscript.global:955-957`), выбор — `onmousedown.inc:229-231`.
///
/// Кнопка в панели крестьянина ОДНА (`eurgol`, `country.script:2944`), а
/// конкретное здание определяет залежь под курсором; `euriro`/`eurcoa` в
/// сетке построек не показываются вовсе (`data/src/nation.rs:1397-1399`,
/// категория `NOCAT`).
pub fn mine_sid(kind: u8) -> Option<&'static str> {
    match kind {
        RES_GOLD => Some("eurgol"),
        RES_IRON => Some("euriro"),
        RES_COAL => Some("eurcoa"),
        // `else ErrorLog(...)` (onmousedown.inc:232-233) — залежью прочие
        // ресурсы не бывают.
        _ => None,
    }
}

/// Индекс класса здания по sid ГЛАЗАМИ нации `cid`: национальный вариант, если
/// у этой нации свои числа, иначе общий (`_unit_ConvertObjSIDToID`,
/// ср. [`sim::classgen::building_index_for`]).
///
/// Нацию учитывать обязательно: один и тот же sid живёт в справочнике дважды —
/// у украинского `ukrwwa` 2500 hp и 12 дерева (`unit.script:2289, 2292`)
/// против 1500 и 10 у остальных 22 наций (`:2287, 2290`). Поиск «первый по
/// sid» отдавал бы Украине чужой класс — чужие числа и чужой меш.
///
/// Обход линейный, а не двоичный (в отличие от
/// [`sim::classgen::building_index_for`], который знает про сортировку
/// таблицы): цена — сотни элементов раз в кадр, зато функция не зависит от
/// того, как справочник собран.
pub fn class_by_sid(w: &World, sid: &str, cid: u8) -> Option<u16> {
    let mut common = None;
    for (i, c) in w.building_classes.iter().enumerate() {
        if c.sid != sid {
            continue;
        }
        match c.cid {
            Some(n) if n == cid => return Some(i as u16),
            None => common = Some(i as u16),
            _ => {}
        }
    }
    common
}

/// Найденная залежь: тип ресурса и её позиция.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MineSpot {
    pub kind: u8,
    pub pos: V2,
}

/// `_unit_FindMinePositionAndType` (`lib/unit.script:6631-6672`): БЛИЖАЙШАЯ
/// залежь золота/железа/угля в радиусе `radius` вокруг точки.
///
/// Кандидатов даёт `_misc_MakeListEnvironmentInRadius(..., bcheckdist = True,
/// …, bincludemines = True, …)` (`:6643`, тело — `misc.script:2684-2729`):
/// отсечение по КРУГУ (`dist² <= r²`, `:2719`, граница включительная) и только
/// руда. Победителя выбирает строгое `tmpDist < minDist` (`:6649`).
///
/// **Тай-брейк — наш** (`docs/spec/revision-lib-vs-sim.md` §13): оригинал
/// обходит список от конца к началу (`for i := GetCount-1 downto 0`, `:6645`),
/// и при равных дистанциях побеждает элемент, попавший в список ПОСЛЕДНИМ —
/// то есть порядок ячеек решётки окружения. Порядка ячеек у нас нет (обход
/// идёт по индексам узлов), поэтому берём первый из равных по порядку обхода.
/// Наблюдаемо это только на двух залежах, стоящих строго на равном расстоянии
/// от курсора.
pub fn find_mine_position(
    deposits: impl IntoIterator<Item = (u8, V2)>,
    at: V2,
    radius: Fx,
) -> Option<MineSpot> {
    let r2 = radius * radius;
    let mut best: Option<(Fx, MineSpot)> = None;
    for (kind, pos) in deposits {
        if mine_sid(kind).is_none() {
            continue;
        }
        let d = pos - at;
        let d2 = d.x * d.x + d.y * d.y;
        if d2 > r2 {
            continue;
        }
        if best.is_none_or(|(bd, _)| d2 < bd) {
            best = Some((d2, MineSpot { kind, pos }));
        }
    }
    best.map(|(_, spot)| spot)
}

/// Залежи мира как вход для [`find_mine_position`].
///
/// Мёртвые узлы и узлы вне ресурсной решётки (`grid_cell = None`, то есть
/// `TRes.resgrid = -1`, `res.script:80-104`) отсеиваются здесь же: у оригинала
/// они физически не лежат в `gResGrid`, поэтому радиусный запрос их не видит
/// (`misc.script:2700-2721`).
pub fn deposits_of(w: &World) -> impl Iterator<Item = (u8, V2)> + '_ {
    w.nodes
        .iter()
        .filter(|n| n.alive && n.grid_cell.is_some())
        .map(|n| (n.kind, n.pos))
}

/// Подбор соседней полуклетки, `_misc_GetAdjustedBuildingPos`
/// (`lib/miscext2.script:979-1019`): первая по [`ADJUST_OFFSETS`] клетка, где
/// `can` говорит «да». `None` — не подошла ни одна из 25.
pub fn adjusted_anchor(
    anchor: (i32, i32),
    mut can: impl FnMut((i32, i32)) -> bool,
) -> Option<(i32, i32)> {
    ADJUST_OFFSETS
        .iter()
        .map(|(dx, dz)| (anchor.0 + dx, anchor.1 + dz))
        .find(|cell| can(*cell))
}

/// Можно ли поставить здание В ЭТОЙ ТОЧКЕ — вердикт цвета призрака.
///
/// Спрашивается ядро ([`sim::World::can_place_building`]), то есть своих
/// правил размещения у клиента по-прежнему нет. Из его ответа выброшен ровно
/// один вариант — [`sim::PlaceError::NoResources`]: у оригинала место считает
/// `_misc_CanPlaceBuilding` (misc.script:4638-5060), а она про деньги не знает
/// вовсе (`build-panel-availability.md` §3.6, §7). Красный призрак — отказ ПО
/// МЕСТУ и только по месту: пустой карман ловится РАНЬШЕ, на входе в режим
/// (`eventunitcontrol.inc:483`), а если деньги кончились, ПОКА призрак висел,
/// он остаётся зелёным и молча не закладывает фундамент (`player.script:1484`).
///
/// Порядок проверок ядра это позволяет: цена смотрится ПОСЛЕ геометрии
/// (`world.rs:1630-1642`), поэтому `Err(NoResources)` означает «место
/// хорошее».
pub fn place_ok(world: &World, side: u8, class: u16, pos: V2) -> bool {
    !matches!(
        world.can_place_building(side, class, pos),
        Err(e) if e != PlaceError::NoResources
    )
}

/// Решение кадра: что и куда ставится под курсором.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacePlan {
    /// Класс здания для КОМАНДЫ. Для шахты — ПОДМЕНЁННЫЙ по типу залежи
    /// (`onmousedown.inc:229-231`), для остальных тот же, что в панели.
    pub class: u16,
    /// Класс, которым РИСУЕТСЯ призрак, — всегда класс кнопки панели.
    ///
    /// Разведены не по прихоти: объект-призрак создаётся ОДИН раз, при нажатии
    /// кнопки, по её `sid` (`eventunitcontrol.inc:472, 490`), а покадровая
    /// ветка шахты (`miscext2.script:1098-1133`) объект только ДВИГАЕТ и
    /// красит — ни `sid`, ни хэндл она не трогает. Подмена
    /// `sid := gc_basename_mineiron` живёт исключительно в
    /// `onmousedown.inc:229-231`, то есть уже ПОСЛЕ нажатия мыши. Значит над
    /// железной залежью в оригинале висит модель ЗОЛОТОЙ шахты, а строится
    /// `euriro`, — и меши у трёх шахт разные (`eurgol.osm` 82 092 Б,
    /// `euriro.osm` 104 596 Б, `eurcoa.osm` 122 652 Б).
    ///
    /// На вердикт это не влияет: маски столкновений всех трёх шахт совпадают
    /// (`objects/buildings/eurgol.prop` / `euriro.prop` / `eurcoa.prop`,
    /// секция `collisionmaskproperty`).
    pub ghost_class: u16,
    /// Точка для команды — ровно то, что оригинал берёт с призрака
    /// (`onmousedown.inc:154-155`).
    pub pos: V2,
    /// Где рисовать призрак. Совпадает с [`PlacePlan::pos`] везде, кроме двух
    /// случаев: не подошла ни одна клетка (сырой курсор) и шахта на залежи
    /// (центр полуклетки, в которую ядро посадит здание, — см. [`plan`]).
    pub draw: V2,
    /// Место годится: `bavailable` оригинала (`miscext2.script:1192-1196`).
    /// У шахты сюда же входит «залежь под курсором есть» (`bBadPosition`,
    /// `onmousedown.inc:216-217`).
    pub ok: bool,
}

/// Разбор кадра для класса `class` при сыром (недискретизированном) курсоре
/// `raw` — ветвление `_misc_GUIProgressPickedBldUID` по `usage`
/// (`miscext2.script:1039-1140`).
///
/// `raw` уже зажат в карту (`_misc_NormalizePosToMap`, `misc.script:76-86`);
/// дискретизацию в полуклетку (`floor(p*2)/2+0.25`, `:1030-1031`) делает сама
/// функция — она же нужна ей для подбора соседей.
pub fn plan(world: &World, side: u8, class: u16, raw: V2) -> Option<PlacePlan> {
    let bc = world.building_classes.get(class as usize)?;
    let anchor = building::half_cell_of(world.map.clamp(raw));
    let cell = building::half_cell_center(anchor.0, anchor.1);
    // Призрак всегда рисуется классом КНОПКИ: объект создан один раз по её
    // `sid` (`eventunitcontrol.inc:472, 490`) и переживает любые движения
    // курсора — см. [`PlacePlan::ghost_class`].
    let ghost_class = class;

    // Шахта: призрак прыгает на залежь, класс КОМАНДЫ берётся по её типу.
    if bc.usage == building::USAGE_MINE {
        // Нация призрака — та, чьими глазами он выбран: у класса кнопки это
        // `cid` (общий вариант — `None`), тогда берём нацию игрока. Это и есть
        // `gint_gui_pickedbldcid` оригинала (`onmousedown.inc:253`).
        let cid = bc.cid.unwrap_or(world.player(side).nation);
        let Some(spot) = find_mine_position(deposits_of(world), cell, mine_search_radius()) else {
            // `reshnd = 0` — `bavailable := False`, призрак остаётся в клетке
            // под курсором (`miscext2.script:1130-1131`: сырой курсор здесь НЕ
            // перечитывается, в отличие от ветки обычного здания).
            return Some(PlacePlan {
                class,
                ghost_class,
                pos: cell,
                draw: cell,
                ok: false,
            });
        };
        let Some(built) = mine_sid(spot.kind).and_then(|sid| class_by_sid(world, sid, cid)) else {
            // Класса шахты этого вида в справочнике нет вовсе — строить нечего.
            // Молчаливая подстановка кнопочного класса поставила бы на железе
            // ЗОЛОТУЮ шахту, то есть ровно тот баг, ради которого кирпич и
            // заведён (`revision-lib-vs-sim.md` §8.2).
            return Some(PlacePlan {
                class,
                ghost_class,
                pos: cell,
                draw: cell,
                ok: false,
            });
        };
        // РАСХОЖДЕНИЕ С ОРИГИНАЛОМ (не решение клиента, а форма ядра): оригинал
        // сажает шахту в ТОЧНЫЕ координаты залежи (`onmousedown.inc:215` их не
        // квантует, в отличие от `:245-246`), а наше здание хранит только
        // полуклетку-якорь (`sim::Building::anchor`) — команду с любой точкой
        // ядро всё равно снапит. Рисуем призрак там, где здание и окажется,
        // иначе он прыгал бы на четверть тайла в момент клика.
        let mine_anchor = building::half_cell_of(spot.pos);
        return Some(PlacePlan {
            class: built,
            ghost_class,
            pos: spot.pos,
            draw: building::half_cell_center(mine_anchor.0, mine_anchor.1),
            // Вердикт считается по классу, который БУДЕТ построен; на деле он
            // тот же, что у кнопки, — маски столкновений всех трёх шахт
            // совпадают (`eurgol.prop` / `euriro.prop` / `eurcoa.prop`).
            ok: place_ok(world, side, built, spot.pos),
        });
    }

    // Стена и ворота: своя ветка (`miscext2.script:1043-1095`), подбора
    // соседней клетки у неё нет. Сюда попадают только ворота — ломаную ведёт
    // `logic::walls`.
    if bc.is_wall() {
        return Some(PlacePlan {
            class,
            ghost_class,
            pos: cell,
            draw: cell,
            ok: place_ok(world, side, class, cell),
        });
    }

    match adjusted_anchor(anchor, |(hx, hz)| {
        place_ok(world, side, class, building::half_cell_center(hx, hz))
    }) {
        Some((hx, hz)) => {
            let pos = building::half_cell_center(hx, hz);
            Some(PlacePlan {
                class,
                ghost_class,
                pos,
                draw: pos,
                ok: true,
            })
        }
        // Не подошла ни одна клетка: `bavailable = False`, и призрак садится в
        // СЫРУЮ точку курсора, без дискретизации (`miscext2.script:1138-1140`).
        None => Some(PlacePlan {
            class,
            ghost_class,
            pos: cell,
            draw: raw,
            ok: false,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sim::building::{BuildingClass, Footprint};
    use sim::Map;

    /// Порядок 25 смещений — буквально список оригинала
    /// (`miscext2.script:981-1017`), переписанный в полуклетки.
    #[test]
    fn adjust_offsets_repeat_the_original_order() {
        // Слева — тайлы оригинала, справа — наши полуклетки.
        let orig: [(f32, f32); 25] = [
            (0.0, 0.0),
            (-0.5, 0.0),
            (0.5, 0.0),
            (0.0, -0.5),
            (0.0, 0.5),
            (-0.5, -0.5),
            (-0.5, 0.5),
            (0.5, -0.5),
            (0.5, 0.5),
            (-1.0, 0.0),
            (1.0, 0.0),
            (0.0, -1.0),
            (0.0, 1.0),
            (-1.0, -0.5),
            (-1.0, 0.5),
            (-0.5, -1.0),
            (0.5, -1.0),
            (1.0, -0.5),
            (1.0, 0.5),
            (-0.5, 1.0),
            (0.5, 1.0),
            (-1.0, -1.0),
            (-1.0, 1.0),
            (1.0, -1.0),
            (1.0, 1.0),
        ];
        for (i, (dx, dz)) in orig.iter().enumerate() {
            assert_eq!(
                ADJUST_OFFSETS[i],
                ((dx * 2.0) as i32, (dz * 2.0) as i32),
                "смещение №{i} разошлось с оригиналом"
            );
        }
        let mut seen = ADJUST_OFFSETS.to_vec();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), 25, "смещения обязаны быть различными");
    }

    /// Клетка под курсором свободна — подбора не происходит вовсе
    /// (`miscext2.script:981-985`).
    #[test]
    fn adjusted_anchor_keeps_the_cursor_cell() {
        assert_eq!(adjusted_anchor((7, 9), |_| true), Some((7, 9)));
    }

    /// При нескольких пригодных выигрывает первая ПО ПОРЯДКУ оригинала:
    /// левый сосед раньше правого, полтайла раньше тайла.
    #[test]
    fn adjusted_anchor_takes_the_first_by_original_order() {
        // Свободны и левая, и правая половинки — берётся левая (:990 против :991).
        let free = [(-1, 0), (1, 0)];
        assert_eq!(
            adjusted_anchor((0, 0), |c| free.contains(&c)),
            Some((-1, 0))
        );

        // Полтайла вниз (:993) раньше, чем тайл влево (:1000).
        let free = [(0, 1), (-2, 0)];
        assert_eq!(adjusted_anchor((0, 0), |c| free.contains(&c)), Some((0, 1)));

        // Диагональ в полтайла (:995) раньше оси в тайл (:1000).
        let free = [(-1, -1), (0, -2)];
        assert_eq!(
            adjusted_anchor((0, 0), |c| free.contains(&c)),
            Some((-1, -1))
        );

        // Дальний угол (:1014) — последняя надежда, но всё-таки находится.
        let free = [(-2, -2)];
        assert_eq!(
            adjusted_anchor((0, 0), |c| free.contains(&c)),
            Some((-2, -2))
        );
    }

    /// Ни одна из 25 не подошла — `None` (дальше зовущий ставит призрак в
    /// сырую точку курсора, `miscext2.script:1138-1139`).
    #[test]
    fn adjusted_anchor_gives_up_after_25_tries() {
        let mut tries = 0;
        let got = adjusted_anchor((3, 3), |_| {
            tries += 1;
            false
        });
        assert_eq!(got, None);
        assert_eq!(tries, 25, "проб ровно 25 — столько строк в оригинале");
    }

    /// За пределы 25 клеток подбор не выходит: максимум — тайл по каждой оси.
    #[test]
    fn adjusted_anchor_stays_within_one_tile() {
        for (dx, dz) in ADJUST_OFFSETS {
            assert!(
                dx.abs() <= 2 && dz.abs() <= 2,
                "смещение {dx},{dz} дальше тайла"
            );
        }
    }

    #[test]
    fn mine_sid_by_deposit_type() {
        assert_eq!(mine_sid(RES_GOLD), Some("eurgol"));
        assert_eq!(mine_sid(RES_IRON), Some("euriro"));
        assert_eq!(mine_sid(RES_COAL), Some("eurcoa"));
        for kind in [
            sim::economy::RES_FOOD,
            sim::economy::RES_WOOD,
            sim::economy::RES_STONE,
        ] {
            assert_eq!(mine_sid(kind), None, "ресурс {kind} залежью не бывает");
        }
    }

    fn v(x: f32, y: f32) -> V2 {
        V2::new(Fx::from_num(x), Fx::from_num(y))
    }

    /// Берётся БЛИЖАЙШАЯ залежь, а не первая попавшаяся (`unit.script:6649`).
    #[test]
    fn find_mine_takes_the_nearest_deposit() {
        let deposits = [
            (RES_GOLD, v(11.0, 10.0)),
            (RES_COAL, v(10.2, 10.0)),
            (RES_IRON, v(10.6, 10.0)),
        ];
        let got = find_mine_position(deposits, v(10.0, 10.0), mine_search_radius());
        assert_eq!(
            got,
            Some(MineSpot {
                kind: RES_COAL,
                pos: v(10.2, 10.0)
            })
        );
    }

    /// Радиус — круг 1.5 тайла, граница включительная (`misc.script:2719`:
    /// `dist² <= r²`).
    #[test]
    fn find_mine_respects_the_radius() {
        let r = mine_search_radius();
        assert!(find_mine_position([(RES_GOLD, v(1.5, 0.0))], V2::ZERO, r).is_some());
        assert!(find_mine_position([(RES_GOLD, v(1.51, 0.0))], V2::ZERO, r).is_none());
        // Диагональ считается по кругу, а не по осям: (1.2, 1.2) — это 1.697.
        assert!(find_mine_position([(RES_GOLD, v(1.2, 1.2))], V2::ZERO, r).is_none());
    }

    /// Дерево, камень и пшеница шахте не залежь (`bincludemines = True` и
    /// только он, `unit.script:6643`).
    #[test]
    fn find_mine_ignores_other_resources() {
        let deposits = [
            (sim::economy::RES_WOOD, v(0.1, 0.0)),
            (sim::economy::RES_STONE, v(0.2, 0.0)),
            (sim::economy::RES_FOOD, v(0.3, 0.0)),
            (RES_IRON, v(1.0, 0.0)),
        ];
        let got = find_mine_position(deposits, V2::ZERO, mine_search_radius());
        assert_eq!(got.map(|s| s.kind), Some(RES_IRON));
    }

    /// Мир с тремя шахтами и одной залежью. Порядок классов — как у ядра (по
    /// sid): eurcoa, eurgol, euriro; кнопка панели — всегда `eurgol`.
    fn mine_world(kind: u8, deposit: V2) -> World {
        let classes: Vec<BuildingClass> = ["eurcoa", "eurgol", "euriro"]
            .iter()
            .map(|sid| {
                let mut c = BuildingClass::simple(sid, 2500, Footprint::rect(2, 2));
                c.usage = building::USAGE_MINE;
                c.clearance = 0;
                c
            })
            .collect();
        let mut w = World::new(1, Map::open(64, 64), Vec::new()).with_building_classes(classes);
        w.spawn_resource_node(kind, deposit, 1);
        w
    }

    #[test]
    fn plan_swaps_the_mine_class_by_deposit_type() {
        let deposit = v(20.3, 20.8);
        for (kind, sid) in [
            (RES_GOLD, "eurgol"),
            (RES_IRON, "euriro"),
            (RES_COAL, "eurcoa"),
        ] {
            let w = mine_world(kind, deposit);
            let button = class_by_sid(&w, "eurgol", 0).expect("кнопка золотой шахты");
            let got = plan(&w, 0, button, v(20.0, 21.0)).expect("план есть");
            let want = class_by_sid(&w, sid, 0).expect("класс шахты");
            assert_eq!(got.class, want, "залежь {kind} должна дать {sid}");
            assert!(got.ok, "на залежи шахту ставить можно");
            // Призрак прыгнул на залежь: полуклетка та же, что у неё.
            assert_eq!(
                building::half_cell_of(got.draw),
                building::half_cell_of(deposit)
            );
            assert_eq!(got.pos, deposit, "команде уходит точка залежи");
            assert_eq!(
                got.ghost_class, button,
                "а МОДЕЛЬ призрака остаётся кнопочной: объект создан один раз \
                 по sid кнопки (eventunitcontrol.inc:490), ветка шахты \
                 (miscext2.script:1098-1133) его только двигает, и подмена sid \
                 живёт только в onmousedown.inc:229-231"
            );
        }
    }

    /// Модель призрака не меняется НИ В ОДНОЙ ветке разбора: и на залежи, и
    /// без неё, и у обычного здания рисуется класс кнопки.
    #[test]
    fn ghost_class_is_always_the_button_class() {
        let deposit = v(20.3, 20.8);
        let w = mine_world(RES_COAL, deposit);
        let button = class_by_sid(&w, "eurgol", 0).expect("кнопка золотой шахты");
        // На залежи: строится угольная, рисуется золотая.
        let on = plan(&w, 0, button, v(20.0, 21.0)).expect("план есть");
        assert_ne!(on.class, on.ghost_class, "строится не то, что нарисовано");
        assert_eq!(on.ghost_class, button);
        // Вне залежи: и то и другое — кнопочный класс.
        let off = plan(&w, 0, button, v(40.0, 40.0)).expect("план есть");
        assert_eq!((off.class, off.ghost_class), (button, button));

        // Обычное здание: подмены нет вовсе.
        let mut house = BuildingClass::simple("aushou", 1000, Footprint::single());
        house.clearance = 0;
        let w = World::new(1, Map::open(64, 64), Vec::new()).with_building_classes(vec![house]);
        let got = plan(&w, 0, 0, v(20.3, 20.8)).expect("план есть");
        assert_eq!((got.class, got.ghost_class), (0, 0));
    }

    /// Класса шахты этого вида в справочнике нет — призрак красный, а не
    /// «поставим золотую на железе».
    #[test]
    fn plan_refuses_a_mine_without_its_class() {
        let deposit = v(20.3, 20.8);
        let mut gold = BuildingClass::simple("eurgol", 2500, Footprint::rect(2, 2));
        gold.usage = building::USAGE_MINE;
        gold.clearance = 0;
        let mut w = World::new(1, Map::open(64, 64), Vec::new()).with_building_classes(vec![gold]);
        w.spawn_resource_node(RES_IRON, deposit, 1);
        let got = plan(&w, 0, 0, v(20.0, 21.0)).expect("план есть");
        assert_eq!(got.class, 0, "класс кнопки не подменён");
        assert!(!got.ok, "железную шахту ставить нечем");
    }

    /// Залежи под курсором нет — класс остаётся кнопочным, призрак стоит в
    /// клетке курсора и красный (`miscext2.script:1130-1131`).
    #[test]
    fn plan_refuses_a_mine_without_a_deposit() {
        let w = mine_world(RES_GOLD, v(40.0, 40.0));
        let button = class_by_sid(&w, "eurgol", 0).expect("кнопка золотой шахты");
        let raw = v(20.3, 21.7);
        let got = plan(&w, 0, button, raw).expect("план есть");
        assert_eq!(got.class, button);
        assert!(!got.ok);
        let cell = building::half_cell_of(raw);
        assert_eq!(got.draw, building::half_cell_center(cell.0, cell.1));
        assert_eq!(got.pos, got.draw);
    }

    /// Обычное здание: занятая клетка курсора уводит призрак на соседнюю
    /// полуклетку, а не краснеет на месте.
    #[test]
    fn plan_pulls_a_house_to_a_free_half_cell() {
        let mut house = BuildingClass::simple("aushou", 1000, Footprint::single());
        house.clearance = 0;
        let mut w = World::new(1, Map::open(64, 64), Vec::new()).with_building_classes(vec![house]);
        // Занимаем ровно клетку под курсором.
        let raw = v(20.3, 20.3);
        let cell = building::half_cell_of(raw);
        w.place_building(0, 0, building::half_cell_center(cell.0, cell.1))
            .expect("здание-препятствие поставлено");

        let got = plan(&w, 0, 0, raw).expect("план есть");
        assert!(got.ok, "подтяжка обязана найти свободную клетку");
        assert_eq!(got.pos, got.draw);
        let cell2 = building::half_cell_of(got.pos);
        assert_ne!(cell2, cell, "призрак сошёл с занятой клетки");
        assert_eq!(
            (cell2.0 - cell.0, cell2.1 - cell.1),
            (-1, 0),
            "первый по порядку сосед — левый (miscext2.script:990)"
        );
    }

    /// Курсор в чистом поле — призрак стоит ровно в своей клетке.
    #[test]
    fn plan_keeps_a_house_under_the_cursor_when_free() {
        let mut house = BuildingClass::simple("aushou", 1000, Footprint::single());
        house.clearance = 0;
        let w = World::new(1, Map::open(64, 64), Vec::new()).with_building_classes(vec![house]);
        let raw = v(20.3, 20.8);
        let cell = building::half_cell_of(raw);
        let got = plan(&w, 0, 0, raw).expect("план есть");
        assert!(got.ok);
        assert_eq!(got.pos, building::half_cell_center(cell.0, cell.1));
        assert_eq!(got.draw, got.pos);
    }

    /// Не подошла ни одна из 25 клеток — призрак садится в СЫРУЮ точку
    /// курсора, без дискретизации (`miscext2.script:1138-1140`, `// experiment`
    /// автора оригинала).
    #[test]
    fn plan_falls_back_to_the_raw_cursor() {
        // Здание заведомо больше карты: ни одно из 25 смещений не поможет.
        let huge = BuildingClass::simple("aushou", 1000, Footprint::rect(200, 200));
        let w = World::new(1, Map::open(64, 64), Vec::new()).with_building_classes(vec![huge]);
        let raw = v(20.3, 20.8);
        let got = plan(&w, 0, 0, raw).expect("план есть");
        assert!(!got.ok, "поставить негде");
        assert_eq!(got.draw, raw, "сырая точка курсора, без дискретизации");
        let cell = building::half_cell_of(raw);
        assert_eq!(
            got.pos,
            building::half_cell_center(cell.0, cell.1),
            "команде всё равно уходит клетка — фундамент ядро держит на сетке"
        );
    }
}
