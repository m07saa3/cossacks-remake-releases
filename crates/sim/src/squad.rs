//! Строевые отряды (`TSquad` оригинала, `classes.script:834-1042`): офицер +
//! барабанщик + солдаты одного класса, ФИГУРНАЯ маска из `formations.cfg`,
//! плоские бонусы к урону и защите, hold-режим за стойкость, авто-роспуск при
//! потерях. Спека — `docs/spec/formations.md`, разбор — `docs/design/
//! ya5-formations.md`; раскладка маски — [`crate::formation`].

use crate::formation::{sort_by_direction, FormationDef};
use crate::fx::V2;
use crate::world::{Order, UnitId, World};
use serde::{Deserialize, Serialize};

/// Тиков неподвижного standground до hold-режима: 37.5 с оригинала
/// (`gc_squad_holdmode_time = 150*8*gc_frames_to_time`, dmscript.global:180)
/// × 20 тиков/с.
pub const HOLD_TICKS: u16 = 750;

/// Радиус набора при ПОПОЛНЕНИИ отряда, тайлы:
/// `gc_gameplay_officersearchradius = 1280/gc_pixels_to_tile`
/// (dmscript.global:205, где `gc_pixels_to_tile = 53.3333333`, :172) — ровно
/// 24 тайла. Отсчитывается от ЦЕНТРА МАСС отряда
/// (`_player_FillSquad`, player.script:1020-1022).
///
/// Та же КОНСТАНТА стоит ещё в двух местах оригинала, но механизмы там другие
/// и путать их нельзя: одиночный поиск барабанщика вокруг ВЫДЕЛЕННОГО офицера
/// (`showunitcontrol.inc:514`, `bSearchNearest = False`, `needcount = 1`) и
/// сборка нового отряда у хоста с множителем ×1.25 = 30 тайлов
/// (`data/scripts/units/global.inc/writesquadnew.inc:42`).
pub const FILL_RADIUS_TILES: i32 = 24;

/// Радиус НАБОРА нового отряда в мире, тайлы. Радиусов в оригинале ДВА, и это
/// разные числа: панель проверяет наличие барабанщика по
/// [`FILL_RADIUS_TILES`] = 24 (`data/gui/menu.inc/showunitcontrol.inc:514`), а
/// мир набирает состав по `gc_gameplay_officersearchradius*1.25` = 30
/// (`data/scripts/units/global.inc/writesquadnew.inc:42`). Комментарий
/// оригинала на той же строке объясняет зачем — дословно, вместе с опечаткой:
/// `// Server search units in larger radius, in ca_se if client and server
/// units position not sync.` То есть в отряд СОЗНАТЕЛЬНО может попасть юнит,
/// которого игрок в момент клика «не считал» (спека
/// `docs/spec/squad-assembly.md` §8 п. 4).
pub const ASSEMBLY_RADIUS_TILES: i32 = 30;

/// Шаг колец поиска, тайлы: `precise` в вызовах игрока — ровно 1
/// (`data/scripts/lib/unit.script:6297`, `data/scripts/lib/player.script:1022`).
/// Путь ИИ (`precise = 4.825`, `unit.script:6299`) у нас не воспроизводится:
/// команда игрока туда не попадает.
pub const SEARCH_PRECISE_TILES: i32 = 1;

/// Знаменатель порога роспуска: `gc_player_SquadDismissPercent = 0.25`
/// (dmscript.global:156). Целочисленно: роспуск при `4·живых < base_count`
/// (`progress.inc:15`).
pub const DISMISS_DENOM: u32 = 4;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Squad {
    pub alive: bool,
    pub owner: u8,
    /// Слот кнопки строя, которым отряд собран.
    pub kind: crate::formation::FormationKind,
    /// Индекс маски в [`data::formation::CATALOG`] (`TSquad.fFormation`).
    pub formation: u16,
    /// `TSquad.fBaseCount` — ВМЕСТИМОСТЬ маски на момент создания отряда
    /// (`player.script:929`), а не число собранных юнитов; при смене строя не
    /// обновляется. Роспуск при живых рядовых < base_count/4.
    pub base_count: u32,
    /// Солдаты в порядке списка отряда — он же порядок раздачи клеток.
    pub soldiers: Vec<UnitId>,
    /// Настоящий офицер (`bofficer`, `unit.script:1062-1112`) — только у
    /// пехотных записей с отдельным командиром. У конницы, артиллерии и
    /// «безофицерской» пехоты офицера НЕТ (`writesquadnew.inc:47-56` обнуляет
    /// `officerHnd`, если `_unit_IsOfficer` ложен): там пара, назначенная
    /// интерфейсом, — обычные рядовые внутри `soldiers`.
    pub officer: Option<UnitId>,
    /// Настоящий барабанщик (`bdrummer`, `unit.script:1115-1130`); см.
    /// [`Squad::officer`].
    pub drummer: Option<UnitId>,
    /// Текущий фронт (единичный вектор).
    pub dir: V2,
    /// `TSquad.arGrid` (`classes.script:875`) — КТО стоит в какой клетке маски,
    /// row-major по `width × height` записи. Именно эта таблица, а не порядок
    /// списка, решает, кому какая клетка достанется: оригинал раскладывает её
    /// один раз при сборке ([`fill_grid`], с задней шеренги) и дальше только
    /// правит на каждый приказ движения ([`rebuild_grid`],
    /// `squad.script:322-576`).
    ///
    /// Клетки павших и выбывших из отряда обнуляются
    /// (`classes.script:1010-1026`); у нас — лениво, в начале пересборки:
    /// между смертью и приказом сетку никто не читает.
    pub grid: Vec<Option<UnitId>>,
    /// `TSquad.fNeedRebuild` (`classes.script:866`, `887`): свежесобранный
    /// отряд поднимает флаг, и ПЕРВЫЙ же приказ раздаёт клетки по фактическим
    /// позициям (`squad.script:486`; `_squad_FullRebuildGrid` флаг снимает,
    /// `:262`). Дальше сетка живёт своей жизнью: при развороте кругом
    /// зеркалится, а не пересобирается.
    pub need_rebuild: bool,
    pub stand_ground: bool,
    /// Отряд «вступил в бой»: получил цель — членам разрешена погоня;
    /// сбрасывается, когда целей нет ни у кого (fAgressive оригинала).
    pub aggressive: bool,
    pub hold: bool,
    pub hold_progress: u16,
    /// Кто-то из членов сейчас идёт по приказу (пересчёт каждый тик,
    /// fMoveCount оригинала): не в hold и поиск целей только в упор.
    pub moving: bool,
    /// `[fAddDamage, fAddShield, fAddDamageHold, fAddShieldHold]` — копия
    /// бонусов маски, снятая при постановке строя (`player.script:809-812`).
    /// Хранится в отряде и НЕ пересчитывается при гибели офицера, барабанщика
    /// или части состава — ровно как в оригинале.
    pub bonus: [i32; 4],
}

impl Squad {
    pub fn damage_bonus(&self) -> i32 {
        if self.hold {
            self.bonus[2]
        } else {
            self.bonus[0]
        }
    }

    pub fn shield_bonus(&self) -> i32 {
        if self.hold {
            self.bonus[3]
        } else {
            self.bonus[1]
        }
    }

    /// Маска отряда.
    pub fn def(&self) -> &'static crate::formation::FormationDef {
        &crate::formation::CATALOG[self.formation as usize]
    }

    /// Может ли этот строй вообще войти в режим удержания
    /// (`progress.inc:162`): у кавалерии, `*NB` и артиллерии — нет.
    pub fn can_hold(&self) -> bool {
        data::formation::can_hold(&self.bonus)
    }

    /// Живые члены отряда: солдаты, затем офицер и барабанщик (если они у
    /// отряда вообще есть).
    pub fn members<'a>(&'a self, w: &'a World) -> impl Iterator<Item = UnitId> + 'a {
        self.soldiers
            .iter()
            .copied()
            .chain([self.officer, self.drummer].into_iter().flatten())
            .filter(|id| w.unit(*id).is_some())
    }

    /// Ширина сетки = ширина маски (`TSquad.fWidth`, `player.script:807`).
    pub fn cols(&self) -> u32 {
        self.def().width()
    }

    /// Высота сетки = высота маски (`TSquad.fHeight`, `player.script:808`).
    pub fn rows(&self) -> u32 {
        self.def().height()
    }

    /// `arGrid[row, col]` — кто стоит в клетке.
    pub fn at(&self, row: u32, col: u32) -> Option<UnitId> {
        let cols = self.cols();
        if col >= cols || row >= self.rows() {
            return None;
        }
        self.grid
            .get((row * cols + col) as usize)
            .copied()
            .flatten()
    }

    /// Клетка юнита в сетке отряда — `None`, если клетки нет (юнит сверх
    /// вместимости маски или уже стёрт из сетки).
    pub fn cell_of(&self, id: UnitId) -> Option<(u32, u32)> {
        let cols = self.cols();
        self.grid
            .iter()
            .position(|c| *c == Some(id))
            .map(|k| (k as u32 / cols, k as u32 % cols))
    }

    /// `_squad_GetBaseUnitCount` (`squad.script:98-107`): живые члены минус
    /// офицер и барабанщик. Настоящие командиры в `soldiers` не лежат, поэтому
    /// вычитать нечего: у отряда конницы (командиров нет вовсе) считаются все
    /// сорок всадников, у пехотного — только рядовые.
    pub fn base_units_alive(&self, w: &World) -> u32 {
        self.soldiers
            .iter()
            .filter(|id| w.unit(**id).is_some())
            .count() as u32
    }
}

/// Перед выбором целей: пересчёт флага «отряд движется».
/// Ключ ПОРЯДКА ВСТРЕЧИ кандидата в `_misc_MakeListObjectsInRadius`
/// (`data/scripts/lib/misc.script:2637-2680`), каким его видит вызывающий.
///
/// Список собирается обходом ячеек скан-сетки `i := cellx to cellxmax`
/// (`:2656`), внутри — `j := celly to cellymax` (`:2657`), внутри ячейки —
/// `k := GetCount-1 downto 0` (`:2660`). Оба потребителя читают ГОТОВЫЙ список
/// с конца: `_unit_FindUnitsAndFillList` — `:6217`, `_unit_FindNearestUnit` —
/// `:6163`. Разворот даёт фактический порядок: ячейки по `i` УБЫВАНИЮ, внутри —
/// по `j` УБЫВАНИЮ, внутри ячейки — в порядке ДОБАВЛЕНИЯ юнита в неё.
///
/// РАСХОЖДЕНИЕ (спека `docs/spec/squad-assembly.md` §9 п. 1). Порядок внутри
/// ячейки движковой `gScanGrid` на стартовой расстановке невыводим: юнит
/// дописывается в конец списка ячейки при входе в неё
/// (`data/scripts/lib/unit.script:3145`), а исходную последовательность задаёт
/// порядок создания объектов движком. У нас скан-сетка — derived-данные и
/// пересобирается сортировкой подсчётом по индексу слота
/// ([`crate::grid::ScanGrid::rebuild`]), то есть «порядок добавления» — это
/// ИНДЕКС СЛОТА юнита. Он детерминирован и взят спекой как предложенный
/// вариант. Поэтому и сама решётка здесь не нужна: ключ считается по позиции
/// и слоту.
fn scan_order_key(pos: V2, slot: usize) -> (i32, i32, usize) {
    let (cx, cy) = crate::grid::ScanGrid::cell_of(pos);
    (-cx, -cy, slot)
}

/// `_unit_FindNearestUnit` (`data/scripts/lib/unit.script:6155-6185`):
/// БЛИЖАЙШИЙ по прямой свободный юнит класса `class` строго ближе `radius`
/// (`tmpDist<rad`, `:6174`).
///
/// Ничья решается порядком встречи: сравнение строгое (`tmpDist<minTrgDist`,
/// `:6174`), значит побеждает встреченный ПЕРВЫМ ([`scan_order_key`]).
/// Фильтра охраны здесь НЕТ (`:6169-6171` — только игрок, класс, существование
/// и `TObj.squad<0`): барабанщик в охране годится.
pub fn find_nearest_unit(
    w: &World,
    at: V2,
    radius_tiles: i32,
    owner: u8,
    class: u16,
) -> Option<UnitId> {
    let rad = crate::fx::Fx::from_num(radius_tiles);
    let r2 = rad * rad;
    let mut best: Option<(crate::fx::Fx, (i32, i32, usize), usize)> = None;
    for (i, u) in w.units.iter().enumerate() {
        // Гейт `:6169` плюс `TObj.squad<0` (`:6171`; `bCheckNotInSquad = True`
        // у вызова сборки, `unit.script:6290`).
        if u.owner != owner || u.class != class || !u.is_playable() || u.squad.is_some() {
            continue;
        }
        let d2 = (u.pos - at).len_sq();
        if d2 >= r2 {
            continue;
        }
        let key = (d2, scan_order_key(u.pos, i), i);
        if best.as_ref().is_none_or(|b| key < *b) {
            best = Some(key);
        }
    }
    best.map(|(_, _, i)| UnitId {
        index: i as u32,
        generation: w.units[i].generation,
    })
}

/// `_unit_FindUnitsAndFillList` (`data/scripts/lib/unit.script:6189-6276`) в
/// том единственном режиме, в котором его зовёт игрок: `bSearchNearest = True`,
/// `bSearchSquad = False`, `precise = 1` ([`SEARCH_PRECISE_TILES`]).
///
/// Набор идёт КОЛЬЦАМИ от центра наружу: `trycount := floor(1+rad/precise)`
/// (`:6207`) — 31 кольцо при радиусе 30 и 25 при радиусе 24, — и кандидат
/// принадлежит кольцу `itry`, если `dist <= itry/trycount*rad` и
/// `dist > (itry-1)/trycount*rad`; отдельная ветка `(itry=1) and (dist=0)`
/// (`:6227`) вносит в первое кольцо самого «офицера», стоящего в нуле. Внутри
/// кольца порядок — [`scan_order_key`]. Набор обрывается ровно на
/// `needcount`-м принятом (`:6258-6262`), поэтому лишних в списке не бывает.
///
/// `clear_less` — `bClearLess` оригинала, и он РАЗНЫЙ у двух вызовов: сборка
/// отряда зовёт с `True` (`unit.script:6297`) — набралось меньше штата, список
/// ОЧИЩАЕТСЯ (`Result` присваивается только при `count>=needcount`, `:6260`,
/// дальше `:6271-6272`), отряда нет; пополнение зовёт с `False`
/// (`data/scripts/lib/player.script:1022`) и добирает сколько нашлось
/// (`Result := list.GetCount`, `:6275`).
///
/// Фильтр кандидата — `:6221`: свой игрок, тот же класс (`cid`+`id`
/// оригинала), существует (`gc_statetag_essential_none`, у нас
/// [`crate::world::Unit::is_playable`]) и НЕ охраняет (`_unit_IsGuard`,
/// `:3491-3508`).
///
/// Сюда же свёрнут `GetGameObjectVisibleByHandle` (`misc.script:2663`) —
/// гейт, под которым `_misc_MakeListObjectsInRadius` вообще кладёт объект в
/// список. Тело его не читалось (спека `docs/spec/squad-assembly.md` §9 п. 2);
/// взят предложенный там вариант: «видим» = существует и не спрятан (не внутри
/// здания или корабля), а НЕ «попал в камеру», — иначе состав отряда зависел
/// бы от положения камеры, что для lockstep невозможно. У нас этот гейт
/// отдельным условием не стои́т: его целиком несёт та же
/// [`crate::world::Unit::is_playable`], поэтому молчаливого пропуска здесь
/// нет — есть свёртка двух проверок оригинала в одну нашу.
///
/// Охрана у нас живёт в двух видах — приказ `Order::Guard`
/// (охранять объект) и стойка [`crate::world::Stance::Guard`] (клавиша `G`), —
/// а в оригинале это ОДИН тип приказа `gc_obj_order_type_guard`, поэтому
/// отсекаются оба. Занятые (`TObj.squad >= 0`) в список не идут
/// (`:6233-6234`, ветка `bSearchSquad` игрока не касается) и на порядок
/// остальных не влияют, поэтому отсеиваются сразу.
pub fn find_units_and_fill_list(
    w: &World,
    at: V2,
    radius_tiles: i32,
    owner: u8,
    class: u16,
    needcount: usize,
    clear_less: bool,
) -> Vec<UnitId> {
    if needcount == 0 || radius_tiles <= 0 {
        return Vec::new();
    }
    // `trycount := floor(1+(rad/precise))` (`:6207`); оба радиуса целые, шаг 1.
    let trycount = 1 + radius_tiles / SEARCH_PRECISE_TILES;
    let rad = crate::fx::Fx::from_num(radius_tiles);
    // Квадраты внешних радиусов колец: `(itry/trycount)*rad`.
    let outer: Vec<crate::fx::Fx> = (1..=trycount)
        .map(|k| {
            let r = rad * crate::fx::Fx::from_num(k) / crate::fx::Fx::from_num(trycount);
            r * r
        })
        .collect();
    let mut cand: Vec<(usize, (i32, i32, usize), usize)> = Vec::new();
    for (i, u) in w.units.iter().enumerate() {
        if u.owner != owner
            || u.class != class
            || !u.is_playable()
            || u.is_guard()
            || u.stance == crate::world::Stance::Guard
            || u.squad.is_some()
        {
            continue;
        }
        let d2 = (u.pos - at).len_sq();
        // Номер кольца — первое, чей внешний радиус накрывает точку. Нижняя
        // граница `dist > (itry-1)/trycount*rad` тогда выполняется сама, а
        // `dist = 0` попадает в кольцо 1 — та самая ветка `:6227`.
        let Some(ring) = outer.iter().position(|t| d2 <= *t) else {
            continue;
        };
        cand.push((ring, scan_order_key(u.pos, i), i));
    }
    cand.sort_unstable();
    if clear_less && cand.len() < needcount {
        return Vec::new();
    }
    cand.into_iter()
        .take(needcount)
        .map(|(_, _, i)| UnitId {
            index: i as u32,
            generation: w.units[i].generation,
        })
        .collect()
}

pub(crate) fn pre(w: &mut World) {
    for s in 0..w.squads.len() {
        if !w.squads[s].alive {
            continue;
        }
        let squad = &w.squads[s];
        let moving = squad.members(w).any(|id| {
            matches!(
                w.unit(id).map(|u| u.order),
                Some(Order::Move { arrived: false, .. })
            )
        });
        w.squads[s].moving = moving;
    }
}

/// После атак: hold-таймер, сброс aggressive без целей, авто-роспуск.
pub(crate) fn post(w: &mut World) {
    for s in 0..w.squads.len() {
        if !w.squads[s].alive {
            continue;
        }
        // Роспуск: живых рядовых меньше четверти ВМЕСТИМОСТИ строя
        // (progress.inc:15). Ни бой, ни приказ движения отряд не распускают.
        let alive = w.squads[s].base_units_alive(w);
        if alive * DISMISS_DENOM < w.squads[s].base_count {
            disband(w, s);
            continue;
        }
        // miscext.script:19–35: у движущегося отряда проверка агрессии
        // может предшествовать первому приказу Attack на целый период.
        let any_chase = w.squads[s]
            .members(w)
            .any(|id| w.unit(id).is_some_and(|u| u.chase.is_some()));
        if !any_chase && !w.squads[s].moving {
            w.squads[s].aggressive = false;
        }
        // Hold: стоим смирно, не в бою, никто не движется — и сама маска
        // допускает удержание (progress.inc:162).
        let can_hold = w.squads[s].can_hold();
        let sq = &mut w.squads[s];
        if sq.stand_ground && !sq.aggressive && !sq.moving {
            if !sq.hold && can_hold {
                sq.hold_progress = sq.hold_progress.saturating_add(1);
                if sq.hold_progress >= HOLD_TICKS {
                    sq.hold = true;
                }
            }
        } else if !sq.stand_ground {
            sq.hold = false;
            sq.hold_progress = 0;
        }
    }
}

/// Роспуск: выжившие члены свободны, отряд помечается мёртвым.
pub(crate) fn disband(w: &mut World, s: usize) {
    let ids: Vec<UnitId> = w.squads[s].members(w).collect();
    for id in ids {
        if let Some(u) = w.unit_mut(id) {
            u.squad = None;
        }
    }
    let sq = &mut w.squads[s];
    sq.alive = false;
    sq.soldiers.clear();
    sq.grid.clear();
}

// ---- сетка отряда: arGrid и три процедуры оригинала -------------------------

/// Номер клетки в row-major `arGrid`.
fn ix(cols: u32, row: u32, col: u32) -> usize {
    (row * cols + col) as usize
}

/// Первичная раскладка списка по маске — `_player_SetSquadFormation`
/// (`player.script:819-859`): обход идёт С ЗАДНЕЙ шеренги вперёд
/// (`for i := rows-1 downto 0`), слева направо, поэтому неполный отряд
/// оставляет пустыми ПЕРЕДНИЕ ряды маски. Клетки `O` получают сначала офицер,
/// потом барабанщик (`:845-858`).
///
/// Цикл оригинала, пропускающий офицера с барабанщиком в списке рядовых
/// (`:833-840`), у нас пустой: настоящие командиры лежат отдельными полями
/// [`Squad::officer`]/[`Squad::drummer`] и в `soldiers` не попадают, а у
/// «безофицерского» отряда (конница, артиллерия) `_unit_IsOfficer` ложен для
/// всего состава.
pub fn fill_grid(
    def: &FormationDef,
    soldiers: &[UnitId],
    officer: Option<UnitId>,
    drummer: Option<UnitId>,
) -> Vec<Option<UnitId>> {
    let (cols, rows) = (def.width(), def.height());
    let mut grid = vec![None; (cols * rows) as usize];
    let (mut ind, mut off, mut drum) = (0usize, officer, drummer);
    'main: for row in (0..rows).rev() {
        for col in 0..cols {
            // player.script:827-828 — выход, когда и список кончился, и
            // командиров ставить больше некуда.
            if ind >= soldiers.len() && off.is_none() && drum.is_none() {
                break 'main;
            }
            if ind < soldiers.len() && def.is_unit_cell(row, col) {
                grid[ix(cols, row, col)] = Some(soldiers[ind]);
                ind += 1;
            }
            if def.is_officer_cell(row, col) {
                if let Some(o) = off.take() {
                    grid[ix(cols, row, col)] = Some(o);
                } else if let Some(d) = drum.take() {
                    grid[ix(cols, row, col)] = Some(d);
                }
            }
        }
    }
    grid
}

/// `_squad_GetRowUnitsCount` (`squad.script:168-181`) — сколько ЗАНЯТЫХ мест
/// рядовых в строке сетки.
fn row_units(grid: &[Option<UnitId>], def: &FormationDef, row: u32) -> u32 {
    let cols = def.width();
    (0..cols)
        .filter(|c| grid[ix(cols, row, *c)].is_some() && def.is_unit_cell(row, *c))
        .count() as u32
}

/// `_squad_FullRebuildGrid` (`squad.script:201-263`): полная пересборка сетки
/// ПО ФАКТИЧЕСКИМ ПОЗИЦИЯМ. Занятые клетки маски собираются в список, список
/// сортируется по проекции на `−dir` (первым — самый передний юнит), затем
/// каждая шеренга досортировывается по `hdir = RotateY(dir, −90°)` и
/// раздаётся по клеткам маски слева направо.
///
/// Смысл: передняя шеренга достаётся тем, кто уже впереди, а внутри шеренги
/// юниты не идут крест-накрест. Клетки `O` (маска рядовых там ложна) процедура
/// НЕ трогает, поэтому офицер с барабанщиком остаются на своих местах.
fn full_rebuild_grid(
    grid: &mut [Option<UnitId>],
    def: &FormationDef,
    pos: V2,
    dir: V2,
    at: &impl Fn(UnitId) -> V2,
) {
    let (cols, rows) = (def.width(), def.height());
    let mut list: Vec<UnitId> = Vec::new();
    for row in 0..rows {
        for col in 0..cols {
            if def.is_unit_cell(row, col) {
                if let Some(id) = grid[ix(cols, row, col)] {
                    list.push(id);
                }
            }
        }
    }
    // squad.script:229 — весь список по −dir ПО ВОЗРАСТАНИЮ.
    sort_by_direction(&mut list, pos, V2::new(-dir.x, -dir.y), at);
    let hdir = V2::new(dir.y, -dir.x); // RotateY(dir, −90°), squad.script:235
    let mut ind = 0usize;
    for row in 0..rows {
        // squad.script:243, 247 — шеренга сортируется своим отрезком списка;
        // выход за конец списка оригинал клипует (misc.script:1888-1889).
        let end = (ind + def.row_unit_count(row) as usize).min(list.len());
        if ind < end {
            sort_by_direction(&mut list[ind..end], pos, hdir, at);
        }
        for col in 0..cols {
            if def.is_unit_cell(row, col) {
                grid[ix(cols, row, col)] = list.get(ind).copied();
                if ind < list.len() {
                    ind += 1;
                }
            }
        }
    }
}

/// `_squad_SwapOfficerDrummer` (`squad.script:111-145`): офицер и барабанщик
/// меняются КЛЕТКАМИ. Оригинал ищет их по флагам `_unit_IsOfficer` /
/// `_unit_IsDrummer` (`unit.script:377-395`), у нас это прямо поля отряда,
/// поэтому ищем по идентификатору. Нет одного из двоих — свап не делается
/// (`:139`), и у «безофицерского» отряда процедура пустая.
fn swap_officer_drummer(
    grid: &mut [Option<UnitId>],
    officer: Option<UnitId>,
    drummer: Option<UnitId>,
) {
    let (Some(off), Some(drum)) = (officer, drummer) else {
        return;
    };
    let (Some(a), Some(b)) = (
        grid.iter().position(|c| *c == Some(off)),
        grid.iter().position(|c| *c == Some(drum)),
    ) else {
        return;
    };
    grid.swap(a, b);
}

/// Зеркалирование сетки при развороте кругом (`squad.script:517-573`).
///
/// Каждый столбец `j` переезжает в зеркальный `cols-1-j`, причём занятый
/// отрезок столбца переписывается СНИЗУ ВВЕРХ (`curRow := lRow`, дальше
/// `for i := curRow-1 downto 0`): и фронт с тылом, и фланги меняются местами,
/// то есть отряд разворачивается как единое тело, а не протаскивает юнитов
/// сквозь строй. Клетки командиров сохраняются — их уже поменял
/// [`swap_officer_drummer`] (`squad.script:566-572`).
fn mirror_columns(
    grid: &mut [Option<UnitId>],
    def: &FormationDef,
    officer: Option<UnitId>,
    drummer: Option<UnitId>,
) {
    let (cols, rows) = (def.width(), def.height());
    let mut mirrored: Vec<Option<UnitId>> = vec![None; grid.len()];
    for col in 0..cols {
        // Индексы первой и последней занятой клетки В ПЕРЕЧНЕ мест рядовых
        // этого столбца (squad.script:526-542).
        let (mut first, mut last, mut last_row) = (-1i32, -1i32, -1i32);
        let mut count = 0i32;
        for row in 0..rows {
            if def.is_unit_cell(row, col) {
                count += 1;
                if grid[ix(cols, row, col)].is_some() {
                    if first < 0 {
                        first = count - 1;
                    }
                    last = count - 1;
                    last_row = row as i32;
                }
            }
        }
        let mirror = cols - 1 - col;
        let mut cur_row = last_row;
        let mut count = -1i32;
        for row in 0..rows {
            if !def.is_unit_cell(row, mirror) {
                continue;
            }
            count += 1;
            if count >= first && count <= last && cur_row >= 0 {
                mirrored[ix(cols, row, mirror)] = grid[ix(cols, cur_row as u32, col)];
                // Предыдущее место рядового в исходном столбце, снизу вверх.
                for up in (0..cur_row).rev() {
                    if def.is_unit_cell(up as u32, col) {
                        cur_row = up;
                        break;
                    }
                }
            }
        }
    }
    for row in 0..rows {
        for col in 0..cols {
            let k = ix(cols, row, col);
            let keep = grid[k].is_some() && (grid[k] == officer || grid[k] == drummer);
            if !keep {
                grid[k] = mirrored[k];
            }
        }
    }
}

/// `_squad_RebuildGrid` (`squad.script:322-576`, ветка настоящей маски
/// `form >= 0`) — что происходит с сеткой на КАЖДЫЙ приказ движения
/// (`writemove.inc:46`):
///
/// 1. `reflect` — разворот больше 90° (`:335-337`); ровно 90° не считается;
/// 2. **уплотнение**: дыры в занятых строках затыкаются юнитами из ПОСЛЕДНЕЙ
///    занятой строки (`fromRow := lRow`, `dRow := −1`, `:419-423`), начиная с
///    с того конца шеренги, за которым больше пустых мест (он ближе к центру маски) (`:437-446`). Ветка «тянуть
///    спереди» в оригинале закомментирована (`:412-418`), поэтому первая
///    занятая строка нам не нужна;
/// 3. полная пересборка нужна всегда, КРОМЕ `symmetry > 0`, снятого
///    `fNeedRebuild` и столбцов, симметричных по числу мест (`:485-507`);
/// 4. при `reflect` — обмен клеток командиров (`:509-510`);
/// 5. полная пересборка ([`full_rebuild_grid`]) либо, если она не нужна и был
///    разворот, зеркалирование ([`mirror_columns`], `:512-573`).
// Аргументы — ровно те, что у процедуры оригинала (сетка, маска, флаг, фронт,
// точка приказа) плюс доступ к позициям; сворачивать их в структуру значило бы
// отойти от транскрипции.
#[allow(clippy::too_many_arguments)]
pub fn rebuild_grid(
    grid: &mut [Option<UnitId>],
    def: &FormationDef,
    need_rebuild: &mut bool,
    reflect: bool,
    officer: Option<UnitId>,
    drummer: Option<UnitId>,
    pos: V2,
    dir: V2,
    at: impl Fn(UnitId) -> V2,
) {
    let (cols, rows) = (def.width() as i32, def.height() as i32);
    let cell = |g: &[Option<UnitId>], row: i32, col: i32| -> Option<UnitId> {
        if row < 0 || row >= rows || col < 0 || col >= cols {
            None
        } else {
            g[(row * cols + col) as usize]
        }
    };
    let mask = |row: i32, col: i32| -> bool {
        row >= 0 && row < rows && col >= 0 && col < cols && def.is_unit_cell(row as u32, col as u32)
    };

    // (2) Последняя занятая строка — источник юнитов для дыр (squad.script:394-407).
    let mut from_row = -1i32;
    for row in (0..rows).rev() {
        if def.is_row_used(row as u32) && row_units(grid, def, row as u32) > 0 {
            from_row = row;
            break;
        }
    }
    if from_row >= 0 {
        // Фланг источника: берём конец с большим пустым зазором (squad.script:429-446).
        let (mut left, mut right) = (-1i32, -1i32);
        for col in 0..cols {
            if cell(grid, from_row, col).is_some() && mask(from_row, col) {
                if left < 0 {
                    left = col;
                }
                right = col;
            }
        }
        let (mut from_col, mut d_col) = if left > cols - 1 - right {
            (left, 1i32)
        } else {
            (right, -1i32)
        };
        let d_row = -1i32;
        // Первая непустая строка спереди (squad.script:448-449).
        let mut cur_row = 0i32;
        while cur_row >= 0
            && cur_row < rows
            && (!def.is_row_used(cur_row as u32) || row_units(grid, def, cur_row as u32) == 0)
        {
            cur_row -= d_row;
        }
        'main: while cur_row >= 0 && cur_row < rows && def.is_row_used(cur_row as u32) {
            for col in 0..cols {
                if cell(grid, cur_row, col).is_some() || !mask(cur_row, col) {
                    continue;
                }
                // Тянуть можно только СЗАДИ дыры (squad.script:457).
                let behind = (cur_row - from_row) * d_row > 0
                    || (cur_row == from_row && (col - from_col) * d_col > 0);
                if !behind {
                    break 'main;
                }
                // Источник кончился — у оригинала здесь выход за границу
                // массива, у нас честный выход из уплотнения.
                let Some(moved) = cell(grid, from_row, from_col) else {
                    break 'main;
                };
                grid[(cur_row * cols + col) as usize] = Some(moved);
                grid[(from_row * cols + from_col) as usize] = None;
                // Сдвиг указателя «откуда» на следующий занятый (squad.script:462-475).
                while from_row >= 0 && from_row < rows && cell(grid, from_row, from_col).is_none() {
                    while from_col >= 0
                        && from_col < cols
                        && (cell(grid, from_row, from_col).is_none() || !mask(from_row, from_col))
                    {
                        from_col += d_col;
                    }
                    if cell(grid, from_row, from_col).is_none() || !mask(from_row, from_col) {
                        from_row += d_row;
                        from_col = cols - 1;
                        d_col = -1;
                    }
                }
            }
            cur_row -= d_row;
        }
    }

    // (3) Кому можно зеркалить, а кому — только полная пересборка.
    let mut full = true;
    if def.symmetry > 0 && !*need_rebuild {
        full = !def.columns_balanced();
    }
    // (4) Командиры меняются клетками ДО пересборки (squad.script:509-510).
    if reflect {
        swap_officer_drummer(grid, officer, drummer);
    }
    // (5)
    if full {
        full_rebuild_grid(grid, def, pos, dir, &at);
        *need_rebuild = false; // squad.script:262
    } else if reflect {
        mirror_columns(grid, def, officer, drummer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::Fx;
    use data::formation::{index_of, CATALOG};

    fn def(sid: &str) -> &'static FormationDef {
        &CATALOG[index_of(sid).expect(sid) as usize]
    }

    fn ids(n: u32) -> Vec<UnitId> {
        (0..n)
            .map(|index| UnitId {
                index,
                generation: 0,
            })
            .collect()
    }

    /// Сетка глазами человека: `#` — занятая клетка рядового, `O` — командир,
    /// `.` — пусто, пробел — вне маски.
    fn render(grid: &[Option<UnitId>], def: &FormationDef) -> Vec<String> {
        (0..def.height())
            .map(|row| {
                (0..def.width())
                    .map(|col| {
                        let taken = grid[ix(def.width(), row, col)].is_some();
                        match (def.is_unit_cell(row, col), def.is_officer_cell(row, col)) {
                            (true, _) if taken => '#',
                            (true, _) => '.',
                            (_, true) if taken => 'O',
                            (_, true) => 'o',
                            _ => ' ',
                        }
                    })
                    .collect()
            })
            .collect()
    }

    /// Первичная раскладка идёт С ЗАДНЕЙ шеренги (`player.script:824`):
    /// 20 солдат в `LINE36` — это полная строка 1 и два человека в строке 0.
    /// Клетки `O` (строка 3) достаются офицеру, затем барабанщику (`:845-858`).
    #[test]
    fn fill_grid_starts_from_the_rear_rank() {
        let d = def("LINE36");
        let u = ids(22);
        let grid = fill_grid(d, &u[..20], Some(u[20]), Some(u[21]));
        assert_eq!(
            render(&grid, d),
            vec![
                "##................",
                "##################",
                "                  ",
                "    O        O    ",
            ]
        );
        assert_eq!(grid[ix(18, 1, 0)], Some(u[0]), "первый в списке — в тылу");
        assert_eq!(
            grid[ix(18, 3, 4)],
            Some(u[20]),
            "офицер — в первой клетке O"
        );
        assert_eq!(grid[ix(18, 3, 13)], Some(u[21]));
    }

    /// Уплотнение (`squad.script:419-483`): дыры передних шеренг затыкаются
    /// юнитами ИЗ ПОСЛЕДНЕЙ занятой строки, начиная с дальнего от центра
    /// фланга. Для `LINE36` с 20 живыми это «передняя шеренга полная, остаток
    /// сзади», причём в дыру (0,2) уезжает тот, кто стоял в (1,17).
    #[test]
    fn rebuild_closes_holes_from_the_last_rank() {
        let d = def("LINE36");
        let u = ids(22);
        let mut grid = fill_grid(d, &u[..20], Some(u[20]), Some(u[21]));
        let far_right = grid[ix(18, 1, 17)].expect("тыл занят");
        let mut need = false;
        rebuild_grid(
            &mut grid,
            d,
            &mut need,
            false,
            Some(u[20]),
            Some(u[21]),
            V2::ZERO,
            V2::new(Fx::ONE, Fx::ZERO),
            |_| V2::ZERO,
        );
        assert_eq!(
            render(&grid, d),
            vec![
                "##################",
                "##................",
                "                  ",
                "    O        O    ",
            ]
        );
        assert_eq!(
            grid[ix(18, 0, 2)],
            Some(far_right),
            "тянем с дальнего фланга"
        );
        assert!(!need, "пересборки по позициям тут не было");
    }

    /// Полная пересборка по позициям обязательна свежему отряду
    /// (`fNeedRebuild`, `squad.script:486`) и любой маске с `symmetry = 0`
    /// (`SQUARE15`, `KARE15`). Симметричная маска с уже снятым флагом сетку
    /// сохраняет — это и есть условие `:485-507`.
    #[test]
    fn full_rebuild_is_forced_by_need_flag_and_by_asymmetric_masks() {
        // Позиции: юнит k стоит на востоке тем дальше, чем больше k. Фронт —
        // восток, значит пересборка обязана поставить последних в строку 0.
        let at = |id: UnitId| V2::new(Fx::from_num(id.index), Fx::ZERO);
        let dir = V2::new(Fx::ONE, Fx::ZERO);
        let run = |sid: &str, mut need: bool| -> Vec<Option<UnitId>> {
            let d = def(sid);
            let u = ids(d.count_units());
            let mut grid = fill_grid(d, &u, None, None);
            rebuild_grid(
                &mut grid,
                d,
                &mut need,
                false,
                None,
                None,
                V2::ZERO,
                dir,
                at,
            );
            grid
        };
        // LINE36, флаг снят: сетка осталась той, что дала раскладка с тыла —
        // в строке 0 стоят ПОСЛЕДНИЕ по списку (18..35).
        let keep = run("LINE36", false);
        assert_eq!(keep[ix(18, 0, 0)], Some(ids(36)[18]));
        // Тот же строй со свежим флагом: строку 0 занимают самые восточные,
        // то есть те же 18..35, но порядок внутри шеренги задаёт hdir.
        let fresh = run("LINE36", true);
        let front: Vec<u32> = (0..18)
            .map(|c| fresh[ix(18, 0, c)].unwrap().index)
            .collect();
        let mut sorted = front.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, (18..36).collect::<Vec<_>>(), "фронт — передним");
        // SQUARE15 (symmetry = 0, formations.cfg:1505): пересборка всегда.
        let d = def("SQUARE15");
        assert_eq!(d.symmetry, 0);
        let square = run("SQUARE15", false);
        let mut front: Vec<u32> = (1..5).map(|c| square[ix(5, 0, c)].unwrap().index).collect();
        front.sort_unstable();
        assert_eq!(front, vec![11, 12, 13, 14], "самые восточные — в строку 0");
    }

    /// Зеркалирование при развороте кругом (`squad.script:517-573`): столбец
    /// уезжает в зеркальный, занятый отрезок переписывается снизу вверх, то
    /// есть у полной `LINE36` клетка (i, j) меняется с (1−i, 17−j). Командиры
    /// меняются клетками отдельно (`_squad_SwapOfficerDrummer`).
    #[test]
    fn about_face_mirrors_columns_and_swaps_commanders() {
        let d = def("LINE36");
        let u = ids(38);
        let mut grid = fill_grid(d, &u[..36], Some(u[36]), Some(u[37]));
        let before = grid.clone();
        let mut need = false;
        rebuild_grid(
            &mut grid,
            d,
            &mut need,
            true,
            Some(u[36]),
            Some(u[37]),
            V2::ZERO,
            V2::new(Fx::ONE, Fx::ZERO),
            |_| V2::ZERO,
        );
        for row in 0..2u32 {
            for col in 0..18u32 {
                assert_eq!(
                    grid[ix(18, row, col)],
                    before[ix(18, 1 - row, 17 - col)],
                    "клетка ({row}, {col}) не отзеркалена"
                );
            }
        }
        assert_eq!(
            grid[ix(18, 3, 4)],
            Some(u[37]),
            "офицерскую занял барабанщик"
        );
        assert_eq!(grid[ix(18, 3, 13)], Some(u[36]));
    }

    /// Кавалерийский клин `TRI3` (16×4, шеренги 4/8/12/16): сетка заполняется
    /// целиком, клеток `O` в маске нет, командиров у отряда тоже
    /// (`docs/spec/formations.md` §4.3, §9.3а).
    #[test]
    fn cavalry_wedge_fills_every_cell_without_commanders() {
        let d = def("TRI3");
        let u = ids(40);
        let mut grid = fill_grid(d, &u, None, None);
        let mut need = true;
        rebuild_grid(
            &mut grid,
            d,
            &mut need,
            false,
            None,
            None,
            V2::ZERO,
            V2::new(Fx::ZERO, Fx::ONE),
            |id| V2::new(Fx::from_num(id.index), Fx::ZERO),
        );
        assert_eq!(
            render(&grid, d),
            vec![
                "      ####      ",
                "    ########    ",
                "  ############  ",
                "################",
            ]
        );
        assert_eq!(grid.iter().filter(|c| c.is_some()).count(), 40);
        assert_eq!(d.count_officers(), 0);
    }
}
