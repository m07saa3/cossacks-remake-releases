//! Постановка стены: раскладка ломаной по тайлам, вариации сегментов,
//! правила места, кластеры `gWallSystem`, ворота из готового сегмента.
//!
//! Спека — `docs/spec/walls.md` (§4, §5.2, §6), осознанные расхождения —
//! `docs/design/walls-build.md`. Боевая половина записи (`sim.walls-combat`,
//! пакет Я2) живёт в [`crate::building_combat`] и сюда не переписывается.
//!
//! # Чем стена отличается от здания
//!
//! Стена в оригинале — не одно здание, а **цепочка отдельных зданий по одному
//! на тайл**. Игрок кликами задаёт вершины ломаной, движок раскладывает её на
//! клетки (`TWallCluster.ConnectToPoint`, classes.script:3067-3183) и каждой
//! подбирает вариацию меша по направлениям соседей (`CreateSprites`,
//! classes.script:3006-3053). Двойной клик превращает предпросмотр в
//! недострои (`writewall.inc:15-133`).
//!
//! **Где у нас проходит граница ядра и клиента.** Предпросмотр (призраки,
//! «резинка», откат сегмента правой кнопкой) — целиком UI: в оригинале он
//! живёт в глобале `gWallCluster` вне сетевого пакета, а по сети уходит только
//! готовый кластер (`readwall.inc:61-80`). Поэтому:
//!
//! * состояния предпросмотра в [`crate::World`] НЕТ;
//! * команда [`crate::Command::BuildWall`] несёт ВЕРШИНЫ ломаной, а раскладку
//!   и вариации считает ядро — детерминизм не может зависеть от клиента;
//! * клиент рисует ту же ломаную, вызывая [`line_cells`] и [`sprites`]
//!   (функции чистые, мира не требуют).
//!
//! # Цена
//!
//! Сегменты бесплатны. Во всём пути постройки стены
//! (`eventunitcontrol.inc:481-497` → `onmousedown.inc:161-207` →
//! `writewall.inc`) нет ни одного `_res_AddResToPlayerByIndex`; `objbase.price`
//! используется ровно один раз — как пропуск в режим стены
//! (`_unit_CanApplyCostByID`, eventunitcontrol.inc:483), без списания и
//! независимо от длины будущей стены. Разбор — спека §6.3, пункт для проверки
//! наблюдением — §9.1. У нас так же: [`SEGMENT_PRICE_CHARGED`].

use crate::building::{self, BuildingId, USAGE_HARDWALL};
use crate::fx::V2;
use crate::map::Map;
use crate::world::{UnitId, World};
use serde::{Deserialize, Serialize};

/// Списывается ли цена за сегмент. `false` = поведение оригинала (спека §6.3);
/// константа существует, чтобы менять решение ОДНИМ местом, когда §9.1 будет
/// снят наблюдением.
pub const SEGMENT_PRICE_CHARGED: bool = false;

/// Потолок клеток в одном кластере — НАША страховка, у оригинала её нет.
/// `ConnectToPoint` крутит `while (true)` до совпадения с целью
/// (classes.script:3097-3181), и на вырожденной ломаной (цель ровно позади
/// при ограничении скорости поворота) цикл теоретически может не сойтись, а
/// команда приходит по сети и обязана иметь конечную цену. 4096 — заведомо
/// больше периметра любой нашей карты.
pub const MAX_CELLS: usize = 4096;

// ---- Таблицы направлений (classes.script:2770-2799) ---------------------

/// `WallGd8[3*dx + dy + 4]` — номер направления по шагу (classes.script:2770).
const WALL_GD8: [i32; 9] = [7, 6, 5, 0, 0, 4, 1, 2, 3];
/// `WallDx8` (classes.script:2781-2789).
const WALL_DX8: [i32; 8] = [0, 1, 1, 1, 0, -1, -1, -1];
/// `WallDy8` (classes.script:2791-2799).
const WALL_DY8: [i32; 8] = [-1, -1, 0, 1, 1, 1, 0, -1];

/// `TWallCluster.GetDir8` (classes.script:2991-2994). Шаг вне `[-1, 1]` в
/// оригинале прочитал бы память за таблицей; у нас он невозможен (клетки
/// добавляются только шагом ±1), поэтому зажимаем и не паникуем.
pub fn dir8(dx: i32, dy: i32) -> i32 {
    let (dx, dy) = (dx.clamp(-1, 1), dy.clamp(-1, 1));
    WALL_GD8[(3 * dx + dy + 4) as usize]
}

/// Кардинальное направление (0/2/4/6) — развилка доворота
/// (classes.script:3140, 3148).
fn cardinal(dir: i32) -> bool {
    dir % 2 == 0
}

// ---- Кластер ------------------------------------------------------------

/// Клетка кластера (`TWallCell`, classes.script:2802-2833).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WallCell {
    /// `fSprite`: 0..12 — стена, 14..17 — ворота, −1 — клетка опустела
    /// (`SetSprite(-1)` при постройке ворот, player.script:1608-1610).
    pub sprite: i8,
    /// Индекс ТАЙЛА (у оригинала начало координат в центре карты, у нас в
    /// углу — см. [`normalize_to_map`]).
    pub tile: (i32, i32),
    /// `goHnd`: объект сегмента. `None` — объекта нет; клетка при этом
    /// ОСТАЁТСЯ в кластере, поэтому дыра в стене не схлопывается и индексы
    /// соседей не сдвигаются (спека §7.3, unit.script:3953-3954).
    pub building: Option<BuildingId>,
}

/// Кластер (`TWallCluster`, classes.script:2857-2870). Полей предпросмотра
/// (`cornPt`, `lastX/Y`, `firstWall`, `buildWall`) здесь нет: они живут только
/// на клиенте (см. док модуля).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WallCluster {
    pub owner: u8,
    /// `wallType` — `gc_obj_usage_hardwall`/`weakwall`.
    pub wall_type: i64,
    /// Нация кластера (`cid`) — от неё зависит sid меша.
    pub cid: u8,
    /// Клетки В ПОРЯДКЕ ПОСТРОЙКИ. Порядок и задаёт «соседство»: ворота
    /// требуют трёх подряд одинаковых клеток кластера, а не трёх стен на
    /// карте.
    pub cells: Vec<WallCell>,
}

// ---- Раскладка ломаной --------------------------------------------------

/// `NormalizePosToMapInt` (classes.script:3055-3065): цель зажимается в карту.
///
/// У оригинала тайлы нумеруются от центра карты (`x ∈ [−W/2, W/2−1]`), у нас —
/// от угла (`x ∈ [0, W−1]`). Это одно и то же множество, сдвинутое на `W/2`.
pub fn normalize_to_map(t: (i32, i32), map: &Map) -> (i32, i32) {
    (
        t.0.clamp(0, map.width() as i32 - 1),
        t.1.clamp(0, map.height() as i32 - 1),
    )
}

/// `TWallCluster.ConnectToPoint` (classes.script:3067-3183): дотянуть ломаную
/// от последней клетки до `target` восьминаправленной жадной линией с
/// ограничением скорости поворота (НЕ Брезенхэм).
///
/// `last` — последняя ЗАФИКСИРОВАННАЯ вершина (`lastX/lastY`): её ставят
/// `KeepSegment`/`UndoSegment` (classes.script:2960-2989), и обе кладут туда
/// координаты последней клетки, поэтому у нас это просто «конец ломаной».
fn connect_to_point(cells: &mut Vec<(i32, i32)>, last: &mut (i32, i32), target: (i32, i32)) {
    let (x, y) = target;
    if cells.is_empty() {
        // Первая точка: одна клетка, cornPt := [1] (classes.script:3072-3080).
        *last = (x, y);
        cells.push((x, y));
        return;
    }
    // Клик в ту же клетку — только finalX/finalY, лишних клеток нет (:3083-3088).
    if (x, y) == *last {
        return;
    }
    let (mut lsx, mut lsy) = *last;
    loop {
        if cells.len() < 2 {
            // :3099-3112 — шаг считается от ЗАФИКСИРОВАННОЙ вершины.
            let dx = (x - last.0).clamp(-1, 1);
            let dy = (y - last.1).clamp(-1, 1);
            lsx = last.0 + dx;
            lsy = last.1 + dy;
            cells.push((lsx, lsy));
        } else {
            // :3114-3178 — от направления последнего шага к направлению на цель.
            let p1 = cells[cells.len() - 1];
            let p2 = cells[cells.len() - 2];
            let dir1 = dir8(p1.0 - p2.0, p1.1 - p2.1);
            let mut dx = (x - lsx).clamp(-1, 1);
            let mut dy = (y - lsy).clamp(-1, 1);
            let dir2 = dir8(dx, dy);
            let mut ddir = (dir2 - dir1) & 7;
            if ddir > 3 {
                ddir -= 8;
            }
            let addir = ddir.abs();
            // Прямо на цель: доворот в пределах 45°, либо 90° от кардинального
            // направления (:3132-3145).
            if !(addir <= 1 || (addir == 2 && cardinal(dir1))) {
                // Принудительный доворот: кардинальное — на 90°, диагональное
                // — на 45° (:3148-3176).
                let d = if cardinal(dir1) {
                    if ddir < 0 {
                        (dir1 - 2) & 7
                    } else {
                        (dir1 + 2) & 7
                    }
                } else if ddir > 0 {
                    (dir1 + 1) & 7
                } else {
                    (dir1 - 1) & 7
                };
                dx = WALL_DX8[d as usize];
                dy = WALL_DY8[d as usize];
            }
            lsx = p1.0 + dx;
            lsy = p1.1 + dy;
            cells.push((lsx, lsy));
        }
        if (lsx, lsy) == (x, y) || cells.len() >= MAX_CELLS {
            break;
        }
    }
    *last = (lsx, lsy);
}

/// Ломаная кликов → клетки. Транскрипция цикла `onmousedown.inc:163-181`:
/// каждый клик — `KeepSegment` + `UndoSegment` + `ConnectToPoint`, что при
/// зафиксированных вершинах равно «дотянуть от конца ломаной до новой точки».
///
/// Пустой список вершин даёт пустой кластер; одна вершина — одну клетку.
pub fn line_cells(vertices: &[(i32, i32)], map: &Map) -> Vec<(i32, i32)> {
    let mut cells: Vec<(i32, i32)> = Vec::new();
    let mut last = (0, 0);
    for v in vertices {
        if cells.len() >= MAX_CELLS {
            break;
        }
        connect_to_point(&mut cells, &mut last, normalize_to_map(*v, map));
    }
    cells
}

/// `TWallCluster.CreateSprites` (classes.script:3006-3053): вариация каждой
/// клетки по направлениям соседей. 4 прямых спрайта (0..3), 8 угловых 45°
/// (4..11), «башня» 12 на изломе круче 45°.
pub fn sprites(cells: &[(i32, i32)]) -> Vec<i8> {
    match cells.len() {
        0 => Vec::new(),
        // Одна клетка — спрайт 2, прямая вдоль X (:3010-3013).
        1 => vec![2],
        n => {
            let mut out = vec![0i8; n];
            let d = |a: (i32, i32), b: (i32, i32)| dir8(a.0 - b.0, a.1 - b.1);
            // Крайние клетки — по единственному соседу (:3020-3024).
            out[0] = (d(cells[1], cells[0]) & 3) as i8;
            out[n - 1] = (d(cells[n - 1], cells[n - 2]) & 3) as i8;
            for i in 1..n.saturating_sub(1) {
                let dir0 = d(cells[i], cells[i - 1]);
                let dir1 = d(cells[i + 1], cells[i]);
                let mut ddir = (dir1 - dir0) & 7;
                if ddir > 3 {
                    ddir -= 8;
                }
                out[i] = match ddir.abs() {
                    // Излом круче 45° — «башня» (:3037-3038).
                    a if a > 1 => 12,
                    // Поворот на 45° — один из восьми угловых (:3043-3046).
                    1 if ddir < 0 => (4 + ((dir0 + 4) & 7)) as i8,
                    1 => (4 + ((dir0 + 9) & 7)) as i8,
                    // Прямой участок (:3049).
                    _ => (dir0 & 3) as i8,
                };
            }
            out
        }
    }
}

/// Клетка ломаной с готовым вердиктом места — ЕДИНЫЙ результат раскладки,
/// который потребляют и команда [`build_wall`], и клиентское превью.
///
/// Существует ради долга «превью стены строже команды» (журнал 2026-08-09):
/// клиент раньше спрашивал место каждой клетки поодиночке
/// ([`crate::World::can_place_building`] с ПУСТЫМ списком призраков), поэтому
/// клетку, которую спасает сосед по той же ломаной (шаг 4 примыкания,
/// misc.script:4736-4794), превью отклоняло, а команда — принимала. Теперь
/// обе половины зовут [`line_plan`], и вердикт один по построению.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WallPlanCell {
    /// Индекс тайла сегмента.
    pub tile: (i32, i32),
    /// Вариация-спрайт (`CreateSprites`), из неё клиент берёт меш `<sid>_NN`.
    pub sprite: i8,
    /// Пройдёт ли клетка проверку места. Считается с призраками ВСЕЙ ломаной
    /// (`pending = все клетки кластера`) — ровно так, как её ставит `WriteWall`
    /// (writewall.inc:37, где `_misc_PrepareWallClusterForLan` уже досоздал
    /// призраки соседей). Клетка с `ok = false` в стене оставит дырку
    /// (writewall.inc:37-38).
    pub ok: bool,
}

/// Публичный вердикт ВСЕЙ ломаной: клетки ([`line_cells`]), их вариации
/// ([`sprites`]) и место каждой, посчитанное С УЧЁТОМ призраков всего
/// кластера. Единственный источник истины для команды и превью.
///
/// `class` — тот, что назовёт клиент (общий sid); нация выбирается внутри
/// ([`nation_variant`]), как в [`build_wall`]. Не-стена, ворота и неизвестный
/// класс дают пустой план.
///
/// Функция ЧИСТАЯ (мир не меняет): её зовёт и превью каждого кадра, и сама
/// команда перед постройкой. Вердикт клетки не зависит от порядка постройки —
/// у стены занятая клетка место не отклоняет (послабление §6.1), а примыкание
/// (шаг 4) читается из `pending`, а не из карты, — поэтому «посчитать заранее»
/// и «строить и проверять по ходу» дают одно и то же.
pub fn line_plan(w: &World, owner: u8, class: u16, vertices: &[(i32, i32)]) -> Vec<WallPlanCell> {
    let Some(bc) = w.building_classes.get(class as usize) else {
        return Vec::new();
    };
    if !bc.is_wall() || bc.bgate {
        return Vec::new();
    }
    let cid = w.player(owner).nation;
    let class = nation_variant(w, class, cid);
    let cells = line_cells(vertices, &w.map);
    let sprites = sprites(&cells);
    cells
        .iter()
        .zip(sprites.iter())
        .map(|(&tile, &sprite)| {
            let pos = crate::Map::tile_center(tile.0, tile.1);
            let ok = w
                .check_site_wall(owner, class, pos, &cells, &sprites)
                .is_ok();
            WallPlanCell { tile, sprite, ok }
        })
        .collect()
}

/// Спрайт → `wallvariation` (суффикс sid): обратная таблица
/// `_misc_GetSpriteBySID` (misc.script:4111-4130). 0 — спрайта нет.
pub fn variation(sprite: i8) -> u8 {
    match sprite {
        0 => 2,
        1 => 3,
        2 => 1,
        3 => 4,
        4 => 13,
        5 => 11,
        6 => 7,
        7 => 9,
        8 => 10,
        9 => 12,
        10 => 8,
        11 => 6,
        12 => 5,
        14..=17 => sprite as u8,
        _ => 0,
    }
}

/// Спрайт ворот по спрайту базового сегмента (misc.script:4047-4052:
/// `case TWallCell(p1).GetSprite of 0: 15; 1: 16; 2: 14; 3: 17`, результат —
/// `Result := newSprite`, :4053).
///
/// **ОТСТУПЛЕНИЕ ОТ ОРИГИНАЛА** `gate-from-three-towers`
/// (`coverage/improvements.ron`, решение владельца 2026-08-21): у оригинала
/// `case` покрывает только прямые спрайты 0..3, а `newSprite` — обычная
/// локальная переменная, то есть НОЛЬ. Три подряд «башни» (12) дают
/// `newSprite = 0` — не «нельзя» (это −1, misc.script:4002), а спрайт прямой
/// стены вдоль Z: кнопка апгрейда видна, деньги списываются, соседи гибнут, а
/// на месте среднего сегмента встаёт ОБЫЧНАЯ стена (`_misc_GetSIDBySprite(0)`
/// = `eurswa_02`, misc.script:4216). Владелец решил чинить: три «башни»
/// подряд дают ВОРОТА.
///
/// Ось ворот брать неоткуда — у «башни» (излом круче 45°, classes.script:
/// 3037-3038) собственного направления нет, — поэтому она берётся из
/// ГЕОМЕТРИИ тройки: направление хорды `p1.tile → p3.tile` тем же
/// `WallGd8` (classes.script:2770), что и у прямых участков, и тем же
/// `dir & 3` (classes.script:3049), что превращает направление в один из
/// четырёх прямых спрайтов. Для спрайтов 0..3 это тождественно `case`
/// оригинала (тройка прямых коллинеарна, хорда = удвоенный шаг), поэтому
/// ветка расхождения включается ровно там, где оригинал промахивался.
///
/// **Область расхождения — ВСЕ спрайты вне 0..3**, а не только «башня» 12:
/// ветка геометрии ловит и угловые 4..11, ровно как старое `_ => 0` ловило их
/// вслед за оригиналом. Практически три одинаковых угловых подряд
/// `CreateSprites` не порождает (спрайт угла считается из `dir0`, а `dir0`
/// меняется на каждом шаге поворота, classes.script:3031-3046), поэтому живой
/// случай один — три «башни»; но граница расхождения проходит по «спрайт не
/// прямой», и написана она здесь.
///
/// `None` — вырожденная хорда (`p1.tile = p3.tile`): ломаная вернулась на
/// свой тайл, направления у тройки нет вовсе. У оригинала этот случай тоже
/// «ворот не будет», просто по другой причине.
fn gate_sprite(base: i8, from: (i32, i32), to: (i32, i32)) -> Option<i8> {
    let straight = match base {
        0..=3 => base,
        _ => {
            let (dx, dy) = (to.0 - from.0, to.1 - from.1);
            if dx == 0 && dy == 0 {
                return None;
            }
            (dir8(dx.signum(), dy.signum()) & 3) as i8
        }
    };
    Some(match straight {
        0 => 15,
        1 => 16,
        2 => 14,
        _ => 17,
    })
}

/// Базовый sid стены/ворот для нации (`_misc_GetSIDBySprite`,
/// misc.script:4136, тело — :4165-4258). Суффикс `_NN` у нас живёт не в sid, а в
/// [`WallCell::sprite`]: справочник зданий ключуется голым sid
/// (`extracted/buildings.ron`), потому что игра возит вариации отдельными
/// `.prop`. Долг — `docs/design/walls-build.md` §6.
pub fn base_sid(usage: i64, cid: u8, gate: bool) -> &'static str {
    // Номера наций — misc.script:4138-4161.
    const CID_RUS: u8 = 4;
    const CID_TUR: u8 = 10;
    const CID_ALG: u8 = 11;
    if usage != USAGE_HARDWALL {
        // Деревянная стена одна на все нации (misc.script:4239-4257).
        return if gate { "ukrwga" } else { "ukrwwa" };
    }
    match cid {
        CID_TUR | CID_ALG if gate => "tursga",
        CID_TUR | CID_ALG => "turswa",
        CID_RUS if gate => "russga",
        CID_RUS => "russwa",
        _ if gate => "eursga",
        _ => "eurswa",
    }
}

// ---- Правила места (misc.script:4672-4943) ------------------------------

/// Тайл, на котором стоит здание (позиция сегмента — центр тайла,
/// writewall.inc:53-54).
fn building_tile(b: &building::Building) -> (i32, i32) {
    building::tile_of_half(b.anchor.0, b.anchor.1)
}

/// Мировая позиция ОБЪЕКТА стены — та самая `(x+0.5, y+0.5)`, с которой
/// оригинал создаёт сегмент (writewall.inc:53-54).
///
/// Это [`building::Building::aligned_pos`], а не [`building::Building::pos`]:
/// у чётной маски (у сегмента она 2×2) выровненная позиция приходится ровно
/// на центр тайла, тогда как `pos` — центр ЯКОРНОЙ ПОЛУКЛЕТКИ, то есть на
/// четверть тайла дальше.
fn wall_pos(w: &World, b: &building::Building) -> V2 {
    b.aligned_pos(&w.building_classes[b.class as usize])
}

/// `_misc_IsPlayerWallExists` (misc.script:4389-4443): есть ли НА ТАЙЛЕ стена.
///
/// Владельца функция НЕ фильтрует — условие закомментировано самим автором
/// (`// this condition no more needed`, misc.script:4431); зато исключены
/// ворота (`not bgate`, :4429). Призраки предпросмотра (игрок `misc`, :4406)
/// у нас — клетки строящегося кластера `pending`.
fn player_wall_at(w: &World, tile: (i32, i32), pending: &[(i32, i32)]) -> bool {
    if pending.contains(&tile) {
        return true;
    }
    w.buildings.iter().any(|b| {
        b.alive && {
            let bc = &w.building_classes[b.class as usize];
            bc.is_wall_usage() && !bc.bgate && building_tile(b) == tile
        }
    })
}

/// `_misc_IsPlayerWallDiagonal` (misc.script:4447-4501): стена на тайле есть и
/// её спрайт НЕ 0, НЕ 2 и НЕ 12 (:4474), то есть сегмент не прямой и не башня.
fn player_wall_diagonal(
    w: &World,
    tile: (i32, i32),
    pending: &[(i32, i32)],
    pending_sprites: &[i8],
) -> bool {
    let diagonal = |s: i8| s != 0 && s != 2 && s != 12;
    if let Some(k) = pending.iter().position(|t| *t == tile) {
        return pending_sprites.get(k).copied().is_some_and(diagonal);
    }
    // Спрайт готового сегмента знает только кластер: у объекта его роль
    // играет `wallvariation` из имени меша.
    for c in w.walls.iter().flat_map(|c| c.cells.iter()) {
        if c.tile == tile && c.building.is_some_and(|id| w.building(id).is_some()) {
            return diagonal(c.sprite);
        }
    }
    false
}

/// `_misc_IsEnemyWallExists` (misc.script:4363-4385): чужая стена (не ворота)
/// на тайле.
fn enemy_wall_at(w: &World, owner: u8, tile: (i32, i32)) -> bool {
    w.buildings.iter().any(|b| {
        b.alive && b.owner != owner && {
            let bc = &w.building_classes[b.class as usize];
            bc.is_wall_usage() && !bc.bgate && building_tile(b) == tile
        }
    })
}

/// `_misc_IsCollisionExists` (misc.script:4329-4358): ВСЕ ЧЕТЫРЕ полуклетки
/// тайла заняты тегом, который не стена (95) и не здание (80), — то есть тайл
/// глухо перекрыт рельефом или водой (`mincount = 4`, :4332).
fn collision_at(w: &World, tile: (i32, i32)) -> bool {
    let (hx0, hz0) = (
        tile.0 * crate::map::HALF_PER_TILE,
        tile.1 * crate::map::HALF_PER_TILE,
    );
    (0..crate::map::HALF_PER_TILE).all(|dz| {
        (0..crate::map::HALF_PER_TILE).all(|dx| {
            let t = w.map.tag(hx0 + dx, hz0 + dz, crate::map::Layer::Buildings);
            t != crate::map::TAG_NONE && t != crate::map::TAG_WALL && t != crate::map::TAG_BUILDING
        })
    })
}

/// Разрешено ли примыкание к своей стене, найденной со смещением `(i, j)`
/// (misc.script:4746-4780).
///
/// Оригинал считает `idir = round(_misc_GetAngleToXVector(0, 0, i, j)/30)` и
/// раздаёт ветки по нему; у нас развилка идёт прямо по `(i, j)`, потому что
/// отображение однозначно и проверено: `round` в Delphi банковское, поэтому
/// `(1,1)` даёт `round(-1.5) = -2`, `(-1,-1)` — `round(4.5) = 4`, `(1,-1)` —
/// `round(1.5) = 2`, `(-1,1)` — `round(-4.5) = -4`; ровно эти метки и стоят в
/// `case` (misc.script:4751, 4755, 4757, 4753). Тригонометрии в ядре нет, и
/// заводить её ради ЦЕЛЫХ смещений из `[-2, 2]` смысла нет.
fn wall_link_allowed(
    w: &World,
    tile: (i32, i32),
    off: (i32, i32),
    pending: &[(i32, i32)],
    sprites: &[i8],
) -> bool {
    let (x, y) = tile;
    let wall = |dx: i32, dy: i32| player_wall_at(w, (x + dx, y + dy), pending);
    let diag = |dx: i32, dy: i32| player_wall_diagonal(w, (x + dx, y + dy), pending, sprites);
    match off {
        // Дистанция 1 разрешена всегда (misc.script:4747).
        (i, j) if i.abs() + j.abs() == 1 => true,
        // Дистанция 2 (:4748-4759).
        (2, 0) => wall(1, 0),
        (1, 1) => diag(1, 1) || wall(1, 0) || wall(0, 1),
        (0, 2) => wall(0, 1),
        (-1, 1) => diag(-1, 1) || wall(-1, 0) || wall(0, 1),
        (-2, 0) => wall(-1, 0),
        (-1, -1) => diag(-1, -1) || wall(-1, 0) || wall(0, -1),
        (0, -2) => wall(0, -1),
        (1, -1) => diag(1, -1) || wall(1, 0) || wall(0, -1),
        // Дистанция 3 (:4760-4771).
        (2, 1) => wall(1, 0) || wall(1, 1),
        (1, 2) => wall(1, 1) || wall(0, 1),
        (-1, 2) => wall(0, 1) || wall(-1, 1),
        (-2, 1) => wall(-1, 1) || wall(-1, 0),
        (-2, -1) => wall(-1, 0) || wall(-1, -1),
        (-1, -2) => wall(-1, -1) || wall(0, -1),
        (1, -2) => wall(0, -1) || wall(1, -1),
        (2, -1) => wall(1, -1) || wall(1, 0),
        // Дистанция 4 (:4772-4779).
        (2, 2) => wall(1, 1) || wall(1, 0) || wall(0, 1),
        (-2, 2) => wall(-1, 1) || wall(-1, 0) || wall(0, 1),
        (-2, -2) => wall(-1, -1) || wall(-1, 0) || wall(0, -1),
        (2, -2) => wall(1, -1) || wall(1, 0) || wall(0, -1),
        // Смещения (0,0) в цикле нет (`dst >= 1`).
        _ => true,
    }
}

/// Разрешает ли КОЛЛИЗИЯ, найденная со смещением `(i, j)`, поставить сегмент
/// (misc.script:4809-4854) — симметричный блок «шага 4» для рельефа.
///
/// Три особенности перенесены как есть (ADR-0011):
///
/// * дистанция 1 разрешена ВСЕГДА: каждая ветка `case idir` спрашивает
///   `_misc_IsCollisionExists` ровно у той клетки, где коллизию только что
///   нашли (:4812-4819), а диагональных смещений на дистанции 1 не бывает;
/// * дистанция 2 не разрешена НИКОГДА: тело её `case` закомментировано
///   (:4823-4832), поэтому `bAllowed` остаётся `False` и постановка
///   отклоняется — спасать её будет только «спасательный» блок (:4871-4942);
/// * на дистанциях 3 и 4 таблица та же, что у стен, но по коллизиям.
fn collision_link_allowed(w: &World, tile: (i32, i32), off: (i32, i32)) -> bool {
    let (x, y) = tile;
    let col = |dx: i32, dy: i32| collision_at(w, (x + dx, y + dy));
    match off {
        (i, j) if i.abs() + j.abs() == 1 => true,
        (i, j) if i.abs() + j.abs() == 2 => false,
        (2, 1) => col(1, 0) || col(1, 1),
        (1, 2) => col(1, 1) || col(0, 1),
        (-1, 2) => col(0, 1) || col(-1, 1),
        (-2, 1) => col(-1, 1) || col(-1, 0),
        (-2, -1) => col(-1, 0) || col(-1, -1),
        (-1, -2) => col(-1, -1) || col(0, -1),
        (1, -2) => col(0, -1) || col(1, -1),
        (2, -1) => col(1, -1) || col(1, 0),
        (2, 2) => col(1, 1) || col(1, 0) || col(0, 1),
        (-2, 2) => col(-1, 1) || col(-1, 0) || col(0, 1),
        (-2, -2) => col(-1, -1) || col(-1, 0) || col(0, -1),
        (2, -2) => col(1, -1) || col(1, 0) || col(0, -1),
        _ => true,
    }
}

/// «Спасательный» блок (misc.script:4871-4942): последняя попытка разрешить
/// постановку, когда рядом коллизия и своя стена смотрит в нужную сторону.
///
/// Перенесён БУКВАЛЬНО, включая две опечатки оригинала (ADR-0011):
/// для коллизии в `(x−1, y+1)` спрашиваются стены в `(x+1, y)` и `(x, y−1)`
/// (:4887 — зеркало не там), для `(x−2, y+1)` — стена в `(x−1, y−1)`
/// (:4937 вместо `y+1`). Обе видны игроку как «здесь стена почему-то не
/// ставится», и по ADR-0011 наследуются, а не чинятся.
fn rescue_allowed(w: &World, tile: (i32, i32), pending: &[(i32, i32)]) -> bool {
    let (x, y) = tile;
    let col = |dx: i32, dy: i32| collision_at(w, (x + dx, y + dy));
    let wall = |dx: i32, dy: i32| player_wall_at(w, (x + dx, y + dy), pending);
    let mut allowed = false;
    let mut checked = false;
    // Четыре диагонали (:4875-4894) — каждая ПЕРЕЗАПИСЫВАЕТ вердикт.
    if col(-1, -1) {
        allowed = wall(-1, 0) || wall(0, -1);
        checked = true;
    }
    if col(1, -1) {
        allowed = wall(1, 0) || wall(0, -1);
        checked = true;
    }
    if col(-1, 1) {
        allowed = wall(1, 0) || wall(0, -1); // опечатка оригинала (:4887)
        checked = true;
    }
    if col(1, 1) {
        allowed = wall(1, 0) || wall(0, 1);
        checked = true;
    }
    // Оси на два тайла — только если диагонали молчали (:4895-4914).
    if !checked && col(2, 0) {
        allowed = wall(1, 0);
        checked = true;
    }
    if !checked && col(-2, 0) {
        allowed = wall(-1, 0);
        checked = true;
    }
    if !checked && col(0, 2) {
        allowed = wall(0, 1);
        checked = true;
    }
    if !checked && col(0, -2) {
        allowed = wall(0, -1);
    }
    // Дальние диагонали (:4915-4922).
    if !allowed && col(-2, -2) {
        allowed = wall(-1, -1);
    }
    if !allowed && col(2, -2) {
        allowed = wall(1, -1);
    }
    if !allowed && col(-2, 2) {
        allowed = wall(-1, 1);
    }
    if !allowed && col(2, 2) {
        allowed = wall(1, 1);
    }
    // «Ходы конём» (:4924-4939).
    if !allowed && col(-2, -1) && !col(-1, -2) {
        allowed = wall(-1, -1) || wall(-1, 0);
    }
    if !allowed && col(-1, -2) && !col(-2, -1) {
        allowed = wall(-1, -1) || wall(0, -1);
    }
    if !allowed && col(2, -1) && !col(1, -2) {
        allowed = wall(1, -1) || wall(1, 0);
    }
    if !allowed && col(1, -2) && !col(2, -1) {
        allowed = wall(1, -1) || wall(0, -1);
    }
    if !allowed && col(2, 1) && !col(1, 2) {
        allowed = wall(1, 1) || wall(1, 0);
    }
    if !allowed && col(1, 2) && !col(2, 1) {
        allowed = wall(1, 1) || wall(0, 1);
    }
    if !allowed && col(-2, 1) && !col(-1, 2) {
        allowed = wall(-1, -1) || wall(-1, 0); // опечатка оригинала (:4937)
    }
    if !allowed && col(-1, 2) && !col(-2, 1) {
        allowed = wall(-1, 1) || wall(0, 1);
    }
    allowed
}

/// Блок стен `_misc_CanPlaceBuilding` (misc.script:4672-4943) целиком.
/// `anchor` — якорная ПОЛУКЛЕТКА сегмента.
///
/// Четыре шага подряд, любой отказ — окончательный:
///
/// 1. хотя бы одна из четырёх полуклеток тайла свободна (:4675-4681);
/// 2. в квадрате `[−4−margin, 3+margin]²` полуклеток нет ни одной клетки с
///    тегом ЗДАНИЯ (:4698-4711) — стена не лепится вплотную к постройкам;
/// 3. в ромбе `|i|+|j| ∈ [1, 4]` нет чужой стены (:4724-4733);
/// 4. каждая своя стена в том же ромбе связана с новой клеткой (:4736-4794),
///    затем то же по коллизиям (:4796-4869) и «спасательный» блок (:4871-4942).
pub(crate) fn wall_block(
    w: &World,
    owner: u8,
    footprint: &building::Footprint,
    anchor: (i32, i32),
    pending: &[(i32, i32)],
    sprites: &[i8],
) -> bool {
    let tile = building::tile_of_half(anchor.0, anchor.1);
    // Шаг 1 — четыре полуклетки якорного тайла.
    let mut bok = false;
    'free: for i in -1..=0 {
        for j in -1..=0 {
            if w.map
                .tag(anchor.0 + i, anchor.1 + j, crate::map::Layer::Buildings)
                == crate::map::TAG_NONE
            {
                bok = true;
                break 'free;
            }
        }
    }
    // Шаг 2 — зазор от зданий. `margin` считается из габарита маски
    // (:4682-4697); у сегмента маска 2×2, поэтому margin = 0, но формула
    // перенесена целиком: диагональные вариации носят маску 4×4.
    let margin = mask_margin(footprint);
    let lo = -4 - margin;
    let hi = 3 + margin;
    'gap: for i in lo..=hi {
        for j in lo..=hi {
            // Отсечение угла при margin = 1 (:4701-4705).
            if margin == 1 && i.abs() + j.abs() > 7 {
                continue;
            }
            if w.map
                .tag(anchor.0 + i, anchor.1 + j, crate::map::Layer::Buildings)
                == crate::map::TAG_BUILDING
            {
                bok = false;
                break 'gap;
            }
        }
    }
    if !bok {
        return false;
    }
    // Шаг 3 — вражеская стена в ромбе.
    for i in -2i32..=2 {
        for j in -2i32..=2 {
            if i.abs() + j.abs() >= 1 && enemy_wall_at(w, owner, (tile.0 + i, tile.1 + j)) {
                return false;
            }
        }
    }
    // Шаг 4 — направления примыкания к своей стене.
    let mut result = true;
    'link: for i in -2i32..=2 {
        for j in -2i32..=2 {
            if i.abs() + j.abs() < 1 {
                continue;
            }
            if player_wall_at(w, (tile.0 + i, tile.1 + j), pending)
                && !wall_link_allowed(w, tile, (i, j), pending, sprites)
            {
                result = false;
                break 'link;
            }
        }
    }
    // Шаг 4b — то же по коллизиям, дистанции проверяются по возрастанию;
    // первая же разрешённая закрывает вопрос (misc.script:4799-4868).
    if result {
        let mut allowed = false;
        'col: for itry in 1i32..=4 {
            for i in -2i32..=2 {
                for j in -2i32..=2 {
                    let dst = i.abs() + j.abs();
                    if dst < 1 || dst != itry || allowed {
                        continue;
                    }
                    if collision_at(w, (tile.0 + i, tile.1 + j)) {
                        if !collision_link_allowed(w, tile, (i, j)) {
                            result = false;
                            break 'col;
                        }
                        allowed = true;
                    }
                }
            }
        }
    }
    // Шаг 4c — «спасательный» блок.
    if !result {
        result = rescue_allowed(w, tile, pending);
    }
    result
}

/// `margin` шага 2 (misc.script:4682-4697): габарит занятых ячеек маски,
/// `margin = (max(cw, ch) − 2) div 2`, плюс 1 при нечётном `max`.
///
/// В оригинале габарит по строкам и по столбцам ПЕРЕПУТАН местами
/// (`cminw := Min(cminw, i)` при `i` = строка, :4688-4691), но `Max(cw, ch)`
/// симметричен, поэтому опечатка ненаблюдаема.
fn mask_margin(footprint: &building::Footprint) -> i32 {
    let (mut minx, mut maxx, mut miny, mut maxy) = (i32::MAX, i32::MIN, i32::MAX, i32::MIN);
    for (dx, dy) in &footprint.cells {
        minx = minx.min(*dx as i32);
        maxx = maxx.max(*dx as i32);
        miny = miny.min(*dy as i32);
        maxy = maxy.max(*dy as i32);
    }
    if minx > maxx {
        return 0;
    }
    let m = (maxx - minx + 1).max(maxy - miny + 1);
    (m - 2).max(0) / 2 + i32::from(m % 2 > 0)
}

// ---- Постройка кластера -------------------------------------------------

/// `WriteWall` (writewall.inc:15-133) — единственный вход постановки стены.
///
/// Порядок как в оригинале:
///
/// 1. новый кластер в `gWallSystem` (:17-20);
/// 2. клетки обходятся **с конца** (`for i := count-1 downto 0`, :27) — от
///    последней вершины ломаной к первой;
/// 3. каждая проверяется `_misc_CanPlaceBuilding` (:37); **не прошла — молча
///    пропускается, в стене остаётся дырка** (:38), клетка в кластер не
///    попадает вовсе;
/// 4. объект создаётся недостроем (`bbuilt = False`, `hp = 10`, :62-65) и
///    зачищает под собой деревья (:68-121);
/// 5. каждому созданному сегменту отдаётся ВЕСЬ список выделенных крестьян
///    (:129-133) — раскладывает их перенаправление ([`next_for_work`]).
pub(crate) fn build_wall(
    w: &mut World,
    owner: u8,
    class: u16,
    vertices: &[(i32, i32)],
    builders: &[UnitId],
) {
    let Some(bc) = w.building_classes.get(class as usize) else {
        return;
    };
    if !bc.is_wall() || bc.bgate {
        return;
    }
    // Национальный вариант класса: у Украины частокол крепче и дороже
    // (unit.script:2285-2296), а команда несёт индекс, выбранный клиентом.
    let class_cmd = class;
    let cid = w.player(owner).nation;
    let class = nation_variant(w, class, cid);
    let usage = w.building_classes[class as usize].usage;
    // Вход в режим стены: требования постройки (склад, country.script:2947)
    // и ОДНА проверка цены без списания (eventunitcontrol.inc:483).
    if !crate::access::construct_access(w, owner, class).is_ok() {
        return;
    }
    if !w.can_pay_price(owner, &crate::construction::building_cost(w, owner, class)) {
        return;
    }

    // Вердикт места — тот же [`line_plan`], что рисует превью клиента: клетки,
    // вариации и «можно/нельзя» с призраками всей ломаной. Так превью и команда
    // не могут разойтись (долг «превью строже команды», журнал 2026-08-09).
    // `line_plan` берёт ИСХОДНЫЙ класс команды и сам выбирает нацию.
    let plan = line_plan(w, owner, class_cmd, vertices);
    let mut cluster = WallCluster {
        owner,
        wall_type: usage,
        cid,
        cells: Vec::new(),
    };
    let mut order: Vec<BuildingId> = Vec::new();
    // В обратном порядке (`for i := count-1 downto 0`, writewall.inc:27).
    for cell in plan.iter().rev() {
        let tile = cell.tile;
        let pos = crate::Map::tile_center(tile.0, tile.1);
        // Клетку с отказом молча пропускаем — дырка в стене (writewall.inc:38).
        if !cell.ok {
            continue;
        }
        let variation = variation(cell.sprite);
        let Ok(id) = w.insert_building_var(owner, class, pos, false, false, variation) else {
            continue;
        };
        if SEGMENT_PRICE_CHARGED {
            let cost = crate::construction::building_cost(w, owner, class);
            if w.try_pay_price(owner, cost) {
                // Сегмент — здание: `resonbuildings` (unit.script:5745-5750).
                w.stat_mut(owner)
                    .add_spent(crate::stats::Spend::Buildings, &cost, 1);
            }
        }
        crate::construction::clear_trees_at(w, class, w.buildings[id.index as usize].anchor);
        cluster.cells.push(WallCell {
            sprite: cell.sprite,
            tile,
            building: Some(id),
        });
        order.push(id);
    }
    if cluster.cells.is_empty() {
        return;
    }
    w.walls.push(cluster);
    // Весь список крестьян — каждому сегменту, с очисткой приказов
    // (writewall.inc:132-133).
    for id in order {
        // Стена — единственный приказ стройки, у которого `bClearOrders`
        // ЖЁСТКО истинен: `_player_OrderUnitsToBuild(tmplist, wallList.Get(i),
        // true, false, False)` (writewall.inc:133). Shift в режиме стены
        // тратится на другое (продолжение цепочки), очередь он не бережёт.
        crate::construction::order_units_to_build(w, id, builders, true);
    }
}

/// Класс глазами нации: если у sid есть национальный вариант, берётся он
/// (`ukrwwa` у Украины — 2500 hp и 12 дерева против 1500 и 10,
/// unit.script:2287-2296). Поиск линейный: справочник в тестах и сценариях
/// может быть не отсортирован, а `classgen::building_index_for` требует
/// сортировки по sid.
fn nation_variant(w: &World, class: u16, cid: u8) -> u16 {
    let Some(bc) = w.building_classes.get(class as usize) else {
        return class;
    };
    if bc.cid == Some(cid) {
        return class;
    }
    w.building_classes
        .iter()
        .position(|c| c.sid == bc.sid && c.cid == Some(cid))
        .map_or(class, |i| i as u16)
}

// ---- Кластер и объекты --------------------------------------------------

/// `TWallSystem.GetWallClusterByHandle` (classes.script:3333-3357):
/// (индекс кластера, индекс клетки) по объекту.
pub fn locate(w: &World, id: BuildingId) -> Option<(usize, usize)> {
    w.walls.iter().enumerate().find_map(|(ci, c)| {
        c.cells
            .iter()
            .position(|cell| cell.building == Some(id))
            .map(|k| (ci, k))
    })
}

/// `TWallSystem.RemoveHandle` (classes.script:3313-3331), вызывается из
/// `_unit_RemoveObjFromPlayerCounters` (unit.script:3953-3954): клетка теряет
/// хендл, но ОСТАЁТСЯ в кластере — иначе индексы соседей поехали бы и ворота
/// перестали бы опознаваться.
pub(crate) fn remove_handle(w: &mut World, id: BuildingId) {
    if let Some((ci, k)) = locate(w, id) {
        w.walls[ci].cells[k].building = None;
    }
}

// ---- Ворота -------------------------------------------------------------

/// `_misc_GetGateBaseSprite` (misc.script:4000-4058): можно ли из сегмента
/// сделать ворота, и какой спрайт получатся.
///
/// 1. сегмент лежит в кластере и НЕ крайний (`index > 0`,
///    `index < count − 1`, :4007);
/// 2. три подряд клетки имеют одинаковый спрайт и все три — с объектом (:4015);
/// 3. все три достроены (:4021);
/// 4. в радиусе 1.85 тайла ровно ТРИ объекта-стены (:4023-4040) — то есть
///    рядом нет четвёртой.
///
/// `None` — это `-1` оригинала («нельзя, кнопки нет»). `Some(s)` — ВСЕГДА
/// спрайт ворот 14..17, в том числе у трёх «башен» подряд: там, где оригинал
/// проваливался мимо `case` и отдавал ноль (спрайт прямой стены), ось ворот
/// берётся из геометрии — отступление `gate-from-three-towers`, см.
/// [`gate_sprite`].
///
/// Радиус 1.85 — КРУГ (`dx²+dz² <= r²`, `_misc_MakeListObjectsInRadius`,
/// misc.script:2667), владелец не важен (:2663), и ворота считаются наравне со
/// стенами: `usage` им присваивается ДО ветки `sga`/`wga`
/// (unit.script:2265, 2301), поэтому у них тот же `hardwall`/`weakwall`.
pub fn gate_base_sprite(w: &World, id: BuildingId) -> Option<i8> {
    let (ci, k) = locate(w, id)?;
    let cells = &w.walls[ci].cells;
    if k == 0 || k + 1 >= cells.len() {
        return None;
    }
    let (p1, p2, p3) = (&cells[k - 1], &cells[k], &cells[k + 1]);
    if p1.sprite != p2.sprite || p3.sprite != p2.sprite {
        return None;
    }
    let built = |c: &WallCell| {
        c.building
            .and_then(|b| w.building(b))
            .is_some_and(|b| b.built)
    };
    if !built(p1) || !built(p2) || !built(p3) {
        return None;
    }
    // Ровно три стены в радиусе 1.85 тайла от центра сегмента.
    let center = wall_pos(w, w.building(id)?);
    let rad = crate::Fx::from_num(185) / 100;
    let mut walls = 0;
    for b in w.buildings.iter().filter(|b| b.alive) {
        if !w.building_classes[b.class as usize].is_wall_usage() {
            continue;
        }
        if (wall_pos(w, b) - center).len() <= rad {
            walls += 1;
            if walls > 3 {
                return None;
            }
        }
    }
    if walls != 3 {
        return None;
    }
    let (from, to) = (cells[k - 1].tile, cells[k + 1].tile);
    gate_sprite(cells[k - 1].sprite, from, to)
}

/// `_player_ConstructGates` (player.script:1585-1645): апгрейд среднего из трёх
/// сегментов в ворота.
///
/// Два соседа УМИРАЮТ без возврата ресурсов (`SetSprite(-1)`,
/// classes.script:2818-2831 → :1608, :1610), их клетки остаются в кластере со
/// спрайтом −1; центральный тоже сносится, а на его месте
/// `_player_ConstructBuildingList` создаёт ворота СО СПИСАНИЕМ цены (:1612) и
/// с `hp = 10`. Ворота достраиваются мгновенно: `individual.upglevel > 0` у
/// стены даёт `hp := maxhp` на первом же тике (unit.script:6580-6581).
///
/// Класс нового объекта выбирает СПРАЙТ, а не намерение: `_misc_GetSIDBySprite`
/// (misc.script:4136, тело — :4165-4258) отдаёт `*sga_14..17` только спрайтам ворот. После
/// отступления `gate-from-three-towers` [`gate_base_sprite`] других спрайтов
/// не возвращает вовсе, поэтому «ворота, которые оказались стеной» больше не
/// строятся ни в одной ветке.
pub(crate) fn construct_gates(w: &mut World, bi: usize) {
    // `gbool_gui_gatefinished := True` СРАЗУ, до проверки возможности
    // (player.script:1587): весь остаток тика смерти сегментов молчаливы.
    // Взводится и на неудачной попытке — в оригинале строка стои́т ПЕРВОЙ в
    // процедуре, раньше `_misc_GetGateBaseSprite` (:1590), поэтому ранний
    // `return` ниже флага не отменяет.
    w.gate_finished = true;
    // Тот же взвод в канале, который переживает пропуск тиков: клиент
    // сравнивает копии мира с частотой кадра и однотикового булева не видит
    // (см. [`World::gate_events`], спека `docs/spec/N-C55.md` §7).
    w.gate_events = w.gate_events.wrapping_add(1);
    let id = BuildingId {
        index: bi as u32,
        generation: w.buildings[bi].generation,
    };
    let Some(new_sprite) = gate_base_sprite(w, id) else {
        return;
    };
    let Some((ci, k)) = locate(w, id) else {
        return;
    };
    let owner = w.buildings[bi].owner;
    let (usage, cid) = (w.walls[ci].wall_type, w.walls[ci].cid);
    let tile = w.walls[ci].cells[k].tile;
    let sid = base_sid(usage, cid, (14..=17).contains(&new_sprite));
    let Some(gate_class) = w
        .building_classes
        .iter()
        .position(|c| c.sid == sid && (c.cid.is_none() || c.cid == Some(cid)))
        .map(|i| nation_variant(w, i as u16, cid))
    else {
        return;
    };
    // Соседи и сам сегмент сносятся; клетки остаются пустыми.
    for n in [k - 1, k, k + 1] {
        if let Some(b) = w.walls[ci].cells[n].building {
            w.demolish_building(b);
        }
        w.walls[ci].cells[n].building = None;
        w.walls[ci].cells[n].sprite = -1;
    }
    w.walls[ci].cells[k].sprite = new_sprite;
    // Цена ворот списывается честно (player.script:1484-1490).
    let cost = crate::construction::building_cost(w, owner, gate_class);
    if !w.try_pay_price(owner, cost) {
        return;
    }
    w.stat_mut(owner)
        .add_spent(crate::stats::Spend::Buildings, &cost, 1);
    let pos = crate::Map::tile_center(tile.0, tile.1);
    let Ok(gate) =
        w.insert_building_var(owner, gate_class, pos, false, false, variation(new_sprite))
    else {
        return;
    };
    // `individual.upglevel := upglevel+1` у СОЗДАННОГО объекта (:1615) — это и
    // есть признак мгновенной достройки.
    w.buildings[gate.index as usize].upg_level = 1;
    w.walls[ci].cells[k].building = Some(gate);
}

// ---- Перенаправление строителей ------------------------------------------

/// `_unit_GetNextWallForWork` (unit.script:9130-9266): следующий сегмент для
/// крестьянина, которому не хватило точки.
///
/// Кластер обходится «ёлочкой» от текущего индекса: 0, −1, +1, −2, +2 …
/// с заворотом по модулю длины (:9211-9224); берётся первый сегмент, который
/// не достроен и у которого есть свободная точка строителя. Если в кластере
/// не нашлось — резервный поиск в радиусе 10 тайлов, побеждает ближайший
/// (:9236-9265).
///
/// `repair` — тип приказа, с которым идёт цепочка (`ordertype =
/// gc_obj_order_type_repair`, miscext.script:341, :349). У оригинала предикат
/// от него не зависит; у нас зависит — см. [`wall_needs_work`].
/// Этот вход проверяет наличие свободной точки без списка строителей.
pub fn next_for_work(w: &World, cur: BuildingId, repair: bool) -> Option<BuildingId> {
    next_for_work_where(w, cur, |id| wall_needs_work(w, id, repair, |_| true))
}

/// Рабочий вход цепочки. Регионы оставшихся строителей собираются один раз
/// (unit.script:9134-9143); для каждого сегмента проверяются его собственные
/// точки в этих регионах (unit.script:9163-9198).
pub(crate) fn next_for_work_for_builders(
    w: &mut World,
    cur: BuildingId,
    repair: bool,
    builders: &[UnitId],
) -> Option<BuildingId> {
    let mut topo = std::mem::take(&mut w.scratch.topology);
    topo.ensure(&w.map);
    let regions: Vec<_> = builders
        .iter()
        .filter_map(|id| w.unit(*id).and_then(|u| topo.region_at(u.pos)))
        .collect();
    let next = next_for_work_where(w, cur, |id| {
        wall_needs_work(w, id, repair, |p| {
            topo.region_at(p).is_some_and(|r| regions.contains(&r))
        })
    });
    w.scratch.topology = topo;
    next
}

fn next_for_work_where(
    w: &World,
    cur: BuildingId,
    needs_work: impl Fn(BuildingId) -> bool,
) -> Option<BuildingId> {
    if let Some((ci, index)) = locate(w, cur) {
        let count = w.walls[ci].cells.len();
        for i in 0..count {
            // `ind := index + i div 2` либо `index − (i+1) div 2`
            // (unit.script:9214-9217): 0, −1, +1, −2, +2, …
            let mut ind = if i % 2 == 0 {
                index as i64 + (i / 2) as i64
            } else {
                index as i64 - i.div_ceil(2) as i64
            };
            if ind < 0 {
                ind += count as i64;
            } else if ind >= count as i64 {
                ind -= count as i64;
            }
            let Some(id) = w.walls[ci].cells[ind as usize].building else {
                continue;
            };
            if id != cur && needs_work(id) {
                return Some(id);
            }
        }
    }
    // Резервный поиск радиусом 10 тайлов (unit.script:9238).
    let center = wall_pos(w, w.building(cur)?);
    let rad = crate::Fx::from_num(10);
    let mut best: Option<(crate::Fx, BuildingId)> = None;
    for (i, b) in w.buildings.iter().enumerate() {
        if !b.alive || !w.building_classes[b.class as usize].is_wall_usage() {
            continue;
        }
        let id = BuildingId {
            index: i as u32,
            generation: b.generation,
        };
        if id == cur || !needs_work(id) {
            continue;
        }
        let d = (wall_pos(w, b) - center).len();
        if d <= rad && best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, id));
        }
    }
    best.map(|(_, id)| id)
}

/// `TestWallToConstruct` (unit.script:9149-9203): сегмент не достроен и у него
/// есть точка строителя, не занятая чужим приказом.
///
/// **ОТСТУПЛЕНИЕ ОТ ОРИГИНАЛА** `repair-chain-damaged-segment`
/// (`coverage/improvements.ron`, решение владельца 2026-08-21). У оригинала
/// условие `if (not TObj(pObj).bbuilt) or (maxhp < TObj(pObj).hp) then`
/// (unit.script:9156), и `maxhp < hp` у повреждённой стены (`hp < maxhp`) не
/// выполняется НИКОГДА — описка вместо `hp < maxhp`. Следствие в оригинале:
/// дочинив сегмент, крестьянин НЕ переходит на соседний повреждённый, цепочка
/// ремонта пуста, каждый сегмент чинится отдельным ПКМ. У нас написано так,
/// как автор имел в виду: `(not bbuilt) or (hp < maxhp)`.
///
/// Вторая половина условия читается ТОЛЬКО у цепочки ремонта (`repair`), и это
/// осознанное сужение отступления, а не буква оригинала. Причина — вторая
/// ветка `_unit_TryBuild`: приказ `build` по ДОСТРОЕННОЙ стене кончается сразу
/// (`if (not bRepair) and (TObj(pTrgObj).bbuilt)`, unit.script:9416) и снова
/// отдаёт `gc_result_trybuild_buildwall` (:9436-9437). Разреши мы стройке
/// брать повреждённые сегменты — крестьянин с приказом `build` прыгал бы по
/// ним по одному прыжку за тик вечно, ничего не делая. Ремонт этой ловушки не
/// имеет: его конец — `hp >= maxhp` (:9443), а на повреждённом сегменте он
/// работает. Разбор — `docs/design/walls-build.md` §13.
fn wall_needs_work(
    w: &World,
    id: BuildingId,
    repair: bool,
    reachable: impl Fn(V2) -> bool,
) -> bool {
    let Some(b) = w.building(id) else {
        return false;
    };
    if b.built && !(repair && b.hp < w.building_classes[b.class as usize].maxhp) {
        return false;
    }
    let bc = &w.building_classes[b.class as usize];
    let points = b.builder_offsets(bc);
    let n = points.len();
    if n == 0 {
        return false;
    }
    let mut taken = vec![false; n];
    for u in w.units.iter().filter(|u| u.alive) {
        if let crate::world::Order::Build {
            target: t,
            point,
            repair,
            ..
        } = u.order
        {
            // Точку занимает только приказ ТИПА `build`: `if order =
            // gc_obj_order_type_build` (unit.script:9179). Приказы `repair` в
            // этой проверке не участвуют.
            if t == id && !repair && (point as usize) < n {
                taken[point as usize] = true;
            }
        }
    }
    // wallX + bx, wallZ + bz (unit.script:9160-9169).
    let center = wall_pos(w, b);
    points
        .iter()
        .zip(taken)
        .any(|(p, t)| !t && reachable(center + *p))
}

/// Точка сегмента в мире — для клиента (мешу нужны позиция и вариация).
pub fn cell_center(tile: (i32, i32)) -> V2 {
    crate::Map::tile_center(tile.0, tile.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map() -> Map {
        Map::open(64, 64)
    }

    /// Спека §11.1: первый клик по (0,0) — одна клетка; второй по (5,2) —
    /// ровно пять клеток, сначала диагональ, потом прямая
    /// (classes.script:3097-3181).
    #[test]
    fn line_diagonal_then_straight() {
        let m = map();
        assert_eq!(line_cells(&[(10, 10)], &m), vec![(10, 10)]);
        let cells = line_cells(&[(10, 10), (15, 12)], &m);
        assert_eq!(
            cells,
            vec![(10, 10), (11, 11), (12, 12), (13, 12), (14, 12), (15, 12)]
        );
    }

    /// Спека §11.1: из (0,0) в (0,5) — пять клеток по оси Z.
    #[test]
    fn line_along_axis() {
        let m = map();
        let cells = line_cells(&[(10, 10), (10, 15)], &m);
        assert_eq!(
            cells,
            vec![(10, 10), (10, 11), (10, 12), (10, 13), (10, 14), (10, 15)]
        );
    }

    /// Спека §11.2: та же ломаная даёт спрайты 3, 3, 11, 2, 2, 2 —
    /// то есть `wallvariation` 4, 4, 6, 1, 1, 1.
    #[test]
    fn sprites_of_diagonal_line() {
        let m = map();
        let cells = line_cells(&[(10, 10), (15, 12)], &m);
        let s = sprites(&cells);
        assert_eq!(s, vec![3, 3, 11, 2, 2, 2]);
        let v: Vec<u8> = s.iter().map(|x| variation(*x)).collect();
        assert_eq!(v, vec![4, 4, 6, 1, 1, 1]);
    }

    /// Спека §11.2: прямая вдоль X — спрайт 2 (вариация 1), вдоль Z — спрайт 0
    /// (вариация 2), одна клетка — спрайт 2 (classes.script:3010-3013).
    #[test]
    fn sprites_of_straight_lines() {
        let m = map();
        let along_x = sprites(&line_cells(&[(10, 10), (14, 10)], &m));
        assert!(along_x.iter().all(|s| *s == 2));
        assert_eq!(variation(2), 1);
        let along_z = sprites(&line_cells(&[(10, 10), (10, 14)], &m));
        assert!(along_z.iter().all(|s| *s == 0));
        assert_eq!(variation(0), 2);
        assert_eq!(sprites(&[(3, 3)]), vec![2]);
    }

    /// Излом круче 45° даёт «башню» — спрайт 12, вариация 5
    /// (classes.script:3037-3038, спека §8.5).
    #[test]
    fn sharp_turn_makes_tower() {
        // Клетки заданы руками: раскладка ломаной сама сглаживает повороты,
        // а `CreateSprites` обязана уметь и резкий излом.
        let cells = vec![(0, 0), (1, 0), (1, 1)];
        assert_eq!(sprites(&cells), vec![2, 12, 0]);
        assert_eq!(variation(12), 5);
    }

    /// Цель за краем карты зажимается (classes.script:3055-3065): ломаная не
    /// уходит за границу.
    #[test]
    fn target_clamped_to_map() {
        let m = Map::open(16, 16);
        let cells = line_cells(&[(14, 8), (100, 8)], &m);
        assert_eq!(*cells.last().unwrap(), (15, 8));
        assert!(cells.iter().all(|(x, _)| *x < 16));
    }

    /// Клик в ту же клетку лишних клеток не добавляет (:3083-3088).
    #[test]
    fn click_on_same_tile_adds_nothing() {
        let m = map();
        assert_eq!(line_cells(&[(5, 5), (5, 5)], &m), vec![(5, 5)]);
    }

    /// sid берётся по нации и типу стены (misc.script:4136, тело — :4165-4258).
    #[test]
    fn sid_by_nation() {
        use crate::building::USAGE_WEAKWALL;
        assert_eq!(base_sid(USAGE_HARDWALL, 0, false), "eurswa");
        assert_eq!(base_sid(USAGE_HARDWALL, 4, false), "russwa");
        assert_eq!(base_sid(USAGE_HARDWALL, 10, false), "turswa");
        assert_eq!(base_sid(USAGE_HARDWALL, 11, true), "tursga");
        assert_eq!(base_sid(USAGE_WEAKWALL, 0, false), "ukrwwa");
        assert_eq!(base_sid(USAGE_WEAKWALL, 5, true), "ukrwga");
    }
}
