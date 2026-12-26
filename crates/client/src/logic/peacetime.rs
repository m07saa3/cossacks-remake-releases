//! Видимость перемирия: пограничные столбы `ptborder` и строка HUD
//! «Осталось мира» (спека `docs/spec/match-options.md` §2.3, §2.5, §2.6).
//!
//! Пути ссылок — от `D:\SteamLibrary\steamapps\common\Cossacks 3\`.
//!
//! # Почему это клиент, а не ядро
//!
//! Столбы у оригинала — игровые объекты служебного игрока `misc`
//! (`gc_playerind_misc = 13`), но **чистая декорация**: маска занятости
//! выключена (`objects/ref/refmisc.prop:39-40`,
//! `collisionmaskproperty.Enabled = False`), футпринта нет, габарит —
//! AABB `±0.08 × ±0.08` тайла (`objects/misc/ptborder.prop:19-28`). Границу
//! нельзя ни проломить, ни на неё опереться: между столбами метровые проёмы.
//! Поэтому в `World` их нет (вердикт N-K9, `crates/sim/src/territory.rs`
//! «Чего здесь нет»), и клиент рисует их сам — по той же сетке владения
//! [`sim::Territory`], из которой оригинал их и раскладывает.
//!
//! # Раскладка (`SetupBorderObjects`, `common.inc/dogenerate.inc:1430-1527`)
//!
//! Обход `i` (X) снаружи, `j` (Y) внутри по всем ячейкам сетки. У ячейки
//! проверяются ДВА ребра: правое (`i` ↔ `i+1`, :1435) и нижнее (`j` ↔ `j+1`,
//! :1475). Ребро с РАЗНЫМИ владельцами по сторонам получает отрезок столбов:
//!
//! * концы отрезка — углы ячейки: `_misc_ScanGridIndicesToPos(i+0.5, j∓0.5)`
//!   (:1440-1441), то есть в наших координатах ровно `x = (i+1)·4`,
//!   `z ∈ [j·4, (j+1)·4]`;
//! * шаг `cBorderObjDist = 1` тайл (:416), число промежутков
//!   `count = ceil(|z1−z0| / 1) = 4` (:1443), поэтому на ребре пять точек
//!   `k = 0..4` — обе угловые и три внутренние;
//! * `minInd`/`maxInd` (:1446-1460, :1486-1510) подрезают концы там, где
//!   угловой столб уже поставит СОСЕДНЕЕ ребро: это защита от дублей, а не
//!   геометрия (спека §2.3);
//! * точка вне карты не ставится вовсе (:1465, :1515 — `Abs(x) < W div 2`).
//!
//! Обе ветки несимметричны, и это не опечатка разведки: вертикальная ветка
//! смотрит только на продолжение СВОЕГО ребра вверх (:1449), а горизонтальная
//! — и на продолжение влево (:1492), и на вертикальные рёбра в своих концах
//! (:1496, :1507). Так и должно быть: вертикальные рёбра ставятся раньше
//! горизонтальных в том же обходе, поэтому дубли снимает вторая ветка.
//!
//! # Мир без территорий (N-K24)
//!
//! Сетка владения бывает пустой (партия без стартовых точек, корпус реплеев),
//! и это НЕ «перемирие без границ», а «вся карта ничейная»: `FillOwnerMap`
//! кладёт `owner := −1` во ВСЕ ячейки (`dogenerate.inc:1377`) и без точек
//! такими их и оставляет (:1381-1389). Ядро в таком мире не защищает никого —
//! урон идёт (`miscext2.script:311-312` по `unit.script:11624`), захват
//! разрешён (`miscext.script:970`), поиск цели разрешён (`misc.script:2424`).
//! Клиенту отсюда два следствия: столбов нет (границ между ничейными ячейками
//! не существует), а строка «Осталось мира» ОСТАЁТСЯ — её условие у оригинала
//! ровно одно, `gbool_peacemode` (`showeditorinfo.inc:527`), и территорий она
//! не спрашивает. Обещания защиты в строке нет: она про таймер, не про закон.
//!
//! # Строка HUD (`gui/menu.inc/showeditorinfo.inc:527-535`)
//!
//! Под миникартой, после строки «Длительность» (`gui|minimap.info.time`),
//! при `gbool_peacemode` печатается `gui|minimap.info.peacetime`
//! («Осталось мира», `locale/ru/gui.txt:169-170`) и остаток
//! `_misc_TimeToStr(gfloat_peacetime − GetGameTime)`.

use sim::territory::{Territory, CELL};
use sim::{Fx, World, V2};

/// `cBorderObjDist = 1` тайл — шаг столбов вдоль ребра
/// (`common.inc/dogenerate.inc:416`).
pub const BORDER_OBJ_DIST: i32 = 1;

/// Владелец ячейки сетки по ИНДЕКСАМ (у [`Territory`] публичен доступ по
/// точке): берём центр ячейки в тайлах, `gx·4 + 2`. Вне сетки — `None`:
/// `_misc_PosToScanGridIndices` отвечает False (`lib/misc.script:1970`), и
/// спрашивающий берёт свою ветку `else` (`lib/unit.script:11625-11626`).
///
/// Пустая сетка — НЕ особое состояние «территорий нет», а вся карта ничейная:
/// `FillOwnerMap` первым делом кладёт `owner := −1` во ВСЕ ячейки
/// (`common.inc/dogenerate.inc:1377`) и без единой стартовой точки такими их и
/// оставляет (засев — :1381-1389). Ядро отвечает на такой сетке
/// `Some(NOBODY)` в любой точке ([`Territory::owner_at`], N-K24), и клиент
/// обязан отвечать так же: ничейная земля у всех ячеек ОДНА И ТА ЖЕ, значит
/// рёбер с разными владельцами не бывает и столбов нет.
fn owner_of(t: &Territory, gx: i32, gy: i32) -> Option<i8> {
    if t.is_empty() {
        return Some(sim::territory::NOBODY);
    }
    let (cx, cy) = (t.dims().0 as i32, t.dims().1 as i32);
    if gx < 0 || gy < 0 || gx >= cx || gy >= cy {
        return None;
    }
    t.owner_at(V2::from_int(gx * CELL + CELL / 2, gy * CELL + CELL / 2))
}

/// Столбы `ptborder` по границам территорий — точки в МИРОВЫХ координатах
/// (тайлы, начало в нуле), в порядке обхода оригинала.
///
/// `SetupBorderObjects` целиком (`common.inc/dogenerate.inc:1430-1527`).
///
/// Сетка без стартовых точек столбов не даёт — но не потому, что «сетки нет»:
/// вся карта в ней ничейная (`owner := −1` во все ячейки, :1377), а между
/// двумя ничейными ячейками ребра-границы не бывает. Особого состояния тут
/// нет ни у ядра (N-K24), ни у нас: перемирие в таком мире НИКОГО не
/// защищает, и молчание столбов — верный вид этого, а не заглушка.
pub fn border_posts(t: &Territory, map_w: u32, map_h: u32) -> Vec<(f32, f32)> {
    let mut out = Vec::new();
    let (countx, county) = (t.dims().0 as i32, t.dims().1 as i32);
    // `count = MathCeil(Abs(z1-z0) / cBorderObjDist)`, `dist = (z1-z0)/count`
    // (:1443-1444): сторона ячейки 4 тайла, шаг 1 — значит 4 промежутка.
    let count = CELL / BORDER_OBJ_DIST;
    let step = BORDER_OBJ_DIST;

    for i in 0..countx {
        for j in 0..county {
            let owner = |gx: i32, gy: i32| owner_of(t, gx, gy);
            // ---- правое ребро ячейки: (i,j) против (i+1,j) (:1435-1473) ----
            if i + 1 < countx && owner(i, j) != owner(i + 1, j) {
                let x = (i + 1) * CELL;
                let z0 = j * CELL;
                // Верхний угол уже занят отрезком ячейки выше (:1446-1456).
                let min_ind = if j == 0 || owner(i, j - 1) != owner(i + 1, j - 1) {
                    1
                } else {
                    0
                };
                // Нижний угол на последней строке — за картой (:1458-1460).
                let max_ind = if j == county - 1 { count - 1 } else { count };
                for k in min_ind..=max_ind {
                    push_post(&mut out, x, z0 + k * step, map_w, map_h);
                }
            }
            // ---- нижнее ребро ячейки: (i,j) против (i,j+1) (:1475-1526) ----
            if j + 1 < county && owner(i, j) != owner(i, j + 1) {
                let z = (j + 1) * CELL;
                let x0 = i * CELL;
                // Левый угол занят: тем же ребром слева (:1492) либо
                // вертикальным ребром, стоящим в этом углу (:1496).
                let min_ind = if i == 0
                    || owner(i - 1, j) != owner(i - 1, j + 1)
                    || owner(i - 1, j) != owner(i, j)
                    || owner(i - 1, j + 1) != owner(i, j + 1)
                {
                    1
                } else {
                    0
                };
                // Правый угол занят вертикальным ребром справа (:1507).
                let max_ind = if i == countx - 1
                    || owner(i, j) != owner(i + 1, j)
                    || owner(i, j + 1) != owner(i + 1, j + 1)
                {
                    count - 1
                } else {
                    count
                };
                for k in min_ind..=max_ind {
                    push_post(&mut out, x0 + k * step, z, map_w, map_h);
                }
            }
        }
    }
    out
}

/// Отбор по границам карты: у оригинала `(Abs(x) < GetMapWidth div 2) and
/// (Abs(z) < GetMapHeight div 2)` (:1465, :1515). Его начало координат — центр
/// карты, наше — угол, поэтому то же условие читается как `0 < x < W`.
///
/// Тождество точное при ЧЁТНОЙ ширине: `x_ориг = x_наш − (W div 2)`, и
/// `|x_ориг| < W div 2` ⟺ `0 < x_наш < 2·(W div 2)`. Размеры карт игры
/// чётные — 320 / 480 / 640 / 256 тайлов
/// (`gui/menu.inc/donewgame.inc:42-49`), так что расхождения не бывает.
fn push_post(out: &mut Vec<(f32, f32)>, x: i32, z: i32, map_w: u32, map_h: u32) {
    if x <= 0 || z <= 0 || x >= map_w as i32 || z >= map_h as i32 {
        return;
    }
    out.push((x as f32, z as f32));
}

/// `_misc_TimeToStr(ftime, str, bshowzeromin = True)` (`lib/misc.script:6835-6854`)
/// — формат обеих строк под миникартой.
///
/// Секунды уже целые (`floor(ftime)`, :6837). Ведущие нули ставятся только
/// СЛЕВА от старшего разряда: `2:05`, `1:02:03`, а меньше минуты — `0:7`, а
/// не `0:07` (:6849-6852 — ветка `sec < 10` требует часов или минут).
pub fn time_to_str(secs: i64) -> String {
    let hour = secs / 3600;
    let min = (secs % 3600) / 60;
    let sec = (secs % 3600) % 60;
    let mut s = String::new();
    if hour > 0 {
        s.push_str(&format!("{hour}:"));
    }
    if min > 0 || hour > 0 {
        if hour > 0 && min < 10 {
            s.push('0');
        }
        s.push_str(&format!("{min}:"));
    }
    if (hour > 0 || min > 0) && sec < 10 {
        s.push('0');
    }
    s.push_str(&format!("{sec}"));
    // `bshowzeromin`: меньше минуты показывается как `0:<сек>` (:6853-6854).
    if hour == 0 && min == 0 {
        s = format!("0:{s}");
    }
    s
}

/// Остаток перемирия в СЕКУНДАХ: `gfloat_peacetime − GetGameTime`
/// (`showeditorinfo.inc:529`), у нас — разница тиков, делённая на частоту
/// тика, с округлением вниз (`floor` внутри `_misc_TimeToStr`).
pub fn peace_left_secs(peacetime_ticks: u64, tick: u64) -> i64 {
    let left = peacetime_ticks as i64 - tick as i64;
    left.div_euclid(sim::TICK_RATE as i64)
}

/// Строка «Осталось мира <время>» либо `None`, когда её не показывают.
///
/// Условие ровно одно — `gbool_peacemode` (`showeditorinfo.inc:527`): проверка
/// «остаток > 0» в оригинале ЗАКОММЕНТИРОВАНА (:530-534), поэтому между
/// истечением и ближайшим тиком прогресса значение там может быть нулевым. У
/// нас перемирие снимается тем же тиком, что и растёт время
/// ([`World::peace_mode`]), и отрицательного остатка не бывает.
pub fn peace_line(w: &World, label: &str) -> Option<String> {
    peace_line_of(
        w.peace_mode(),
        peace_left_secs(w.peacetime_ticks(), w.tick),
        label,
    )
}

/// То же по снимку клиента: кадровый `Game` держит оба числа сам.
pub fn peace_line_of(peace_mode: bool, left_secs: i64, label: &str) -> Option<String> {
    if !peace_mode {
        return None;
    }
    Some(format!("{label} {}", time_to_str(left_secs.max(0))))
}

/// Стоит ли столб в воде: `GetMapCollisionTag(x, z, false) = gc_collisiontag_water`
/// (:1467, :1517) — тогда объект берётся водяной (`ptborderwater`).
///
/// `false` последним аргументом — слой юнитов, а не построек
/// ([`sim::map::Layer::Units`]).
pub fn post_in_water(w: &World, x: f32, z: f32) -> bool {
    let p = V2::new(Fx::from_num(x), Fx::from_num(z));
    let (hx, hz) = sim::map::half_cell_of(p);
    w.map.tag(hx, hz, sim::map::Layer::Units) == sim::map::TAG_WATER
}

#[cfg(test)]
mod tests {
    use super::*;
    use sim::Map;

    /// Мир-матч с перемирием и территориями двух слотов.
    fn world_with_territory(w_tiles: u32, h_tiles: u32, points: &[(V2, i8)]) -> World {
        let mut w = World::new(1, Map::open(w_tiles, h_tiles), Vec::new());
        w.start_match(&[0, 1]);
        w.set_peacetime_option(11); // 15 минут = 18 000 тиков
        w.fill_territory(points);
        w
    }

    fn at(x: i32, y: i32) -> V2 {
        V2::from_int(x, y)
    }

    /// Одна вертикальная граница на карте 32×8 (8×2 ячейки): точки в ячейках
    /// 0 и 7 обеих строк, владение делится посередине.
    ///
    /// Ожидание по букве `SetupBorderObjects`: ребро между колонками 3 и 4
    /// идёт по `x = 16` от `z = 0` до `z = 8`; столб в `z = 0` и `z = 8`
    /// отброшен границей карты (:1465), верхний угол второй строки (`z = 4`)
    /// снят `minInd = 1` (:1449) — дубль с первой строкой.
    #[test]
    fn vertical_border_is_one_column_of_posts() {
        let w = world_with_territory(
            32,
            8,
            &[(at(2, 2), 0), (at(29, 2), 1), (at(2, 6), 0), (at(29, 6), 1)],
        );
        let posts = border_posts(w.territory(), 32, 8);
        assert_eq!(
            posts,
            vec![
                (16.0, 1.0),
                (16.0, 2.0),
                (16.0, 3.0),
                (16.0, 4.0),
                (16.0, 5.0),
                (16.0, 6.0),
                (16.0, 7.0)
            ],
            "столбы обязаны идти по x=16 с шагом 1 тайл, без дублей и без точек на кайме карты"
        );
    }

    /// Шаг вдоль ребра — ровно `cBorderObjDist = 1` тайл (:416, :1443).
    #[test]
    fn posts_step_one_tile() {
        let w = world_with_territory(32, 8, &[(at(2, 2), 0), (at(29, 2), 1)]);
        let posts = border_posts(w.territory(), 32, 8);
        assert!(!posts.is_empty(), "граница двух слотов обязана дать столбы");
        for pair in posts.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let d = ((b.0 - a.0).abs() + (b.1 - a.1).abs()).abs();
            assert!(
                (d - 1.0).abs() < 1e-6,
                "соседние столбы одного ребра стоят через тайл: {a:?} → {b:?}"
            );
        }
    }

    /// Дублей в один и тот же угол нет: `minInd`/`maxInd` — защита от них
    /// (:1446-1460, :1486-1510).
    #[test]
    fn corners_are_not_duplicated() {
        // 16×16 тайлов = 4×4 ячейки, четыре точки по углам: границы идут
        // крестом, и в центре сходятся четыре отрезка.
        let w = world_with_territory(
            16,
            16,
            &[
                (at(1, 1), 0),
                (at(14, 1), 1),
                (at(1, 14), 2),
                (at(14, 14), 3),
            ],
        );
        let posts = border_posts(w.territory(), 16, 16);
        let mut seen: Vec<(i32, i32)> = posts
            .iter()
            .map(|(x, z)| ((*x * 16.0) as i32, (*z * 16.0) as i32))
            .collect();
        let before = seen.len();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(before, seen.len(), "один и тот же угол получил два столба");
        assert!(!posts.is_empty(), "крест границ обязан дать столбы");
    }

    /// Карта одного владельца границ не имеет (все ячейки равны) — столбов
    /// нет ни одного.
    #[test]
    fn single_owner_has_no_border() {
        let w = world_with_territory(32, 32, &[(at(2, 2), 0)]);
        assert!(border_posts(w.territory(), 32, 32).is_empty());
    }

    /// Сетка без стартовых точек — ОДНА ничейная земля на всю карту, а не
    /// «территорий нет»: `FillOwnerMap` кладёт `owner := −1` во все ячейки
    /// (`dogenerate.inc:1377`). Клиент отвечает про владельца то же, что ядро
    /// ([`Territory::owner_at`] → `Some(NOBODY)`, N-K24), а границ не рисует,
    /// потому что рёбер с РАЗНЫМИ владельцами в такой сетке нет.
    #[test]
    fn empty_grid_is_one_no_mans_land() {
        let w = World::new(1, Map::open(32, 32), Vec::new());
        let t = w.territory();
        assert!(t.is_empty());
        assert_eq!(t.owner_at(at(5, 5)), Some(sim::territory::NOBODY));
        assert_eq!(owner_of(t, 0, 0), Some(sim::territory::NOBODY));
        assert_eq!(
            owner_of(t, 0, 0),
            owner_of(t, 7, 7),
            "ничейная земля у всех ячеек одна"
        );
        assert!(border_posts(t, 32, 32).is_empty());
    }

    /// Матч с перемирием, но БЕЗ стартовых точек: столбов нет (границ нет), а
    /// строка «Осталось мира» есть — у оригинала её условие ровно одно,
    /// `gbool_peacemode` (`showeditorinfo.inc:527`; проверка «остаток > 0»
    /// закомментирована, :530-534), и на сетку владения она не смотрит.
    ///
    /// Защиты перемирия в таком мире ядро не даёт вовсе: вся карта ничейная,
    /// значит `−1 <> pl` у обоих участников стычки, `myEnemy and trgEnemy` и
    /// `bPeaceSkip := False` (`miscext2.script:311-312` по предикату
    /// `unit.script:11624`), захват разрешён (`miscext.script:970`), поиск
    /// цели тоже (`misc.script:2424`). Строка при этом остаётся — так у
    /// оригинала и есть, обещания защиты в ней нет.
    #[test]
    fn peace_without_territories_shows_the_line_but_no_posts() {
        let mut w = World::new(1, Map::open(32, 32), Vec::new());
        w.start_match(&[0, 1]);
        w.set_peacetime_option(11); // 15 минут
        assert!(w.peace_mode() && w.territory().is_empty());
        assert!(border_posts(w.territory(), 32, 32).is_empty());
        assert_eq!(
            peace_line(&w, "Осталось мира").as_deref(),
            Some("Осталось мира 15:00")
        );
    }

    /// Столб не ставится на кайму карты: `Abs(x) < W div 2` (:1465).
    #[test]
    fn posts_stay_inside_the_map() {
        let w = world_with_territory(32, 8, &[(at(2, 2), 0), (at(29, 2), 1)]);
        for (x, z) in border_posts(w.territory(), 32, 8) {
            assert!(
                x > 0.0 && x < 32.0 && z > 0.0 && z < 8.0,
                "столб за картой: {x},{z}"
            );
        }
    }

    /// `_misc_TimeToStr` (misc.script:6835-6854) вместе со странностью
    /// «меньше минуты — без ведущего нуля у секунд».
    #[test]
    fn time_to_str_matches_the_original() {
        assert_eq!(time_to_str(0), "0:0");
        assert_eq!(time_to_str(7), "0:7");
        assert_eq!(time_to_str(59), "0:59");
        assert_eq!(time_to_str(60), "1:00");
        assert_eq!(time_to_str(125), "2:05");
        assert_eq!(time_to_str(900), "15:00");
        assert_eq!(time_to_str(3600), "1:00:00");
        assert_eq!(time_to_str(3723), "1:02:03");
        assert_eq!(time_to_str(36_000), "10:00:00");
    }

    /// Строка видна ровно пока идёт перемирие и исчезает в тик истечения
    /// (`showeditorinfo.inc:527`, `nothing.inc:658`).
    #[test]
    fn hud_line_lives_exactly_as_long_as_peace() {
        let mut w = world_with_territory(32, 32, &[(at(2, 2), 0), (at(29, 29), 1)]);
        w.set_peacetime_option(1); // 10 минут = 12 000 тиков
        let label = "Осталось мира";
        assert_eq!(
            peace_line(&w, label).as_deref(),
            Some("Осталось мира 10:00"),
            "на нулевом тике показывается полный срок"
        );
        w.tick = 20; // секунда
        assert_eq!(peace_line(&w, label).as_deref(), Some("Осталось мира 9:59"));
        w.tick = w.peacetime_ticks() - 1;
        assert_eq!(
            peace_line(&w, label).as_deref(),
            Some("Осталось мира 0:0"),
            "последний тик перемирия ещё показывает строку"
        );
        w.tick = w.peacetime_ticks();
        assert!(
            peace_line(&w, label).is_none(),
            "с концом перемирия строка обязана исчезнуть"
        );
    }

    /// Без опции перемирия строки нет вовсе, а в песочнице — тем более
    /// (`World::peace_mode`).
    #[test]
    fn no_line_without_peacetime_option() {
        let mut w = World::new(1, Map::open(32, 32), Vec::new());
        w.start_match(&[0, 1]);
        assert!(
            peace_line(&w, "Осталось мира").is_none(),
            "опция `peacetime` по умолчанию 0 — перемирия нет"
        );
        let mut sandbox = World::new(1, Map::open(32, 32), Vec::new());
        sandbox.set_peacetime_option(11);
        assert!(
            peace_line(&sandbox, "Осталось мира").is_none(),
            "в песочнице рамки матча нет — перемирия тоже"
        );
    }
}
