//! Маппинг выделения и контекста ввода в `sim::Command` (M3 UX v0).
//! Отправку (session.send_commands) делает Bevy-слой; здесь только решение,
//! КАКАЯ команда родилась из клика/клавиши.

#[cfg(test)]
use crate::logic::fow::Fow;
use crate::logic::select::PickVisibility;
use crate::logic::{pick, select, BuildingView, KillTable, NodeView, UnitView};
use sim::{Command, Fx, OrderRequest, Target, UnitId, V2};

mod target;
pub use target::{WorldPick, WorldTarget};

fn to_v2(p: (f32, f32)) -> V2 {
    V2 {
        x: Fx::from_num(p.0),
        y: Fx::from_num(p.1),
    }
}

/// Радиус ЗАПАСНОГО пика ресурса по точке на земле, тайлов.
///
/// Основной пик — луч против коробки объекта из `.prop`
/// (`crate::logic::pick::env_box_for`, `cursors::visit_mesh_hits`), ровно как у
/// оригинала (`GetGameObjectRayCastAABBByHandle`, `control.script:184`). Этот
/// круг работает только там, где луч не взял НИЧЕГО ([`hover_target`]):
/// сущности объекта может не быть на сцене вовсе (модель ещё разбирается,
/// копии игры нет), и тогда плоский ресурс под самым курсором лучше отдать
/// кругом, чем потерять.
const NODE_PICK: f32 = 0.6;

/// Радиус пика КЛЕТКИ ПОЛЯ — половина диагонали ячейки решётки посева.
///
/// Поле — не отдельные кустики, а СПЛОШНОЙ ковёр: клетки стоят решёткой с
/// шагом `size = 1.6981` тайла (`unit.script:6477`), сам патч пшеницы шире
/// шага (габарит `field.osm` × `DefaultScale = 0.03605085` — 2.11 тайла), а
/// вспаханная декаль под ним ещё шире (2.812 тайла, `misc.script:4286-4306`).
/// Общий радиус [`NODE_PICK`] = 0.6 отвечал лишь на `π·0.6² / 1.6981² ≈ 39 %`
/// площади поля — остальные клики уходили в «идти на землю», и поле выглядело
/// неработающим.
///
/// `шаг / √2` — радиус описанной окружности ячейки: круги соседних клеток
/// перекрываются, а [`node_pick`] берёт БЛИЖАЙШУЮ, поэтому разбиение выходит
/// ровно по ячейкам решётки, как у пика по спрайту в оригинале.
fn field_pick(step: f32) -> f32 {
    step / std::f32::consts::SQRT_2
}

/// Радиус пика конкретного узла: клетка поля — [`field_pick`], дерево и
/// камень — [`NODE_PICK`].
fn node_pick_radius(n: &NodeView) -> f32 {
    if n.field.is_some() {
        field_pick(sim::field::cell_step().to_num::<f32>())
    } else {
        NODE_PICK
    }
}

/// ПКМ по земле: Move (attack=false); по врагу под курсором ИЛИ с зажатой
/// A — attack-move. Пустое выделение — команды нет.
///
/// С пакета «К2 проводка» ветка «враг под курсором» из диспетчера
/// [`rmb_world_command`] не достижима — там врага перехватывает приказ атаки по
/// цели; она осталась ради прямых вызовов и как страховка (враг, которого не
/// взял `attack_target`: например скрытый туманом).
pub fn rmb_command(
    sel: &[UnitId],
    units: &[UnitView],
    teams: &[u8],
    side: u8,
    ray: pick::Ray,
    attack_mod: bool,
    fow: &impl PickVisibility,
) -> Option<Command> {
    if sel.is_empty() {
        return None;
    }
    // Точка на земле лежит в самом луче: пик юнита идёт коробкой
    // (`control.script:184`), а приказ — по точке под мышью.
    let at = (ray.ground.0, ray.ground.2);
    if !attack_mod {
        if let Some(target) = board_target(sel, units, side, ray, fow) {
            return Some(Command::Board {
                units: sel.to_vec(),
                target,
            });
        }
    }
    let enemy = select::click_pick_enemy(units, side, ray, fow)
        .and_then(|id| units.get(id.index as usize))
        .is_some_and(|u| hostile(teams, side, u.owner));
    Some(Command::Move {
        units: sel.to_vec(),
        goal: to_v2(at),
        attack: attack_mod || enemy,
        // Без кисти фронт определяет ядро. Для жеста на земле
        // Press::commands подставляет направление перед отправкой.
        dir: V2::ZERO,
    })
}

/// Свой паром с опущенной аппарелью. Очередь и вместимость проверяет ядро.
pub fn board_target(
    selected: &[UnitId],
    units: &[UnitView],
    side: u8,
    ray: pick::Ray,
    fow: &impl PickVisibility,
) -> Option<UnitId> {
    let target = select::click_pick_any(units, ray, fow)?;
    can_board(selected, units, side, target).then_some(target)
}

fn can_board(selected: &[UnitId], units: &[UnitView], side: u8, target: UnitId) -> bool {
    let Some(ferry) = units.get(target.index as usize) else {
        return false;
    };
    if ferry.owner != side || !matches!(ferry.naval, super::naval::Naval::Ferry { open: true, .. })
    {
        return false;
    }
    selected.iter().any(|id| {
        units.get(id.index as usize).is_some_and(|u| {
            u.alive && !u.hidden && u.id == *id && u.owner == side && !u.naval.is_water()
        })
    })
}

/// Приказ с миникарты (minimap.md §8.3): всегда «идти в точку», без выбора
/// цели-объекта — клик по миникарте не пикает юнита.
///
/// Цели-объекта нет ПО ПОСТРОЕНИЮ, и доказательство лежит не в GUI, а в
/// движковой обёртке: `_control_GetUnitUnderCursor` ПЕРВЫМ делом выходит с
/// нулём, когда курсор над миникартой (`lib/control.script:161-162`). Значит
/// на `onmousedown.inc:480` `goHnd = 0`, и ВСЕ ветки выбора цели — атака
/// (`:494-499`), ресурс (`:503-513`), стройка и посадка внутрь (`:520-536`) —
/// при ПКМ по миникарте недостижимы, `move` остаётся `true`. Второй замок
/// стоит на отпускании: `res` для миникарты не спрашивается, а подставляется
/// константой `1` (`:672-676`), то есть ветка приказа ПО ЦЕЛИ (`res = -1`)
/// тоже не выполняется. «Всегда простой марш» — не упрощение порта, а точное
/// поведение оригинала: искать здесь непереносенную атаку по цели не нужно.
///
/// Зато режим движения берётся из `gbool_gui_goinattackmode` ровно как у
/// приказа по полю (`mode := gc_obj_order_move_mode_attack`, `:809-813`,
/// ключевая `:811`): ПКМ по миникарте с взведённой `A` — это attack-move.
pub fn minimap_move_command(sel: &[UnitId], at: (f32, f32), attack: bool) -> Option<Command> {
    ground_move(sel, at, attack)
}

fn ground_move(sel: &[UnitId], at: (f32, f32), attack: bool) -> Option<Command> {
    (!sel.is_empty()).then(|| Command::Move {
        units: sel.to_vec(),
        goal: to_v2(at),
        attack,
        dir: V2::ZERO,
    })
}

/// Что делает ПКМ по миникарте, КРОМЕ приказа.
///
/// Отдельного «клика по миникарте» у оригинала нет: на отпускании правой
/// кнопки `eventminimap.inc:45-55` синтезирует пару событий мирового поля —
/// сначала `OnMouseDown('RButton')`, сразу за ним `OnMouseDown('RButtonUp')`,
/// — и добивает `GameManagerCancelBrush`. То есть по миникарте проходит тот
/// же тракт, что по земле: гашение режимов охраны и точки обстрела со звуком
/// `cancel` (`onmousedown.inc:446-452`), отказ от выбранного юнита палитры
/// редактора (`:468-473`), `_misc_GUICancelBuilding` призрака постройки
/// (`:641-644`) — и только потом приказ.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct MinimapRmb {
    /// `'RButton'` `:446-452`: взведён guard/attackpoint — гасим их со звуком
    /// `cancel`, и это ВЕСЬ эффект нажатия (ветка приказа лежит в `else`).
    pub cancel_modes: bool,
    /// `'RButton'` `:468-473`: выбран юнит палитры редактора — снять со звуком.
    pub cancel_editor: bool,
    /// `'RButtonUp'` `:641-644`: поднят призрак постройки (`pickedbldhnd<>0`)
    /// — `_misc_GUICancelBuilding(False, False)` со звуком. Приказа при этом
    /// нет: ветка `RButton`, открывающая кисть, требует `pickedbldhnd = 0`
    /// (`:474`).
    pub cancel_building: bool,
    /// Приказ «идти в точку» выделенным юнитам.
    pub order: bool,
}

/// Разбор тракта по состоянию клиента.
///
/// `process` — это `bProcess` оригинала (наблюдатель приказов не отдаёт), и
/// он гейтит ТОЛЬКО внутренности `else`-ветки: гашение режимов (`:446`) и
/// `GameManagerCancelBrush` (`eventminimap.inc:53`) стоят выше него и живут
/// всегда.
pub fn minimap_rmb(
    rmb_cancels: bool,
    process: bool,
    editor_placing: bool,
    ghost: bool,
    has_selection: bool,
) -> MinimapRmb {
    if rmb_cancels {
        // `else` оригинала не выполняется: ни приказа, ни отказа от палитры.
        // А вот `RButtonUp` выполняется всё равно — события синтезируются
        // подряд и безусловно, поэтому призрак постройки гаснет и здесь.
        return MinimapRmb {
            cancel_modes: true,
            cancel_building: process && ghost,
            ..MinimapRmb::default()
        };
    }
    MinimapRmb {
        cancel_modes: false,
        cancel_editor: process && editor_placing,
        cancel_building: process && ghost,
        order: process && !ghost && has_selection,
    }
}

/// Объект ресурса под курсором для ПРИКАЗА: ближайший живой в радиусе
/// [`NODE_PICK`]. Залежи (золото/железо/уголь) крестьянами не добываются — их
/// «добывает» шахта, поэтому в цель ПКМ они не годятся; несозревшее поле тоже
/// (`TRes.brised`, res.script:34; ПКМ по нему не срабатывает,
/// `onmousedown.inc:706`).
pub fn node_under(
    nodes: &[NodeView],
    at: (f32, f32),
    fow: &impl PickVisibility,
) -> Option<sim::NodeId> {
    node_pick(nodes, at, fow, true)
}

/// Тот же пик, для КУРСОРА — и зрелость он теперь проверяет ТОЖЕ.
///
/// **Отступление от оригинала, решение владельца 2026-08-28**
/// (`coverage/improvements.ron`, `scythe-only-over-ripe-field`). Ветка
/// `crGainFood`/`crGainWood`/`crGainStone` в `doupdatecursor.inc:78-85`
/// смотрит только на `TRes.itype` и на коллизию клетки — про `brised` там нет
/// ни слова, и над РАСТУЩИМ полем оригинал показывает косу, хотя ПКМ по нему
/// ничего не сделает (`onmousedown.inc:706`). Владелец решил, что курсор не
/// должен обещать то, чего не будет, и оба пути сведены к одному правилу.
///
/// Функция оставлена отдельной НЕ ради поведения, а ради адреса: если кадр
/// оригинала когда-нибудь покажет косу над всходами, разводить пути обратно
/// придётся именно здесь. Сам курсор с пакета «здание поверх леса» зовёт её
/// не напрямую, а через [`hover_target`] — объект под курсором обязан быть
/// один и тот же у курсора и у приказа.
pub fn node_under_cursor(
    nodes: &[NodeView],
    at: (f32, f32),
    fow: &impl PickVisibility,
) -> Option<sim::NodeId> {
    node_under(nodes, at, fow)
}

fn node_pick(
    nodes: &[NodeView],
    at: (f32, f32),
    fow: &impl PickVisibility,
    require_raised: bool,
) -> Option<sim::NodeId> {
    let mut best: Option<(f32, sim::NodeId)> = None;
    for n in nodes {
        // `n.blocked` — гейт `GetMapCollisionTag(res.x, res.z, True) = 0`,
        // стоящий у оригинала И на курсоре (`doupdatecursor.inc:80`), И на
        // приказе (`onmousedown.inc:703`). Ресурс, накрытый зданием или
        // стеной, не цель ни тому, ни другому; снесли — вернулся.
        if !n.alive || n.deposit || n.blocked || (require_raised && !n.raised) || !fow.los(n.x, n.y)
        {
            continue;
        }
        let (dx, dy) = (n.x - at.0, n.y - at.1);
        let d2 = dx * dx + dy * dy;
        let r = node_pick_radius(n);
        if d2 <= r * r && best.is_none_or(|(bd, ..)| d2 < bd) {
            best = Some((d2, n.id));
        }
    }
    best.map(|(_, id)| id)
}

/// Здание под курсором: первое живое, чей футпринт накрыл точку.
///
/// Проверка — та же `control.script:270-272`, и она спрашивает про
/// ВИДИМОСТЬ СЕЙЧАС (`GetFOWLOSData > 0`), а не про разведанность. Значит
/// ЗАПОМНЕННАЯ постройка в разведанной зоне рисуется, но целью клика не
/// становится — так у оригинала, буквально.
pub fn building_under<'a>(
    buildings: &'a [BuildingView],
    at: (f32, f32),
    fow: &impl PickVisibility,
) -> Option<&'a BuildingView> {
    building_under_ray(buildings, pick::Ray::vertical(at), fow)
}

pub fn building_under_ray<'a>(
    buildings: &'a [BuildingView],
    ray: pick::Ray,
    fow: &impl PickVisibility,
) -> Option<&'a BuildingView> {
    let at = (ray.ground.0, ray.ground.2);
    buildings
        .iter()
        .find(|b| {
            b.alive
                && fow.shows(b.owner, b.x, b.y)
                && b.pick_box
                    .map_or_else(|| b.contains(at), |bounds| bounds.hits(ray, (b.x, b.y)))
        })
        .filter(|b| fow.los(b.x, b.y))
}

/// ОДИН объект под курсором — то, что возвращает `_control_GetUnitUnderCursor`
/// (`control.script:156-274`).
///
/// У оригинала объект РОВНО один: движок стреляет лучом «глаз камеры → точка
/// под мышью», собирает попавшие в AABB объекты и выбирает победителя по
/// `min (1+dist)/prio` (`:258-265`). Дальше и дерево курсора
/// (`doupdatecursor.inc:54`), и обработчик ПКМ (`onmousedown.inc:686`) ветвятся
/// по ЭТОМУ объекту и больше ничего не ищут.
///
/// Наш пик двухступенчатый: сначала луч по мешам сцены (`mesh_*`, эквивалент
/// `GameObjectRayCastMouseRay`), и только если луч не попал ни во что —
/// круг вокруг точки на земле. Ступени именно ЧЕРЕДУЮТСЯ, а не складываются:
/// раньше ресурс искался кругом по земле ДАЖЕ тогда, когда луч уже нашёл
/// здание, и над зданием, построенным в лесу, висел топор. Точка на земле для
/// мыши, наведённой на крышу, лежит на `h/tg(32°) = 1.6·h` тайла ЗА зданием
/// ([`crate::camera::PITCH`]) — то есть в лесу за ним.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Hover {
    pub node: Option<sim::NodeId>,
    pub building: Option<sim::BuildingId>,
}

/// Живой и годный в цель узел ресурса по идентификатору из пика по мешу.
///
/// Гейты те же, что у [`node_pick`]: слот жив и не переиспользован, залежь
/// крестьянам не по зубам, накрытый коллизией ресурс отменён
/// (`doupdatecursor.inc:80`), несозревшее поле не цель (`onmousedown.inc:706`
/// плюс отступление `scythe-only-over-ripe-field`).
fn node_targetable(nodes: &[NodeView], id: sim::NodeId) -> bool {
    nodes
        .get(id.index as usize)
        .is_some_and(|n| n.alive && n.id == id && !n.deposit && !n.blocked && n.raised)
}

fn building_targetable(buildings: &[BuildingView], id: sim::BuildingId) -> bool {
    buildings
        .get(id.index as usize)
        .is_some_and(|b| b.alive && b.id == id)
}

/// Свести пик по мешам и пик по земле к ОДНОМУ объекту.
pub fn hover_target(
    nodes: &[NodeView],
    buildings: &[BuildingView],
    mesh_node: Option<sim::NodeId>,
    mesh_building: Option<sim::BuildingId>,
    ray: pick::Ray,
    fow: &impl PickVisibility,
) -> Hover {
    if let Some(node) = mesh_node.filter(|id| node_targetable(nodes, *id)) {
        return Hover {
            node: Some(node),
            building: None,
        };
    }
    if let Some(building) = mesh_building.filter(|id| building_targetable(buildings, *id)) {
        return Hover {
            node: None,
            building: Some(building),
        };
    }
    // Луч не взял ничего — тогда и перебивать нечего: работает запасной круг
    // по земле (плоская россыпь камня, ковёр поля — у них меша под курсором
    // может не оказаться вовсе).
    let at = (ray.ground.0, ray.ground.2);
    if let Some(node) = node_under(nodes, at, fow) {
        return Hover {
            node: Some(node),
            building: None,
        };
    }
    Hover {
        node: None,
        building: building_under_ray(buildings, ray, fow).map(|b| b.id),
    }
}

/// Враг ли слот `owner` для стороны `side`.
///
/// Единственная точка правды «свой-чужой» — ядро (`World::is_enemy`, маски
/// `enemyplmask`), но клиент видит только команды лобби (`gPlayer[i].team`,
/// снимок `Game::teams`), а по ним отношение считается так же, как его
/// раскладывает `player::setup_teams`: разные команды — враги. Список команд
/// короче слота (наблюдатель, старый снимок) — считаем врагом всякого чужого,
/// как было до появления команд.
pub fn hostile(teams: &[u8], side: u8, owner: u8) -> bool {
    if owner == side {
        return false;
    }
    match (teams.get(side as usize), teams.get(owner as usize)) {
        (Some(a), Some(b)) => a != b,
        _ => true,
    }
}

/// Пик по отдельным снимкам без контекста выделения. Обычный курсор и
/// оба события ПКМ используют WorldPick со всеми попаданиями луча.
pub fn attack_target(
    units: &[UnitView],
    buildings: &[BuildingView],
    teams: &[u8],
    side: u8,
    ray: pick::Ray,
    fow: &impl PickVisibility,
) -> Option<Target> {
    if let Some(id) = select::click_pick_any(units, ray, fow) {
        let u = units.get(id.index as usize)?;
        return hostile(teams, side, u.owner).then_some(Target::Unit(id));
    }
    let b = building_under_ray(buildings, ray, fow)?;
    hostile(teams, side, b.owner).then_some(Target::Building(b.id))
}

/// `_unit_SelectedUnitsCanAttack` (unit.script:10127-10160): хоть один юнит
/// ВЫДЕЛЕНИЯ способен нанести цели урон
/// (`_unit_CanKillIncludeAttMask`, `:202-218` = `mmask(цели) and kmask(меня)`,
/// а если нет — `attmask` любого включённого ствола).
///
/// Это и есть развилка «атаковать или идти»: `cankill` пехоты и крестьянина —
/// `{body, woodwall}` (`SetObjBaseMaterialCanKill`, `unit.script:635` у
/// пикинёра, `:1195` у крестьянина), а материал орудия — `iron`
/// (`unit.script:1716`), и пересечения у этих масок нет. Значит пушку врага
/// пехотой ранить НЕЛЬЗЯ, ПКМ по ней даёт обычный Move, а подойдя, юниты её
/// ЗАХВАТЫВАЮТ (спека `capture-ally-army.md` §3.1, §8 п. 3).
///
/// Чего у нас нет против оригинала: исключения священника
/// (`not bpriest` в `:10137`) — признака `bpriest` в классах ядра нет вовсе
/// (`sim::ai` :291), и отрядной половины функции (`:10145-10156`): выделенные
/// отряды у нас приезжают теми же `UnitId`, что и одиночки.
pub fn selection_can_attack(
    sel: &[UnitId],
    units: &[UnitView],
    buildings: &[BuildingView],
    target: Target,
    kill: &KillTable,
) -> bool {
    selection_can_attack_with_squads(sel, units, buildings, target, kill, &[])
}

fn selection_can_attack_with_squads(
    sel: &[UnitId],
    units: &[UnitView],
    buildings: &[BuildingView],
    target: Target,
    kill: &KillTable,
    squads: &[super::SquadView],
) -> bool {
    let target_mmask = match target {
        Target::Unit(id) => match units.get(id.index as usize) {
            Some(u) => kill.unit_mmask(u.class),
            None => return true,
        },
        Target::Building(id) => match buildings.get(id.index as usize) {
            Some(b) => kill.building_mmask(b.class),
            None => return true,
        },
    };
    // Мёртвые и неизвестные слоты выделения не голосуют. Не нашлось НИКОГО —
    // `False`, как у оригинала (`Result := False` первой строкой,
    // unit.script:10129: пустой список кандидатов приказа атаки не даёт), и
    // ПКМ уходит в ветку движения.
    let live = |id: UnitId| {
        units
            .get(id.index as usize)
            .filter(|u| u.alive && u.id == id)
    };
    let selected = || sel.iter().filter_map(|&id| live(id));
    selected().any(|u| !kill.is_priest(u.class) && kill.unit_can_kill(u.class, target_mmask))
        || selected()
            .filter_map(|u| squads.get(u.squad? as usize))
            .filter(|s| s.alive)
            .filter_map(|s| live(s.representative?))
            .any(|u| kill.unit_can_kill(u.class, target_mmask))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeasantAction {
    Build,
    Repair,
    GoInside,
}

/// Общая развилка курсора, нажатия и отпускания ПКМ для крестьянина.
/// Ремонт имеет приоритет над входом (onmousedown.inc:724–738,
/// doupdatecursor.inc:89–97), включая случай неполной шахты.
pub fn peasant_action(
    buildings: &[BuildingView],
    hover: Hover,
    side: u8,
) -> Option<(sim::BuildingId, PeasantAction)> {
    let id = hover.building?;
    let b = buildings.get(id.index as usize)?;
    if !b.alive || b.id != id || b.owner != side {
        return None;
    }
    let action = if !b.built {
        PeasantAction::Build
    } else if b.hp < b.maxhp {
        PeasantAction::Repair
    } else if b.absorb_free {
        PeasantAction::GoInside
    } else {
        return None;
    };
    Some((id, action))
}

/// На нажатии с выбранным крестьянином доступный объект включает
/// проверку радиуса и сразу снимает режим A, независимо от Shift
/// (onmousedown.inc:503–536). `hover_target` уже исключил недоступные узлы.
pub fn begin_peasant_gesture(
    buildings: &[BuildingView],
    hover: Hover,
    side: u8,
    attack: &mut bool,
) -> bool {
    let use_radius = hover.node.is_some() || peasant_action(buildings, hover, side).is_some();
    if use_radius {
        *attack = false;
    }
    use_radius
}

/// При -1 повторно ищется объект под курсором. Если действие уже
/// невозможно, старый приказ сохраняется (onmousedown.inc:678–748).
/// Без радиуса или при протяжке сохраняем точку нажатия, даже когда
/// курсор на отпускании пересёк границу объекта.
pub fn release_brush(
    sel: &[UnitId],
    at: (f32, f32),
    attack: bool,
    use_radius: bool,
    stretched: bool,
    target: impl FnOnce() -> Option<Command>,
) -> Option<Command> {
    if use_radius && !stretched {
        return target().filter(|cmd| !matches!(cmd, Command::Move { .. }));
    }
    ground_move(sel, at, attack)
}

/// ПКМ без сцены: известные попадания мешей и коробки из снимка.
/// В интерактивном вводе ScenePicks передаёт все попадания в тот же WorldPick.
#[allow(clippy::too_many_arguments)]
pub fn rmb_world_command(
    sel: &[UnitId],
    units: &[UnitView],
    buildings: &[BuildingView],
    nodes: &[NodeView],
    teams: &[u8],
    side: u8,
    ray: pick::Ray,
    attack_mod: bool,
    fow: &impl PickVisibility,
    kill: &KillTable,
    peasants: &[bool],
    mesh_node: Option<sim::NodeId>,
    mesh_building: Option<sim::BuildingId>,
) -> Option<Command> {
    let at = (ray.ground.0, ray.ground.2);
    if sel.is_empty() || attack_mod {
        return ground_move(sel, at, attack_mod);
    }
    let mut pick = WorldPick::new(
        sel,
        units,
        buildings,
        nodes,
        teams,
        side,
        ray,
        fow,
        kill,
        peasants,
        &[],
        &[],
    );
    pick.units(|_, _| 0.);
    for b in buildings {
        if mesh_building == Some(b.id) || b.pick_box.is_some_and(|box_| box_.hits(ray, (b.x, b.y)))
        {
            pick.building(b.id, 0.);
        }
    }
    if let Some(id) = mesh_node {
        pick.node(id, 0.);
    }
    let target = pick.finish();
    target
        .command(sel, buildings, side)
        .or_else(|| ground_move(sel, at, false))
}

/// Есть ли в выделении хоть один КРЕСТЬЯНИН (`usage = gc_obj_usage_peasant`).
///
/// Половина предиката `_unit_CanGoInside` (`unit.script:10048-10055`): в
/// шахту пускают только крестьян. `peasants` — маска классов «это крестьянин»
/// по индексу класса; строит её клиент один раз на приход карты, как и прочие
/// классовые таблицы ([`KillTable`], `CaptureFlags`).
pub fn selection_has_peasant(sel: &[UnitId], units: &[UnitView], peasants: &[bool]) -> bool {
    sel.iter().any(|id| {
        units
            .get(id.index as usize)
            .is_some_and(|u| u.alive && u.id == *id)
            && units
                .get(id.index as usize)
                .and_then(|u| peasants.get(u.class as usize))
                .copied()
                .unwrap_or(false)
    })
}

/// Shift-ПКМ: тот же приказ, но в ХВОСТ очереди (`bClearOrders = False`,
/// `addord = GetGUIShiftStateShift`, onmousedown.inc:858, 496).
///
/// Очередь ядра — 12 слотов, тринадцатый приказ теряется молча
/// (unit.script:4358).
///
/// Гейт `(not GetGUIShiftStateShift)` стоит НЕ только у полевых приказов: тем
/// же аргументом `bClearOrders` он уезжает в стройку — закладку нового здания
/// (`_player_ConstructBuildingList(..., (not GetGUIShiftStateShift), True)`,
/// onmousedown.inc:253 → player.script:1562), достройку и ремонт
/// (`_player_OrderUnitsToBuild(..., (not GetGUIShiftStateShift),
/// TObj(pobj).bbuilt, ...)`, onmousedown.inc:730 → unit.script:9371) и вход в
/// шахту (`_player_OrderUnitsToGoInside(..., (not GetGUIShiftStateShift),
/// ...)`, onmousedown.inc:737 → player.script:1340). По сети тот же флаг едет
/// полем `clrord` пакета `ReadOrder` (readorder.inc:9, 42) — правило одно на
/// все ветки, а не пять разных. Отдельного поля «в очередь» в команде нет:
/// признак — сама обёртка [`Command::Enqueue`].
///
/// Как есть уходят ровно два приказа, и оба по факту, а не по недосмотру:
/// у стены `bClearOrders` жёстко истинен (`writewall.inc:133`), а точка сбора
/// (`_unit_SetRallyPoint`) — свойство ЗДАНИЯ, а не приказ в очереди юнита.
pub fn queued(cmd: Command) -> Command {
    match cmd {
        Command::Move {
            units,
            goal,
            attack,
            dir,
        } => Command::Enqueue {
            units,
            order: OrderRequest::Move { goal, attack, dir },
        },
        Command::Landing { units, goal, dir } => Command::Enqueue {
            units,
            order: OrderRequest::Landing { goal, dir },
        },
        Command::Board { units, target } => Command::Enqueue {
            units,
            order: OrderRequest::Board { target },
        },
        Command::Attack { units, target } => Command::Enqueue {
            units,
            order: OrderRequest::Attack { target },
        },
        Command::Gather { units, node } => Command::Enqueue {
            units,
            order: OrderRequest::Gather { node },
        },
        // Охрана: `bClearOrders := not Shift` (onmousedown.inc:399). Кого
        // приказ достанет, решает `sim::guard::recipients` — и в варианте с
        // Shift тоже (лимит двух ближайших применяется одинаково).
        Command::Guard { units, target } => Command::Enqueue {
            units,
            order: OrderRequest::Guard { target },
        },
        // Обстрел точки: `bClearOrders := not Shift` (onmousedown.inc:417) —
        // с Shift приказ ложится В ХВОСТ очереди, без Shift сносит её.
        Command::AttackPoint { units, point } => Command::Enqueue {
            units,
            order: OrderRequest::AttackPoint { point },
        },
        // Закладка нового здания: `_player_ConstructBuildingList(myPlHnd, cid,
        // sid, px, pz, gSelectedObjects, (not GetGUIShiftStateShift), True)`
        // (onmousedown.inc:253). Shift не отменяет саму закладку — котлован
        // ставится и цена списывается одинаково; он гасит только `bClearOrders`
        // приказа крестьянам (player.script:1562). Строители = `builders`
        // команды (это `gSelectedObjects` оригинала), поэтому они и становятся
        // `Enqueue::units`.
        Command::Construct {
            owner,
            class,
            pos,
            builders,
        } => Command::Enqueue {
            units: builders,
            order: OrderRequest::Construct { owner, class, pos },
        },
        // Достройка чужого котлована и ремонт — ОДНА ветка ПКМ
        // (onmousedown.inc:730), разведённая по `TObj(pobj).bbuilt`: недострой
        // даёт `bRepair = False`, целое повреждённое здание — `True`. Флаг
        // очереди у обоих общий.
        Command::Build { units, target } => Command::Enqueue {
            units,
            order: OrderRequest::Build { target },
        },
        Command::Repair { units, target } => Command::Enqueue {
            units,
            order: OrderRequest::Repair { target },
        },
        // Вход в шахту: `(not GetGUIShiftStateShift)` (onmousedown.inc:737).
        // Кого именно шахта примет, решает ядро по расстоянию и свободным
        // местам — с Shift ровно так же.
        Command::GoInside { units, target } => Command::Enqueue {
            units,
            order: OrderRequest::GoInside { target },
        },
        other => other,
    }
}

/// Геометрическая проверка для маркера: под курсором есть юнит, здание
/// или ресурс. Для результата `-1` нужен включённый при нажатии флаг
/// радиуса (onmousedown.inc:503–536) и смещение строго меньше радиуса
/// (cossacks.exe:0x007a1bcc–0x007a1be2).
///
/// Радиус пика по объекту ресурса тот же, что у [`node_under`], но залежи и
/// несозревшие поля здесь тоже считаются объектом.
pub fn object_under(
    units: &[UnitView],
    buildings: &[BuildingView],
    nodes: &[NodeView],
    ray: pick::Ray,
    fow: &impl PickVisibility,
) -> bool {
    let at = (ray.ground.0, ray.ground.2);
    if select::click_pick_any(units, ray, fow).is_some() {
        return true;
    }
    if building_under_ray(buildings, ray, fow).is_some() {
        return true;
    }
    nodes.iter().any(|n| {
        n.alive && fow.los(n.x, n.y) && {
            let (dx, dy) = (n.x - at.0, n.y - at.1);
            let r = node_pick_radius(n);
            dx * dx + dy * dy <= r * r
        }
    })
}

/// Родился ли от этого ПКМ маркер `movearrow` (`onmousedown.inc:863-871`):
/// стрелку ставит ТОЛЬКО ветка «идти на землю» и ТОЛЬКО без Shift.
///
/// Приказ по цели (атака, добыча, стройка, вход в здание) и Shift-очередь
/// стрелку не порождают; attack-move по пустой земле — порождает, потому что
/// `gbool_gui_goinattackmode` гасится в той же ветке строкой выше (`:866`).
pub fn spawns_move_arrow(
    cmd: &Command,
    units: &[UnitView],
    buildings: &[BuildingView],
    nodes: &[NodeView],
    ray: pick::Ray,
    shift: bool,
    fow: &impl PickVisibility,
) -> bool {
    !shift
        && matches!(cmd, Command::Move { .. })
        && !object_under(units, buildings, nodes, ray, fow)
}

/// ПКМ при выделенных СВОИХ зданиях — точка сбора (`_unit_SetRallyPoint`,
/// unit.script:11750-11776).
///
/// Список, а не одно здание: движковая `SelectedUnitsSetRallyPoint(x, z)`
/// (`onmousedown.inc:893`) работает по всему выделению, а `gSelectedObjects`
/// у оригинала держит все выделенные постройки (`onselection.inc:162-169`).
pub fn rally_command(buildings: &[sim::BuildingId], at: (f32, f32)) -> Command {
    Command::SetRally {
        buildings: buildings.to_vec(),
        pos: to_v2(at),
    }
}

/// ЛКМ в режиме обстрела точки (`gbool_gui_attackpointmode`,
/// `onmousedown.inc:413-433`): приказ по МИРОВОЙ ТОЧКЕ под курсором, цели нет
/// (`ftarget := 0`, player.script:2471).
///
/// Список — всё выделение целиком: оригинал зовёт
/// `_player_OrderUnitsToAttackPoint` сперва для `gSelectedObjects` (:415), а
/// затем ещё раз, поимённым списком юнитов, для КАЖДОГО выделенного отряда
/// (:428); у нас выделение плоское, поэтому оба вызова — один. Отбор
/// «кому приказ» делает ядро по `bartprepare` (`World::order_attack_point`,
/// player.script:2456): остальным из списка не происходит ничего.
///
/// Shift — [`queued`] (`bClearOrders := not Shift`, :417).
pub fn attack_point_command(sel: &[UnitId], at: (f32, f32)) -> Option<Command> {
    (!sel.is_empty()).then(|| Command::AttackPoint {
        units: sel.to_vec(),
        point: to_v2(at),
    })
}

/// Тот же приказ ПОСТРОЙКАМ выделения (кирпич N-C110, ядро — N-K84).
///
/// Оригинал не разделяет: `_player_OrderUnitsToAttackPoint(myPlHnd,
/// gSelectedObjects, x, z, (not GetGUIShiftStateShift))`
/// (`onmousedown.inc:417`) гоняет по одному списку, где лежат и войска, и
/// постройки (`onselection.inc:162-169`), а внутри стоит один гейт
/// `bartprepare` (`player.script:2450-2463`, условие — `:2456`), «не здание»
/// не проверяется нигде. Без этой команды приказ обстрела точки постройке из
/// клиента недостижим, а значит не наблюдаем и парный ему «стоп»
/// ([`stop_buildings_command`]).
///
/// Shift здесь НЕ разводится: очереди приказов у постройки в ядре нет — только
/// поле `attack_point` ([`sim::World`] `order_attack_point_buildings`,
/// issue.rs:172-186), поэтому `bClearOrders` менять нечему.
pub fn attack_point_buildings_command(sel: &[sim::BuildingId], at: (f32, f32)) -> Option<Command> {
    (!sel.is_empty()).then(|| Command::AttackPointBuildings {
        buildings: sel.to_vec(),
        point: to_v2(at),
    })
}

/// Выделенные постройки, у которых кнопки «атаковать / не атаковать» есть:
/// `bcansearchvictim` — у класса включён хоть один ствол
/// (`showunitcontrol.inc:493`, кирпич N-K112) — спрашивается у мира, как и
/// прочие свойства класса постройки.
pub fn search_enemy_buildings(
    sel: &[sim::BuildingId],
    w: Option<&sim::World>,
) -> Vec<sim::BuildingId> {
    let Some(w) = w else {
        return Vec::new();
    };
    sel.iter()
        .copied()
        .filter(|id| {
            w.building(*id)
                .and_then(|b| w.building_classes.get(b.class as usize))
                .is_some_and(|bc| bc.weapon.is_some())
        })
        .collect()
}

/// `Command::SearchEnemyBuildings` по списку [`search_enemy_buildings`];
/// пустой список — команды нет.
pub fn search_enemy_buildings_command(sel: &[sim::BuildingId], on: bool) -> Option<Command> {
    (!sel.is_empty()).then(|| Command::SearchEnemyBuildings {
        buildings: sel.to_vec(),
        on,
    })
}

/// ЛКМ по НЕ-врагу в режиме охраны (`gbool_gui_guardmode`,
/// `onmousedown.inc:392-402`): приказ ОХРАНЫ с целью-объектом
/// (`_player_OrderUnitsToGuard(GetPlayerHandleInterfaceIO, gSelectedObjects, trgHnd, not Shift)`).
///
/// В команду уходит ВСЁ выделение: кого из него приказ достанет на самом деле
/// — не дело клиента, это считает ядро чистой [`sim::guard::recipients`]
/// (сортировка по дистанции, гейты `bcapture`/играбельности, лимит
/// `sim::guard::MAX_GUARDS = 2`). Второй копии отбора в клиенте быть не должно:
/// выделение разошлось бы с симуляцией.
///
/// Гейт «цель не враг» (`onmousedown.inc:398`) стои́т ВЫШЕ, у вызывающего:
/// он же гасит курсор в `crNotGuard` до клика.
///
/// Shift — [`queued`] (`bClearOrders := not Shift`, `:399`).
pub fn guard_target_command(sel: &[UnitId], target: Target) -> Option<Command> {
    (!sel.is_empty()).then(|| Command::Guard {
        units: sel.to_vec(),
        target,
    })
}

/// Снять с выделения тех, кто получил приказ охраны
/// (`SetGameObjectPickedByHandle(goHnd, False)`, `player.script:2435-2441`).
///
/// Единственный видимый отклик приказа охраны: звука и сообщения у него нет
/// (`order-feedback.md:249` — «нет / нет / нет»), а юниты, ушедшие охранять,
/// исчезают из рамки. Список `got` обязан приходить из
/// [`sim::guard::recipients`], а не считаться здесь заново.
pub fn drop_guards(current: &mut Vec<UnitId>, got: &[UnitId]) {
    current.retain(|id| !got.contains(id));
}

/// `Ctrl+S` — стоп выделенным ЮНИТАМ.
///
/// У оригинала список один: `_player_StopSelectedUnits(plInd,
/// gSelectedObjects, gSelectedSquads, True)` (`onshortcut.inc:314`), и в
/// `gSelectedObjects` лежат и войска, и постройки (`onselection.inc:162-169`
/// добавляет туда каждое подходящее здание). У нас выделение разведено на два
/// поля (`input::SelRes`), и `sim::Command` тоже разведена, поэтому
/// одному нажатию отвечают ДВЕ команды: эта и [`stop_buildings_command`] —
/// обе в одном `send_commands`, то есть в одном такте и в постоянном порядке.
pub fn stop_command(sel: &[UnitId]) -> Option<Command> {
    (!sel.is_empty()).then(|| Command::Stop {
        units: sel.to_vec(),
    })
}

/// `Ctrl+S` — тот же стоп выделенным ПОСТРОЙКАМ (кирпич N-C110, долг N-K117).
///
/// Оригинал гоняет по всему `gSelectedObjects` один цикл
/// (`player.script:566-571`) с фильтром внутри:
///
/// ```text
/// if (not _unit_IsBuilding(goHnd)) or (_unit_GetUsage(goHnd)=gc_obj_usage_tower) then
/// _unit_Stop(goHnd);            // player.script:569-570
/// ```
///
/// Тот же фильтр стоит у сетевого приёмника (`readstop.inc:19-20`), то есть он
/// не частность одной ветки. Клиент его НЕ повторяет: отбор «слушает только
/// башня» живёт в ядре ([`sim::building_combat::stop`]), и второй копии здесь
/// быть не должно — иначе выделение и симуляция разъедутся. Отсюда: сюда
/// уезжает ВСЁ выделение построек, а не одни башни.
///
/// Отсева требует лишь мёртвое: хост валидирует список целиком
/// (`crates/net/src/host.rs:437-441` — «все постройки свои»), поэтому один
/// снесённый идентификатор отменил бы приказ и живым. Фильтрует вызывающий
/// (`input::buildings_valid`).
///
/// Отказа нет: при выделении одних зданий, ни одно из которых не башня, у
/// оригинала тоже не происходит ничего и молча (`stop-order.md` §7 п. 8).
pub fn stop_buildings_command(sel: &[sim::BuildingId]) -> Option<Command> {
    (!sel.is_empty()).then(|| Command::StopBuildings {
        buildings: sel.to_vec(),
    })
}

/// Шаг ручного поворота строя (Q/E). В оригинале угол непрерывный (ПКМ-драг
/// стретч-браша), клавишного шага нет — 45° наша квантизация того же
/// механизма.
pub const ROTATE_STEP_DEG: f32 = 45.0;

/// Обратное к `logic::yaw_from_dir` (yaw = atan2(−dx, −dy)).
pub fn dir_from_yaw(yaw: f32) -> (f32, f32) {
    (-yaw.sin(), -yaw.cos())
}

/// Q/E — поворот выделенных ОТРЯДОВ на ±45° вокруг собственного центра:
/// по команде `sim::Command::Rotate` на отряд, dir = текущий фронт отряда,
/// повёрнутый на шаг (clockwise — по часовой на экране, вид сверху).
/// Юниты вне отрядов игнорируются — у оригинала поворот является механикой
/// строя (см. crates/sim/src/command.rs::Rotate). Отряд без известного
/// фронта (yaw None — мёртвый) пропускается.
pub fn rotate_commands(
    sel: &[UnitId],
    units: &[UnitView],
    squad_yaws: &[Option<f32>],
    clockwise: bool,
) -> Vec<Command> {
    // Отряды выделения и их юниты — в порядке появления (детерминизм команд).
    let mut squads: Vec<(u16, Vec<UnitId>)> = Vec::new();
    for id in sel {
        let Some(u) = units.get(id.index as usize) else {
            continue;
        };
        if !u.alive || u.id != *id {
            continue;
        }
        let Some(s) = u.squad else {
            continue;
        };
        match squads.iter_mut().find(|(k, _)| *k == s) {
            Some((_, list)) => list.push(*id),
            None => squads.push((s, vec![*id])),
        }
    }
    let step = ROTATE_STEP_DEG.to_radians() * if clockwise { 1.0 } else { -1.0 };
    let (sin, cos) = step.sin_cos();
    squads
        .into_iter()
        .filter_map(|(s, members)| {
            let yaw = (*squad_yaws.get(s as usize)?)?;
            let (dx, dy) = dir_from_yaw(yaw);
            // Поворот по часовой на экране (мир: x вправо, y вниз экрана).
            let dir = (dx * cos - dy * sin, dx * sin + dy * cos);
            Some(Command::Rotate {
                units: members,
                dir: to_v2(dir),
            })
        })
        .collect()
}

/// ТЕКУЩИЙ фронт выделения — единичный вектор, среднее по направлениям
/// выделенных отрядов (`TSquad.fDir`, у нас `squad_yaws`).
///
/// Это направление, которое оригинал оставляет строю при Ctrl:
/// `SLogicFrmRotateSetStaticDir(GetGUIShiftStateCtrl)` (onmousedown.inc:570) —
/// «статический фронт» одиночного отряда. Короткий клик без Ctrl задаёт
/// направление от опоры к цели (single-brush.md §2).
///
/// `None` — в выделении нет ни одного живого отряда с известным фронтом
/// (одиночки вне строя): направления у такого выделения просто нет.
pub fn current_front(
    sel: &[UnitId],
    units: &[UnitView],
    squad_yaws: &[Option<f32>],
) -> Option<(f32, f32)> {
    let mut seen: Vec<u16> = Vec::new();
    let (mut sx, mut sy) = (0.0f32, 0.0f32);
    for id in sel {
        let Some(u) = units.get(id.index as usize) else {
            continue;
        };
        if !u.alive || u.id != *id {
            continue;
        }
        let Some(s) = u.squad else { continue };
        if seen.contains(&s) {
            continue;
        }
        let Some(Some(yaw)) = squad_yaws.get(s as usize).copied() else {
            continue;
        };
        seen.push(s);
        let (dx, dy) = dir_from_yaw(yaw);
        sx += dx;
        sy += dy;
    }
    let len = (sx * sx + sy * sy).sqrt();
    (len > 1e-6).then(|| (sx / len, sy / len))
}

/// G — переключатель СТОЙКИ Guard (`unit|guard`, hotkeys.cfg:104-111): у
/// большинства выделенных стойка не `Guard` — включить `Guard`, иначе (включая
/// ничью) снять в `Normal` (`cancelguard`, onshortcut.inc:348-365). В оригинале
/// guard — приказ на 2 ближайших юнита; у нас это флаг стойки на всё выделение
/// (см. `sim::Stance` и `Command::SetStance`, разбор m5-region-gate.md).
///
/// НЕ путать с [`stand_ground_command`] (bstandground, «держать позицию») —
/// это разные механики оригинала (четыре кнопки HUD, а не один переключатель).
///
/// **Тракт хоткея `G` этой функцией больше не пользуется** (пакет N-C12):
/// «переключатель по большинству» — не оригинал. У игры на `G` висят ДВЕ
/// записи (`unit|guard` и `unit|cancelguard`, hotkeys.cfg:104-111), и решают
/// они не большинством, а состоянием: не охраняешь — взводится РЕЖИМ КУРСОРА
/// и охрана назначается кликом по цели; охраняешь — `_unit_ClearOrders`
/// (onshortcut.inc:349-365). Разбор — [`crate::logic::hotkeys::guard_press`].
/// Функция оставлена для кнопки панели, когда та появится.
pub fn guard_command(sel: &[UnitId], units: &[UnitView]) -> Option<Command> {
    let mut guard_cnt = 0usize;
    let mut total = 0usize;
    for id in sel {
        if let Some(u) = units.get(id.index as usize) {
            if u.alive && u.id == *id {
                total += 1;
                if matches!(u.stance, sim::Stance::Guard) {
                    guard_cnt += 1;
                }
            }
        }
    }
    if total == 0 {
        return None;
    }
    let off_cnt = total - guard_cnt;
    let stance = if off_cnt > guard_cnt {
        sim::Stance::Guard
    } else {
        sim::Stance::Normal
    };
    Some(Command::SetStance {
        units: sel.to_vec(),
        stance,
    })
}

/// Переключатель StandGround: у большинства выделенных выключен — включить,
/// иначе (включая ничью) выключить.
///
/// **Тракт хоткеев `S`/`C` этой функцией не пользуется** (пакет N-C12): у
/// оригинала это ДВА разных действия на двух клавишах — `unit|standground`
/// (`S`, hotkeys.cfg:88-91) ставит флаг, `unit|nostandground` (`C`, :92-95)
/// снимает, и обе ветки безусловны внутри своей кнопки
/// (`_unit_ListSetStandGround(..., True/False, ...)`, onshortcut.inc:392-393).
/// Переключателя «по большинству» в игре нет вовсе; функция остаётся для
/// кнопки панели.
pub fn stand_ground_command(sel: &[UnitId], units: &[UnitView]) -> Option<Command> {
    let mut on_cnt = 0usize;
    let mut total = 0usize;
    for id in sel {
        if let Some(u) = units.get(id.index as usize) {
            if u.alive && u.id == *id {
                total += 1;
                if u.stand_ground {
                    on_cnt += 1;
                }
            }
        }
    }
    if total == 0 {
        return None;
    }
    let off_cnt = total - on_cnt;
    Some(Command::StandGround {
        units: sel.to_vec(),
        on: off_cnt > on_cnt,
    })
}

// ---- строй (пакет Я5) ----------------------------------------------------

/// Панель офицера в модели ОРИГИНАЛА: состав набирается РАДИУСОМ В МИРЕ
/// (кирпич N-K88; клиентская половина — N-C48).
///
/// Клиент состава не собирает вовсе: команда несёт офицера, тип рядового и
/// маску ([`Command::AssembleSquad`], `eventunitcontrol.inc:391-418`), а
/// набирает мир (`World::assemble_squad`). Клиенту остаются ровно два числа
/// панели — «есть ли рядом барабанщик» (`bdrummerexists`,
/// `showunitcontrol.inc:513-518`) и «сколько свободных рядовых каждого типа
/// рядом» (`arrOfficerUnitsCount[j]`, `:1454-1469`), — и оба считаются ТОЙ ЖЕ
/// функцией, что и мир, [`sim::squad::find_units_and_fill_list`].
///
/// **Радиусов два, и они разные не по нашей воле**: панель считает по
/// `gc_gameplay_officersearchradius = 24` тайла (`:514`, `:1454`;
/// dmscript.global:205), а мир набирает по `24 × 1.25 = 30`
/// (`writesquadnew.inc:42`). В отряд поэтому попадают юниты, которых игрок в
/// момент клика «не считал», — осознанное поведение оригинала (спека
/// `docs/spec/squad-assembly.md` §8 п. 4), а не рассинхрон.
#[derive(Clone, Debug)]
pub struct OfficerPanel {
    /// `gint_gui_unitcontroluid` — ПРЕДСТАВИТЕЛЬ панели
    /// (`showunitcontrol.inc:578`), он же `fofficer` команды
    /// (`eventunitcontrol.inc:399`, `:411`). Всё выделение сюда не входит:
    /// офицер в команде ровно один.
    pub officer: UnitId,
    /// Запись `gCountry[cid].officers[ind]`, найденная по СОБСТВЕННОМУ sid
    /// показанного юнита (`officersid := sid` у не-отряда, `:621-623`;
    /// `_country_GetOfficersIndexByOfficerSID`, `:1625`). Само её наличие и
    /// есть `bofficerexists` (`:508-512`).
    pub entry: &'static sim::formation::OfficerFormations,
    /// `bdrummerexists` (`:513-518`).
    pub drummer: bool,
    /// Типы рядовых `units[j]` записи после фильтра членства нации
    /// ([`officer_unit_types`]) — порядок клеток полосы (`enum`, `:1698`).
    pub types: Vec<&'static str>,
    /// Класс каждого типа в `World::classes`: он уезжает в команду вместо
    /// `fsid` тега (`eventunitcontrol.inc:394`, `:410`). `None` — такого
    /// класса в сборке ядра нет (сценарные наборы беднее данных игры).
    pub classes: Vec<Option<u16>>,
    /// `arrOfficerUnitsCount[j]` — свободных рядовых этого типа в радиусе 24
    /// (`:1454-1469`). Считается ТОЛЬКО при выбранном строе (`:1432`), иначе
    /// нули: без выбора строя полосы нет и считать нечего (`:1634`).
    pub counts: Vec<u32>,
}

/// Класс по sid ЛИНЕЙНЫМ поиском, как это делает ядро в
/// `World::assemble_squad`: вектор `World::classes` сортирован по sid только
/// у сборки из данных игры, а сценарные наборы кладут классы своим порядком
/// (`sim::scenario::m1_classes`), и двоичный поиск на них промахивается.
fn class_of(w: &sim::World, sid: &str) -> Option<u16> {
    w.classes
        .iter()
        .position(|c| c.sid == sid)
        .map(|i| i as u16)
}

/// Гейты панели офицера — построчно `showunitcontrol.inc:504-518` и
/// `:1625-1626`.
///
/// * `bofficerexists` — sid ПОКАЗАННОГО юнита найден как `officersid` записи
///   страны (`:508-512`). Поэтому «офицером» панели оказывается и всадник, и
///   орудие, и «безофицерская» пехота: у них `officersid = drummersid =
///   units[0]` (`country.script:2432-2433`, `2492-2493`, `2259-2260`).
/// * `bdrummerexists` — `_unit_FindUnitsAndFillList(px, py, 24, cid,
///   drummerid, plHnd, needcount = 1, -1, False, False, bClearLess = True, 1,
///   list)` вернул `count > 0` (`:514`, `:519-520`). Именно `…FillList`, а не
///   `…FindNearestUnit`, поэтому гейт ПАНЕЛИ отсекает барабанщика в охране
///   (`_unit_IsGuard`, `unit.script:6221`), а набор в МИРЕ — нет
///   (`:6169-6171`, спека §8 п. 6): квирк оригинала, воспроизведён как есть.
///   Себя поиск не исключает, поэтому у «безофицерских» записей барабанщиком
///   находится сам офицер и гейт проходит всегда.
///
/// `None` — панели офицера нет: юнита нет, он В ОТРЯДЕ (`bsquadunit`, тогда
/// работает другая ветка, `:1537-1592`) или его sid не офицерский.
/// `counting` — `:1432`: пока строй не выбран, счётчики не считаются вовсе.
pub fn officer_panel(
    w: &sim::World,
    rep: UnitId,
    cid: u8,
    nation: &sim::nation::Nation,
    counting: bool,
) -> Option<OfficerPanel> {
    let u = w.unit(rep)?;
    if u.squad.is_some() {
        return None;
    }
    let sid = w.classes.get(u.class as usize)?.sid.clone();
    let entry = data::formation::entry_by_officer(&sid, cid)?;
    let (at, owner) = (u.pos, u.owner);
    let drummer = class_of(w, entry.drummer).is_some_and(|c| {
        !sim::squad::find_units_and_fill_list(
            w,
            at,
            sim::squad::FILL_RADIUS_TILES,
            owner,
            c,
            1,
            true,
        )
        .is_empty()
    });
    let types = officer_unit_types(entry, nation);
    let classes: Vec<Option<u16>> = types.iter().map(|s| class_of(w, s)).collect();
    let counts = classes
        .iter()
        .map(|c| match c {
            Some(c) if counting => units_nearby(w, at, owner, *c),
            _ => 0,
        })
        .collect();
    Some(OfficerPanel {
        officer: rep,
        entry,
        drummer,
        types,
        classes,
        counts,
    })
}

/// `arrOfficerUnitsCount[j]` — свободные рядовые ОДНОГО типа в радиусе 24
/// (`showunitcontrol.inc:1454-1469`).
///
/// Оригинал делает ОДИН проход с `id = -1` (все свои) и раскладывает
/// найденных по первому подходящему `units[j]` (`:1456-1468`); мы спрашиваем
/// по классу. Результат тот же — типы в `units[]` не повторяются, — а
/// предикат кандидата остаётся общим с миром: свой игрок, тот же класс,
/// существует, НЕ охраняет, `TObj.squad < 0`
/// ([`sim::squad::find_units_and_fill_list`], `unit.script:6221`, `:6233`).
///
/// `needcount` у оригинала здесь НОЛЬ, то есть обрыва набора нет и
/// `Result := list.GetCount` (`unit.script:6274-6275`); у нашей функции ноль
/// значит «ничего не искать», поэтому потолком служит длина вектора юнитов —
/// больше кандидатов не бывает физически.
pub fn units_nearby(w: &sim::World, at: V2, owner: u8, class: u16) -> u32 {
    sim::squad::find_units_and_fill_list(
        w,
        at,
        sim::squad::FILL_RADIUS_TILES,
        owner,
        class,
        w.units.len(),
        false,
    )
    .len() as u32
}

/// Типы рядовых записи офицера — `gCountry[cid].officers[ind].units[j]`,
/// по которым полоса состава раскладывает клетки (`showunitcontrol.inc:1630`,
/// `:1632`).
///
/// В строке таблицы [`data::formation::OFFICERS`] лежит перечисление ВСЕХ
/// наций сразу (у пехотного офицера четырнадцать имён), а `gCountry` набирает
/// массив на 12 мест ТОЛЬКО из тех, кто есть в ростере нации:
/// `if (_country_IsCountryMember(cid, u0)) then units[i] := u0; i := i+1`
/// (`country.script:2384-2402`, `_country_IsCountryMember` — `:341-358`).
/// Отсюда и порядок клеток: `enum` полосы (`showunitcontrol.inc:1698`) идёт по
/// уцелевшим `j` подряд.
pub fn officer_unit_types(
    entry: &'static sim::formation::OfficerFormations,
    nation: &sim::nation::Nation,
) -> Vec<&'static str> {
    entry
        .units
        .iter()
        .copied()
        .filter(|sid| nation.is_member(sid))
        .take(data::formation::MAX_UNITS_PER_OFFICER)
        .collect()
}

/// `count[k] = gFormation[masks[k]].countunits` — лестница размеров этого
/// типа строя (`showunitcontrol.inc:1437-1449`). Индекс 0 — наименьшая маска
/// (`country.script:2404-2406`).
pub fn mask_sizes(
    entry: &'static sim::formation::OfficerFormations,
    kind: sim::FormationKind,
) -> Vec<u32> {
    entry.masks[kind.slot()]
        .iter()
        .filter_map(|sid| data::formation::index_of(sid))
        .map(|ind| sim::formation::CATALOG[ind as usize].count_units())
        .collect()
}

/// `formmaskind` — индекс ПОСЛЕДНЕЙ маски, на которую набрано
/// (`showunitcontrol.inc:1655-1662`: цикл по `k` идёт без `break`, поэтому
/// побеждает последняя подходящая). `None` — оригинальное `-1`: не набрано
/// даже на самую маленькую.
///
/// Порог — сырое число найденных рядовых: командиров оригинал в него не
/// вносит и из него не вычитает. У пехоты офицер и барабанщик другого класса
/// и в `arrOfficerUnitsCount[j]` не попадают вовсе, а в отряд дописываются
/// СВЕРХ штата (`unit.script:6305-6308`); у конницы и артиллерии «офицер» сам
/// стои́т в строю и считается наравне со всеми. Прежняя поправка на пару
/// командиров (`sim::formation::roster_size`) жила в модели «состав из
/// выделения» и с набором радиусом не нужна.
pub fn mask_index(
    entry: &'static sim::formation::OfficerFormations,
    kind: sim::FormationKind,
    count: u32,
) -> Option<usize> {
    mask_sizes(entry, kind)
        .iter()
        .enumerate()
        .filter(|(_, units)| **units > 0 && count >= **units)
        .map(|(k, _)| k)
        .next_back()
}

/// `formmaskindmax` — потолок счётчика «уменьшить строй»
/// (`showunitcontrol.inc:1663-1664`, `:1701`).
///
/// Максимум берётся по ТИПАМ РЯДОВЫХ `j` одного типа строя `i`, а не по всем
/// трём: переменная объявлена ВНУТРИ цикла по `i` (`:1629`), и в глобал
/// уезжает значение последнего созданного ряда — `i = 2` у пехоты и конницы,
/// `i = 0` у артиллерии, у которой остальных рядов нет вовсе (`:1600`).
/// Начальное значение паскалевской `var` — ноль, поэтому пола ниже нуля здесь
/// нет (`:1663` сравнивает с ним же).
pub fn mask_index_max(
    entry: &'static sim::formation::OfficerFormations,
    kind: sim::FormationKind,
    counts: &[u32],
) -> usize {
    counts
        .iter()
        .filter_map(|c| mask_index(entry, kind, *c))
        .max()
        .unwrap_or(0)
}

/// `formmaskshowind` и `scount` клетки полосы (`showunitcontrol.inc:1665-1669`,
/// `:1694-1696`).
///
/// Счётчик вычитается из индекса, пол — НОЛЬ, а не «нет маски»: `if
/// (formmaskshowind<0) and (formmaskind>=0) then formmaskshowind := 0`
/// (`:1668-1669`). То есть уменьшать до бесконечности нельзя — упрёшься в
/// самую маленькую маску. `None` — `binsufficient` (`:1670`): клетка блеклая,
/// не нажимается и без числа.
pub fn shown_mask(
    entry: &'static sim::formation::OfficerFormations,
    kind: sim::FormationKind,
    count: u32,
    decrease: usize,
) -> Option<(usize, u32)> {
    let ind = mask_index(entry, kind, count)?.saturating_sub(decrease);
    mask_sizes(entry, kind).get(ind).map(|units| (ind, *units))
}

/// Команда сборки — клик по клетке полосы состава
/// (`eventunitcontrol.inc:391-418`).
///
/// Тег клетки — `'<unitsid>|<maskSID>'` (`showunitcontrol.inc:1682-1685`), и
/// он единственный источник обоих чисел: тип рядового и КОНКРЕТНАЯ маска, уже
/// сдвинутая счётчиком размера. Ядру достаётся ровно это
/// ([`Command::AssembleSquad`]), состав оно набирает само.
///
/// `None` — на маску не набрано (`binsufficient`, клетка выключена
/// `:1687-1688`) или класса рядового нет в сборке ядра.
pub fn assemble_command(
    panel: &OfficerPanel,
    kind: sim::FormationKind,
    sid: &str,
    decrease: usize,
) -> Option<Command> {
    let j = panel.types.iter().position(|s| *s == sid)?;
    let soldier = (*panel.classes.get(j)?)?;
    let (ind, _) = shown_mask(panel.entry, kind, *panel.counts.get(j)?, decrease)?;
    let mask = panel.entry.masks[kind.slot()].get(ind)?;
    let formation = data::formation::index_of(mask)?;
    Some(Command::AssembleSquad {
        officer: panel.officer,
        soldier,
        formation,
    })
}

/// Шаг кнопок «уменьшить/увеличить строй» (`eventunitcontrol.inc:453-466`).
///
/// Дословно, вместе с асимметрией: «уменьшить» (тег 320) ПРИБАВЛЯЕТ единицу и
/// потом зажимает потолком (`:454-456`), «увеличить» (тег 321) сперва зажимает
/// потолком, потом ОТНИМАЕТ единицу и зажимает нулём (`:460-464`). Порядок
/// важен: если счётчик успел стать больше потолка (панель показала другой
/// набор), «увеличить» сначала подтянет его к потолку и лишь затем уменьшит,
/// то есть одно нажатие даст `max - 1`, а не `cur - 1`.
pub fn form_size_step(cur: usize, max: usize, smaller: bool) -> usize {
    if smaller {
        (cur + 1).min(max)
    } else {
        cur.min(max).saturating_sub(1)
    }
}

/// Активна ли кнопка пары (`showunitcontrol.inc:1505`, `:1515`).
///
/// Оригинал гасит ту, которой некуда идти: «уменьшить» при `decrease >= max`
/// или `max = 0`, «увеличить» при `decrease <= 0` или `max = 0`. Гашение — это
/// `UserBlend 0.3`, ПУСТАЯ подсказка и `SetGUIElementEnabled(False)` (`:1507-1509`,
/// `:1517-1519`), то есть кнопка ещё и не нажимается. Состояние по умолчанию
/// (счётчик 0) — «увеличить» притушена с самого появления пары.
pub fn size_button_enabled(decrease: usize, max: usize, smaller: bool) -> bool {
    if max == 0 {
        return false;
    }
    if smaller {
        decrease < max
    } else {
        decrease > 0
    }
}

// ---- кирпич N-C80: пополнение и роспуск отряда -------------------------
//
// Обе ветки оригинала устроены одинаково: гейт видимой кнопки панели, затем
// `_player_GetFirstSelectedSquad`, затем команда и правка ВЫДЕЛЕНИЯ
// (`data/gui/menu.inc/onshortcut.inc:467-477` и `:478-497`). Команду исполняет
// ядро ([`Command::FillSquad`], [`Command::DisbandSquad`], кирпич N-K82), а
// выделение — дело клиента: в ядре его нет и быть не должно.

/// Отряд, на который действуют ПОПОЛНЕНИЕ и РОСПУСК —
/// `_player_GetFirstSelectedSquad` (`data/scripts/lib/player.script:728-738`).
///
/// Оригинал перебирает `gPlayer[plInd].squads` ПО ИНДЕКСУ и берёт первый с
/// `fSelected` (`:732-736`), поэтому «первый выделенный» — это отряд с
/// НАИМЕНЬШИМ номером, а не первый в порядке выделения. Ядро выбирает его
/// ровно так же (`World::first_selected_squad`, `sim/src/world/issue.rs`),
/// и клиент обязан получить тот же номер: по нему собирается выделение после
/// операции.
pub fn first_selected_squad(sel: &[UnitId], units: &[UnitView]) -> Option<u16> {
    sel.iter()
        .filter_map(|id| match units.get(id.index as usize) {
            Some(u) if u.alive && u.id == *id => u.squad,
            _ => None,
        })
        .min()
}

/// Состав отряда во взгляде клиента, по возрастанию слота — те же члены, что
/// у оригинала перебирает `TSquad(pSquad).Get(i)` в обеих ветках. Направление
/// обхода там РАЗНОЕ: список на роспуск собирается вперёд
/// (`for i:=0 to GetCount-1`, `onshortcut.inc:487`), а подсветка после
/// пополнения — назад (`for i:=GetCount-1 downto 0`, `control.script:744`).
/// На результат это не влияет: обе ветки лишь ставят каждому члену флаг
/// `picked`, а порядок флагов не меняет ничего.
pub fn squad_members(units: &[UnitView], squad: u16) -> Vec<UnitId> {
    units
        .iter()
        .filter(|u| u.alive && u.squad == Some(squad))
        .map(|u| u.id)
        .collect()
}

/// Команда «пополнить отряд» — клавиша `F` (`squad|fill`,
/// `data/game/var/hotkeys.cfg:96-99`) и кнопка панели «Пополнить отряд»;
/// ветка — `onshortcut.inc:467-477`.
///
/// Гейтов у ветки два: видимая кнопка `bsquadfill` (`:468`,
/// [`crate::logic::hotkeys::Buttons::squadfill`]) — его спрашивает вызывающий,
/// — и «выделенный отряд есть» (`:471`), он здесь. Отбора юнитов клиент не
/// делает вовсе: команда несёт ВСЁ выделение, а отряд из него выбирает ядро
/// тем же правилом «наименьший слот», что и оригинал.
pub fn fill_command(sel: &[UnitId], units: &[UnitView]) -> Option<Command> {
    first_selected_squad(sel, units).map(|_| Command::FillSquad {
        units: sel.to_vec(),
    })
}

/// Команда смены строя УЖЕ собранному отряду — ветка `psquad <> nil` клавиш
/// J/K/L и тройки кнопок панели (`onshortcut.inc:426-451`, кирпич N-C145):
/// `GetFormationInfo` → `_misc_GetFormationIndexBySID` → перебор ВСЕХ
/// выделенных отрядов (`:443-448`) с `_player_SetSquadFormation(..., True,
/// true)` (`:450`). Ядро повторяет тот же перебор по присланному выделению
/// ([`Command::SetSquadFormation`]); без выделенного отряда — `None`, и
/// клиент остаётся в ветке `psquad = nil` (`:418-425`) — номер строя в
/// `formation_selected`.
pub fn set_formation_command(
    sel: &[UnitId],
    units: &[UnitView],
    kind: sim::FormationKind,
) -> Option<Command> {
    first_selected_squad(sel, units).map(|_| Command::SetSquadFormation {
        units: sel.to_vec(),
        kind,
    })
}

/// Команда «распустить отряд» — кнопка панели «Распустить отряд»
/// (`squad|disband`, `hotkeys.cfg:100-103`: `Key` ПУСТ, но запись живая —
/// `registershortcuts.inc:214-215` регистрирует её как `nohotkey<i>`); ветка —
/// `onshortcut.inc:478-497`.
///
/// Клавиши у действия нет и в оригинале, звать это может только кнопка
/// панели, а её у нас ещё нет (кирпич N-C46). Гейтов «в бою», «на марше», «в
/// строю» у ветки нет; единственное исключение — обучающая миссия
/// `tutcam/tutmis2` (`:479`), которой у нас нет вовсе.
pub fn disband_command(sel: &[UnitId], units: &[UnitView]) -> Option<Command> {
    first_selected_squad(sel, units).map(|_| Command::DisbandSquad {
        units: sel.to_vec(),
    })
}

/// `_misc_AddUnitsToSelection` (`data/scripts/lib/misc.script:6452-6471`) —
/// хвост ветки роспуска (`onshortcut.inc:494`): бывшие члены отряда
/// ДОБАВЛЯЮТСЯ к выделению (`SetGameObjectPickedByHandle(goHnd, True)`,
/// `:6464`), выделение при этом не очищается, поэтому после роспуска те же
/// люди остаются выделенными — но уже поштучно, вне отряда.
pub fn add_units_to_selection(cur: &mut Vec<UnitId>, add: &[UnitId]) {
    for id in add {
        if !cur.contains(id) {
            cur.push(*id);
        }
    }
}

/// Заявка «выделение = состав отряда», ждущая ФАКТА пополнения.
///
/// У оригинала `_control_SelectOnlySquad` идёт СРАЗУ за `_player_FillSquad`
/// (`onshortcut.inc:473-474`): скрипт исполняется целиком в одном кадре, и
/// схлопывание выделения привязано не ко времени, а к тому, что пополнение
/// УЖЕ СОСТОЯЛОСЬ, — поэтому новобранцы оказываются выделенными вместе со
/// старым составом. У нас команда уходит в lockstep и исполняется на
/// несколько тиков позже, так что мгновенное выделение поймало бы только
/// старый состав.
///
/// Заявка держит ту же причинную связь: ждёт РОВНО ТОГО ЖЕ факта — «состав
/// отряда изменился», то есть команда исполнена ядром, — и в этот момент
/// берёт состав заново. Ни таймера, ни окна ожидания у неё нет: срока жизни
/// в оригинале не существует, и выдумывать его нельзя. Уходит заявка только
/// вместе со своим поводом: состав пришёл, игрок сам тронул выделение или
/// отряда не стало.
///
/// «Пополнять было некем» (`addCount = 0`, `player.script:1023`) мир не
/// меняет вовсе, поэтому в мире этот случай неотличим от «команда ещё в
/// пути» — и отличать его не нужно: заявка просто ждёт и НИЧЕГО не делает,
/// пока состав не изменится. Дождаться она может только следующего
/// пополнения этого же отряда (единственный путь, которым состав растёт), а
/// любое касание выделения игроком её снимает.
#[derive(Debug, Clone, PartialEq)]
pub struct FillSelect {
    /// Слот отряда, за составом которого следим.
    pub squad: u16,
    /// Состав отряда, каким его видел клиент в момент команды — СЫРОЙ, до
    /// отсева `OnSelection`: с ним сравнивается состав каждого кадра, и
    /// разница означает «команда дошла».
    pub seen: Vec<UnitId>,
    /// Что заявка положила в выделение (уже после отсева): не совпало с
    /// текущим — значит выделение сменил игрок, и заявке пора уйти.
    pub applied: Vec<UnitId>,
}

/// Шаг заявки [`FillSelect`]: новое выделение (если пора его менять) и заявка
/// на следующий кадр (`None` — заявка отработала).
pub fn fill_select_step(
    req: FillSelect,
    cur: &[UnitId],
    units: &[UnitView],
) -> (Option<Vec<UnitId>>, Option<FillSelect>) {
    // Игрок тронул выделение сам — заявка молча уходит: перебивать живой ввод
    // «догоняющим» кадром нельзя.
    if cur != req.applied {
        return (None, None);
    }
    let members = squad_members(units, req.squad);
    if members.is_empty() {
        return (None, None); // отряд распался (потери, роспуск)
    }
    if members != req.seen {
        // Состав пришёл из ядра — вот тот самый момент, в который оригинал
        // зовёт `_control_SelectOnlySquad` (`onshortcut.inc:474`). Отсев
        // `OnSelection` вешает на список вызывающий, как на всех остальных
        // путях выделения ([`select::filter_selection`]).
        return (Some(members), None);
    }
    (None, Some(req))
}

/// Заявка `_control_SelectOnlySquad` после СБОРКИ отряда
/// (`data/scripts/units/global.inc/writesquadnew.inc:62-63`,
/// `control.script:730-764`) — близнец [`FillSelect`], но повод другой.
///
/// У оригинала выделение меняется в той же процедуре, что создала отряд:
/// `_control_SelectOnlySquad(pSquad)` стои́т сразу за `_player_CreateSquad`
/// (`:59`, `:62`). У нас отряд рождается в ядре на несколько кадров позже
/// клика, и заявка ждёт ровно тот факт, который в оригинале уже случился, —
/// офицер получил номер отряда. Слот отряда в момент клика неизвестен никому
/// (его выдаёт ядро), поэтому заявка держит ОФИЦЕРА.
#[derive(Debug, Clone, PartialEq)]
pub struct AssembleSelect {
    /// Офицер, которому щёлкнули клетку полосы состава (`fofficer`,
    /// `eventunitcontrol.inc:411`).
    pub officer: UnitId,
    /// Каким было выделение в момент команды: не совпало с текущим — значит
    /// выделение сменил игрок, и заявке пора уйти.
    pub applied: Vec<UnitId>,
}

/// Шаг заявки [`AssembleSelect`]: новое выделение (если пора) и заявка на
/// следующий кадр (`None` — заявка отработала или отменилась).
///
/// Отказ сборки молчалив (`unit.script:6291`, `:6313-6314`), поэтому заявка
/// не знает, дойдёт ли отряд вообще: она просто ждёт, пока офицер не окажется
/// в отряде, и уходит, как только игрок тронул выделение сам или офицер погиб.
pub fn assemble_select_step(
    req: AssembleSelect,
    cur: &[UnitId],
    units: &[UnitView],
) -> (Option<Vec<UnitId>>, Option<AssembleSelect>) {
    if cur != req.applied {
        return (None, None); // игрок выделил своё — не спорим
    }
    let Some(u) = units.get(req.officer.index as usize) else {
        return (None, None);
    };
    if !u.alive || u.id != req.officer {
        return (None, None); // офицер погиб между кликом и исполнением
    }
    match u.squad {
        // Отряд пришёл из ядра — вот тот момент, в который оригинал зовёт
        // `_control_SelectOnlySquad`: выделен ТОЛЬКО он (`control.script:735-738`
        // снимает всё прежнее).
        Some(s) => (Some(squad_members(units, s)), None),
        None => (None, Some(req)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uv(index: u32, owner: u8, x: f32, y: f32) -> UnitView {
        UnitView {
            naval: Default::default(),
            facing: (0.0, -1.0),
            id: UnitId {
                index,
                generation: 0,
            },
            alive: true,
            owner,
            class: 0,
            squad: None,
            stand_ground: false,
            search_enemy: true,
            x,
            y,
            radius: 0.2,
            pick_box: crate::logic::pick::HitBox::UNIT,
            hp_frac: 1.0,
            ranged: false,
            cooldown: 0,
            strike_seq: 0,
            attack_state: None,
            clip_ticks: 0,
            clip_after_strike: false,
            prev_weapon_tag: None,
            weapon_ready: false,
            hidden: false,
            birth: false,
            stance: sim::Stance::Normal,
            guarding: false,
            walking: false,
            carry: sim::Carry::NONE,
            weapon_slot: 0,
            work: crate::logic::WorkKind::None,
            work_beat: 0,
            work_face: None,
            idle: false,
        }
    }

    fn id(index: u32) -> UnitId {
        UnitId {
            index,
            generation: 0,
        }
    }

    /// Туман, который ничего не скрывает (`SetFOWEnable(False)`).
    fn open() -> Fow {
        Fow::default()
    }

    #[test]
    fn rmb_on_ground_is_plain_move() {
        let units = [uv(0, 0, 0.0, 0.0), uv(1, 1, 20.0, 20.0)];
        let cmd = rmb_command(
            &[id(0)],
            &units,
            &[],
            0,
            pick::Ray::vertical((5.0, 6.0)),
            false,
            &open(),
        )
        .unwrap();
        match cmd {
            Command::Move {
                units: u,
                goal,
                attack,
                dir,
            } => {
                assert_eq!(dir, V2::ZERO, "протяжки не было — фронт не задан");
                assert_eq!(u, vec![id(0)]);
                assert!(!attack, "по пустой земле — обычный Move");
                assert_eq!(goal, to_v2((5.0, 6.0)));
            }
            other => panic!("ожидался Move, получено {other:?}"),
        }
    }

    #[test]
    fn rmb_on_enemy_is_attack_move() {
        let units = [uv(0, 0, 0.0, 0.0), uv(1, 1, 5.0, 6.0)];
        let cmd = rmb_command(
            &[id(0)],
            &units,
            &[],
            0,
            pick::Ray::vertical((5.1, 6.0)),
            false,
            &open(),
        )
        .unwrap();
        assert!(
            matches!(cmd, Command::Move { attack: true, .. }),
            "ПКМ по врагу — attack-move"
        );
    }

    #[test]
    fn rmb_on_own_unit_is_not_attack() {
        let units = [uv(0, 0, 0.0, 0.0), uv(1, 0, 5.0, 6.0)];
        let cmd = rmb_command(
            &[id(0)],
            &units,
            &[],
            0,
            pick::Ray::vertical((5.0, 6.0)),
            false,
            &open(),
        )
        .unwrap();
        assert!(matches!(cmd, Command::Move { attack: false, .. }));
    }

    #[test]
    fn a_modifier_forces_attack_move() {
        let units = [uv(0, 0, 0.0, 0.0)];
        let cmd = rmb_command(
            &[id(0)],
            &units,
            &[],
            0,
            pick::Ray::vertical((9.0, 9.0)),
            true,
            &open(),
        )
        .unwrap();
        assert!(matches!(cmd, Command::Move { attack: true, .. }));
    }

    #[test]
    fn empty_selection_orders_nothing() {
        let units = [uv(0, 0, 0.0, 0.0)];
        assert!(rmb_command(
            &[],
            &units,
            &[],
            0,
            pick::Ray::vertical((1.0, 1.0)),
            false,
            &open()
        )
        .is_none());
        assert!(stop_command(&[]).is_none());
        assert!(stand_ground_command(&[], &units).is_none());
    }

    fn bv(index: u32, owner: u8, built: bool, cx: f32, cy: f32) -> BuildingView {
        BuildingView {
            inside: Vec::new(),
            absorb_free: false,
            id: sim::BuildingId {
                index,
                generation: 0,
            },
            alive: true,
            owner,
            class: 0,
            x: cx,
            y: cy,
            min_x: cx - 1.0,
            min_y: cy - 1.0,
            max_x: cx + 1.0,
            max_y: cy + 1.0,
            hp: 10,
            maxhp: 1000,
            built,
            progress: 0.1,
            variation: 0,
            rally: (cx, cy),
            rally_set: false,
            can_rally: false,
            is_wall: false,
            gate_pick_box: None,
            pick_box: None,
        }
    }

    /// Ветка 15 дерева курсора и её ПКМ-близнец (баг владельца 8): ПКМ
    /// крестьянами по своей достроенной шахте с местом — приказ «войти».
    /// Полная шахта и выделение без крестьян в эту ветку не попадают.
    #[test]
    fn rmb_on_own_mine_with_room_sends_peasants_inside() {
        let units = [uv(0, 0, 0.0, 0.0)];
        let peasants = [true];
        let ray = pick::Ray::vertical((10.0, 10.0));
        let go = |b: BuildingView, peas: &[bool]| {
            rmb_world_command(
                &[id(0)],
                &units,
                &[b],
                &[],
                &[],
                0,
                ray,
                false,
                &open(),
                &KillTable::default(),
                peas,
                None,
                None,
            )
        };

        let mut mine = bv(0, 0, true, 10.0, 10.0);
        mine.absorb_free = true;
        let repair = go(mine.clone(), &peasants).unwrap();
        assert!(!matches!(
            go(mine.clone(), &[false]),
            Some(Command::Repair { .. })
        ));
        assert!(matches!(repair, Command::Repair { target, .. } if target == mine.id));
        assert!(matches!(queued(repair), Command::Enqueue {
            order: OrderRequest::Repair { target }, ..
        } if target == mine.id));
        mine.hp = mine.maxhp;
        assert!(
            matches!(go(mine.clone(), &peasants), Some(Command::GoInside { .. })),
            "своя шахта с местом — внутрь"
        );

        let mut full = mine.clone();
        full.absorb_free = false;
        assert!(
            !matches!(go(full, &peasants), Some(Command::GoInside { .. })),
            "мест нет — обычный приказ"
        );

        assert!(
            !matches!(go(mine, &[false]), Some(Command::GoInside { .. })),
            "в шахту пускают только крестьян"
        );
    }

    #[test]
    fn group_click_on_reserved_mine_never_replaces_old_orders_with_a_move() {
        use crate::logic::{view_buildings, view_units};
        use sim::building::{BuildingClass, Footprint, USAGE_MINE};
        use sim::{Map, World};

        let mut classes = sim::scenario::m1_classes();
        classes[0].usage = sim::class::USAGE_PEASANT;
        let mut mine = BuildingClass::simple("eurgol", 2500, Footprint::rect(2, 2));
        mine.usage = USAGE_MINE;
        mine.peasant_absorber = 5;
        mine.clearance = 0;
        let mut w = World::new(1, Map::open(64, 64), classes).with_building_classes(vec![mine]);
        let b = w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
        let group: Vec<_> = (0..20)
            .map(|i| w.spawn(0, 0, Map::tile_center(10 + i, 16)))
            .collect();
        let click = |world: &World| {
            let units = view_units(world);
            let buildings = view_buildings(world);
            let ray = pick::Ray::vertical((10.5, 10.5));
            let cmd = rmb_world_command(
                &group,
                &units,
                &buildings,
                &[],
                &[],
                0,
                ray,
                false,
                &open(),
                &KillTable::default(),
                &[true],
                None,
                Some(b),
            )
            .unwrap();
            assert!(
                matches!(&cmd, Command::GoInside { units, target } if *target == b && units == &group)
            );
            assert!(!spawns_move_arrow(
                &cmd,
                &units,
                &buildings,
                &[],
                ray,
                false,
                &open()
            ));
            cmd
        };
        let mut immediate = w.clone();
        immediate.step(&[click(&w)]);
        assert_eq!(sim::mine::reserved(&immediate, b.index as usize), 5);
        w.step(&[Command::Move {
            units: group.clone(),
            goal: Map::tile_center(48, 48),
            attack: false,
            dir: V2::ZERO,
        }]);
        w.step(&[queued(click(&w))]);
        assert_eq!(sim::mine::reserved(&w, b.index as usize), 5);
        assert!(crate::logic::select::idle_mines(&w, 0).is_empty());
        w.step(&[click(&w)]);
        assert_eq!(sim::mine::reserved(&w, b.index as usize), 5);
        for id in group {
            assert!(matches!(w.unit(id).unwrap().order, sim::Order::Move { .. }));
        }
    }

    /// ПКМ и Shift+ПКМ по чужой шахте. Атака проверяется раньше входа
    /// (onmousedown.inc:694–696), сам вход требует plHnd=myPlHnd (:725).
    #[test]
    fn foreign_mine_rmb_respects_owner_and_attack_priority() {
        let mut units = [uv(0, 0, 0.0, 0.0), uv(1, 0, 1.0, 0.0)];
        units[0].class = 2; // крестьянин
        units[1].class = 1; // может атаковать камень
        let mut mine = bv(0, 1, true, 10.0, 10.0);
        mine.absorb_free = true;
        let click = |sel: &[UnitId], teams: &[u8]| {
            rmb_world_command(
                sel,
                &units,
                std::slice::from_ref(&mine),
                &[],
                teams,
                0,
                pick::Ray::vertical((10.0, 10.0)),
                false,
                &open(),
                &masks(),
                &[false, false, true],
                None,
                Some(mine.id),
            )
            .unwrap()
        };
        let mixed = [id(0), id(1)];
        for cmd in [click(&mixed, &[0, 0]), click(&[id(0)], &[0, 1])] {
            assert!(matches!(cmd, Command::Move { attack: false, .. }));
            assert!(matches!(
                queued(cmd),
                Command::Enqueue {
                    order: OrderRequest::Move { attack: false, .. },
                    ..
                }
            ));
        }
        let cmd = click(&mixed, &[0, 1]);
        let expected = Target::Building(mine.id);
        assert!(matches!(cmd, Command::Attack { target, .. } if target == expected));
        assert!(matches!(
            queued(cmd),
            Command::Enqueue { order: OrderRequest::Attack { target }, .. } if target == expected
        ));
    }

    fn nv(index: u32, kind: u8, x: f32, y: f32) -> NodeView {
        NodeView {
            id: sim::NodeId {
                index,
                generation: 0,
            },
            alive: true,
            kind,
            art: 0,
            x,
            y,
            deposit: (3..=5).contains(&kind),
            raised: true,
            field: None,
            hits: 1,
            stump: false,
            blocked: false,
        }
    }

    /// Тестовая обёртка: команд лобби в этих сценах нет (пустой список —
    /// «всякий чужой враг»). Класс 0 — крестьянин.
    #[allow(clippy::too_many_arguments)]
    fn rmb(
        sel: &[UnitId],
        units: &[UnitView],
        blds: &[BuildingView],
        nodes: &[NodeView],
        side: u8,
        ray: pick::Ray,
        attack_mod: bool,
    ) -> Option<Command> {
        rmb_world_command(
            sel,
            units,
            blds,
            nodes,
            &[],
            side,
            ray,
            attack_mod,
            &open(),
            &KillTable::default(),
            &[true],
            None,
            None,
        )
    }

    fn peasant_gesture(
        buildings: &[BuildingView],
        nodes: &[NodeView],
        at: (f32, f32),
        release: (f32, f32),
        attack: &mut bool,
        shift: bool,
    ) -> Option<Command> {
        let units = [uv(0, 0, 0.0, 0.0)];
        let sel = [id(0)];
        let hover = hover_target(
            nodes,
            buildings,
            None,
            None,
            pick::Ray::vertical(at),
            &open(),
        );
        let radius = begin_peasant_gesture(buildings, hover, 0, attack);
        let stretched = crate::logic::order_feedback::dragged(at, release);
        let cmd = release_brush(&sel, at, *attack, radius, stretched, || {
            rmb(
                &sel,
                &units,
                buildings,
                nodes,
                0,
                pick::Ray::vertical(release),
                false,
            )
        })?;
        Some(if shift { queued(cmd) } else { cmd })
    }

    #[test]
    fn rmb_radius_depends_on_press_not_release_across_object_edges() {
        let mut mine = bv(0, 0, true, 11.0, 10.0);
        mine.hp = mine.maxhp;
        mine.absorb_free = true;
        let mines = [mine];
        let outside = (9.99, 10.0);
        let inside = (10.01, 10.0);
        let tree = nv(0, 1, 10.0, 10.0);
        let edge = tree.x + node_pick_radius(&tree);
        for shift in [false, true] {
            let mut attack = false;
            let cmd = peasant_gesture(&mines, &[], outside, inside, &mut attack, shift).unwrap();
            let goal = match (shift, cmd) {
                (
                    false,
                    Command::Move {
                        goal,
                        attack: false,
                        ..
                    },
                )
                | (
                    true,
                    Command::Enqueue {
                        order:
                            OrderRequest::Move {
                                goal,
                                attack: false,
                                ..
                            },
                        ..
                    },
                ) => goal,
                other => panic!("пустое нажатие должно дать ход: {other:?}"),
            };
            assert_eq!(goal, to_v2(outside));
            assert!(peasant_gesture(&mines, &[], inside, outside, &mut attack, shift).is_none());
            attack = true;
            assert!(peasant_gesture(
                &[],
                &[tree],
                (edge - 0.01, 10.0),
                (edge + 0.01, 10.0),
                &mut attack,
                shift
            )
            .is_none());
            assert!(!attack);
        }
    }

    #[test]
    fn rmb_on_available_mine_clears_attack_before_release_even_with_shift() {
        let mut mine = bv(0, 0, true, 11.0, 10.0);
        mine.absorb_free = true;
        let at = (11.0, 10.0);
        for shift in [false, true] {
            for action in [
                PeasantAction::Build,
                PeasantAction::Repair,
                PeasantAction::GoInside,
            ] {
                mine.built = action != PeasantAction::Build;
                mine.hp = if action == PeasantAction::GoInside {
                    mine.maxhp
                } else {
                    10
                };
                let mut attack = true;
                let cmd =
                    peasant_gesture(std::slice::from_ref(&mine), &[], at, at, &mut attack, shift)
                        .unwrap();
                assert!(!attack);
                let units = vec![id(0)];
                let target = mine.id;
                let expected = match action {
                    PeasantAction::Build => Command::Build { units, target },
                    PeasantAction::Repair => Command::Repair { units, target },
                    PeasantAction::GoInside => Command::GoInside { units, target },
                };
                assert_eq!(cmd, if shift { queued(expected) } else { expected });
            }
        }
        let mut attack = true;
        let drag = peasant_gesture(
            std::slice::from_ref(&mine),
            &[],
            at,
            (11.2, 10.0),
            &mut attack,
            false,
        );
        assert!(!attack);
        assert!(
            matches!(drag, Some(Command::Move { goal, attack: false, .. }) if goal == to_v2(at))
        );
        mine.absorb_free = false;
        attack = true;
        let full = peasant_gesture(&[mine], &[], at, at, &mut attack, false);
        assert!(attack);
        assert!(matches!(full, Some(Command::Move { attack: true, .. })));
    }

    /// БАГ ВЛАДЕЛЬЦА 1, сторона ПРИКАЗА: ресурс, накрытый зданием, не цель
    /// ПКМ — гейт `GetMapCollisionTag(res.x, res.z, True) = 0`
    /// (`onmousedown.inc:703`) стоит и здесь, слово в слово как у курсора.
    #[test]
    fn a_blocked_resource_is_not_a_gather_order() {
        let units = [uv(0, 0, 0.0, 0.0)];
        let mut wood = nv(0, 1, 10.0, 10.0);
        let ray = pick::Ray::vertical((10.0, 10.0));
        assert!(
            matches!(
                rmb(&[id(0)], &units, &[], &[wood], 0, ray, false),
                Some(Command::Gather { .. })
            ),
            "лес без здания рубится"
        );
        wood.blocked = true;
        assert!(
            matches!(
                rmb(&[id(0)], &units, &[], &[wood], 0, ray, false),
                Some(Command::Move { .. })
            ),
            "лес под зданием — не цель рубки, приказ идёт на землю"
        );
    }

    /// Та же пара «курсор и приказ», вторая половина: луч взял ЗДАНИЕ, значит
    /// объект под курсором один и это здание — дерево за ним ПКМ не видит.
    #[test]
    fn a_building_under_the_ray_beats_the_forest_behind_it() {
        let units = [uv(0, 0, 0.0, 0.0)];
        let peasants = [true];
        let wood = nv(0, 1, 13.0, 13.0);
        let site = bv(0, 0, false, 10.0, 10.0);
        let site_id = site.id;
        let blds = [site];
        // Точка на земле уехала за здание — ровно туда, где стои́т дерево.
        let ray = pick::Ray::vertical((13.0, 13.0));
        let go = |mesh_b: Option<sim::BuildingId>| {
            rmb_world_command(
                &[id(0)],
                &units,
                &blds,
                &[wood],
                &[],
                0,
                ray,
                false,
                &open(),
                &KillTable::default(),
                &peasants,
                None,
                mesh_b,
            )
        };
        assert!(
            matches!(go(None), Some(Command::Gather { .. })),
            "луч ни во что не попал — работает запасной круг по земле"
        );
        assert!(
            matches!(go(Some(site_id)), Some(Command::Build { .. })),
            "луч взял свой недострой — приказ строить, а не рубить лес за ним"
        );
    }

    /// Маски «пехота против пушки» — НАСТОЯЩИЕ числа оригинала:
    ///
    /// * класс 0 — пикинёр: материал `body`, `cankill = {body, woodwall}`
    ///   (`SetObjBaseMaterialCanKill(objprop, body, body, woodwall, 0, 0, 0)`,
    ///   unit.script:635) ⇒ маска `2 | 64 = 66`;
    /// * класс 1 — орудие: материал `iron`, `cankill = {body, wood, woodwall,
    ///   iron, building}` (`unit.script:1716`);
    /// * класс 2 — крестьянин: те же `body` / `{body, woodwall}`
    ///   (`unit.script:1195`) — его убить МОЖНО, потому и ПКМ по нему даёт
    ///   атаку, а не подход к захвату.
    ///
    /// Развилка теста держится на `66 and 32 = 0`: `iron` орудия не входит ни
    /// в один `cankill` пехоты.
    fn masks() -> KillTable {
        use sim::class::{
            mmask, MATERIAL_BODY, MATERIAL_BUILDING, MATERIAL_IRON, MATERIAL_WOOD,
            MATERIAL_WOODWALL,
        };
        let foot = mmask(MATERIAL_BODY) | mmask(MATERIAL_WOODWALL); // 66
        let gun = mmask(MATERIAL_BODY)
            | mmask(MATERIAL_WOOD)
            | mmask(MATERIAL_WOODWALL)
            | mmask(MATERIAL_IRON)
            | mmask(MATERIAL_BUILDING);
        assert_eq!(foot, 66, "маска пехоты из unit.script:635");
        KillTable {
            units: vec![
                crate::logic::KillMasks {
                    priest: false,
                    kill: foot,
                    mmask: mmask(MATERIAL_BODY),
                },
                crate::logic::KillMasks {
                    priest: false,
                    kill: gun,
                    mmask: mmask(MATERIAL_IRON),
                },
                crate::logic::KillMasks {
                    priest: false,
                    kill: foot,
                    mmask: mmask(MATERIAL_BODY),
                },
            ],
            // Здание — камень (`building`), пехотным `cankill` не берётся.
            buildings: vec![mmask(MATERIAL_BUILDING)],
        }
    }

    #[test]
    fn attack_input_ranks_by_xy_and_preserves_ties_and_los() {
        struct Fog(bool);
        impl PickVisibility for Fog {
            fn los(&self, x: f32, _: f32) -> bool {
                !self.0 || x < 10.15
            }
            fn shows(&self, _: u8, _: f32, _: f32) -> bool {
                true
            }
        }
        let mut units = [
            uv(0, 0, 1., 1.),
            uv(1, 0, 10.05, 10.8),
            uv(2, 1, 10.2, 10.1),
        ];
        units[1].pick_box.max.2 = 1.;
        units[1].pick_box.min.2 = -1.;
        let ray = pick::Ray::vertical((10., 10.));
        let kill = masks();
        let select = [id(0)];
        let choose = |units: &[UnitView], fog: &Fog| {
            let mut best = WorldPick::new(
                &select,
                units,
                &[],
                &[],
                &[0, 1],
                0,
                ray,
                fog,
                &kill,
                &[],
                &[],
                &[],
            );
            best.units(|_, _| 0.);
            best.finish().attack()
        };
        assert_eq!(choose(&units, &Fog(false)), Some(Target::Unit(id(2))));
        assert_eq!(choose(&units, &Fog(true)), None);
        units[2].class = 1;
        assert_eq!(choose(&units, &Fog(false)), None);
        units[1].owner = 1;
        units[2].class = 0;
        assert_eq!(choose(&units, &Fog(false)), Some(Target::Unit(id(1))));
        units[2].x = units[1].x;
        assert_eq!(choose(&units, &Fog(false)), Some(Target::Unit(id(1))));
    }

    /// ПКМ по СВОЕМУ недострою — присоединиться к стройке.
    #[test]
    fn rmb_on_own_foundation_is_build() {
        let units = [uv(0, 0, 0.0, 0.0)];
        let blds = [bv(0, 0, false, 10.0, 10.0)];
        let cmd = rmb(
            &[id(0)],
            &units,
            &blds,
            &[],
            0,
            pick::Ray::vertical((10.5, 10.5)),
            false,
        )
        .unwrap();
        match cmd {
            Command::Build { units: u, target } => {
                assert_eq!(u, vec![id(0)]);
                assert_eq!(target.index, 0);
            }
            other => panic!("ожидался Build, получено {other:?}"),
        }
        // Достроенное своё здание приказом на стройку не становится.
        let mut done = [bv(0, 0, true, 10.0, 10.0)];
        done[0].hp = done[0].maxhp;
        assert!(matches!(
            rmb(
                &[id(0)],
                &units,
                &done,
                &[],
                0,
                pick::Ray::vertical((10.5, 10.5)),
                false
            ),
            Some(Command::Move { .. })
        ));
        // Чужой недострой — не Build, а приказ АТАКИ по зданию (Я4).
        let enemy = [bv(0, 1, false, 10.0, 10.0)];
        assert!(matches!(
            rmb(
                &[id(0)],
                &units,
                &enemy,
                &[],
                0,
                pick::Ray::vertical((10.5, 10.5)),
                false
            ),
            Some(Command::Attack {
                target: Target::Building(_),
                ..
            })
        ));
    }

    /// ПКМ по дереву — добыча; по залежи золота — обычный Move (её берёт шахта).
    #[test]
    fn rmb_on_resource_is_gather() {
        let units = [uv(0, 0, 0.0, 0.0)];
        let nodes = [nv(0, 1, 20.0, 20.0), nv(1, 3, 30.0, 30.0)];
        let cmd = rmb(
            &[id(0)],
            &units,
            &[],
            &nodes,
            0,
            pick::Ray::vertical((20.2, 20.1)),
            false,
        )
        .unwrap();
        match cmd {
            Command::Gather { units: u, node } => {
                assert_eq!(u, vec![id(0)]);
                assert_eq!(node.index, 0);
            }
            other => panic!("ожидался Gather, получено {other:?}"),
        }
        assert!(
            matches!(
                rmb(
                    &[id(0)],
                    &units,
                    &[],
                    &nodes,
                    0,
                    pick::Ray::vertical((30.0, 30.0)),
                    false
                ),
                Some(Command::Move { .. })
            ),
            "залежь крестьянами не добывается"
        );
        // Доступное дерево гасит A на нажатии (onmousedown.inc:503–513).
        let mut attack = true;
        assert!(matches!(
            peasant_gesture(
                &[],
                &nodes,
                (20.0, 20.0),
                (20.0, 20.0),
                &mut attack,
                false,
            ),
            Some(Command::Gather { node, .. }) if node == nodes[0].id
        ));
        assert!(!attack);
    }

    /// РАСТУЩЕЕ поле: ни курсора жатвы, ни приказа.
    ///
    /// Отступление от оригинала по решению владельца 2026-08-28
    /// (`improvements.ron`, `scythe-only-over-ripe-field`): по букве скрипта
    /// `doupdatecursor.inc:78-85` `brised` не спрашивается и коса висит уже
    /// над всходами, но приказ по ним не выдаётся (`onmousedown.inc:706`) —
    /// курсор обещал бы то, чего не будет.
    #[test]
    fn growing_field_answers_the_cursor_but_not_the_order() {
        let mut field = nv(2, 0, 20.0, 20.0); // вид «еда»
        field.raised = false;
        let nodes = [field];
        let open = open();
        assert_eq!(
            node_under_cursor(&nodes, (20.1, 20.0), &open),
            None,
            "над всходами курсор жатвы не показывается"
        );
        assert_eq!(
            node_under(&nodes, (20.1, 20.0), &open),
            None,
            "приказ по незрелой клетке не выдаётся"
        );
        // Созрело — оба пути согласны.
        let ripe = [nv(2, 0, 20.0, 20.0)];
        assert!(node_under(&ripe, (20.1, 20.0), &open).is_some());
        assert!(node_under_cursor(&ripe, (20.1, 20.0), &open).is_some());
        // Залежь не берёт ни один из путей: она не крестьянская.
        let mine = [nv(5, 3, 20.0, 20.0)];
        assert!(node_under(&mine, (20.0, 20.0), &open).is_none());
        assert!(node_under_cursor(&mine, (20.0, 20.0), &open).is_none());
        // ПКМ по растущему полю — обычный Move, а не Gather.
        let units = [uv(0, 0, 0.0, 0.0)];
        assert!(matches!(
            rmb(
                &[id(0)],
                &units,
                &[],
                &nodes,
                0,
                pick::Ray::vertical((20.1, 20.0)),
                false
            ),
            Some(Command::Move { .. })
        ));
    }

    #[test]
    fn fog_hidden_objects_do_not_mask_visible_ground_pick() {
        let mut fow = Fow::new(64.0, 64.0);
        fow.recompute([crate::logic::fow::Source {
            x: 10.0,
            y: 10.0,
            dov: 1,
        }]);
        let at = (12.02, 10.0);
        let nodes = [nv(0, 1, 11.9, 10.0), nv(1, 1, 12.05, 10.0)];
        let buildings = [bv(0, 1, true, 12.05, 10.0), bv(1, 1, true, 11.9, 10.0)];
        assert!(fow.is_visible(nodes[0].x, nodes[0].y));
        assert!(!fow.is_visible(nodes[1].x, nodes[1].y));
        for views in [&nodes[..1], &nodes[..]] {
            assert_eq!(node_under(views, at, &fow), Some(nodes[0].id));
            assert_eq!(node_under_cursor(views, at, &fow), Some(nodes[0].id));
        }
        for views in [&buildings[1..], &buildings[..]] {
            assert_eq!(
                building_under(views, at, &fow).map(|b| b.id),
                Some(buildings[1].id)
            );
        }
        fow.set_enabled(false);
        assert_eq!(node_under(&nodes, at, &fow), Some(nodes[1].id));
        assert_eq!(
            building_under(&buildings, at, &fow).map(|b| b.id),
            Some(buildings[0].id)
        );
    }

    #[test]
    fn fog_visible_own_and_allied_objects_keep_their_rank_outside_los() {
        struct TeamFog(Fow);
        impl PickVisibility for TeamFog {
            fn los(&self, x: f32, y: f32) -> bool {
                self.0.is_visible(x, y)
            }
            fn shows(&self, owner: u8, x: f32, y: f32) -> bool {
                owner == 0 || owner == 2 || self.los(x, y)
            }
        }
        let mut fow = TeamFog(Fow::new(64.0, 64.0));
        fow.0.recompute([crate::logic::fow::Source {
            x: 10.0,
            y: 10.0,
            dov: 1,
        }]);
        let at = (12.02, 10.0);
        let ray = pick::Ray::vertical(at);
        let teams = [1, 2, 1];
        let mut units = [uv(0, 1, 11.9, 10.0), uv(1, 0, 12.05, 10.0)];
        // Орудие вне маски пехоты. Видимый свой юнит выигрывает до
        // проверки LOS, поэтому цель обнуляется без поиска второго.
        units[0].class = 1;
        let mut buildings = [bv(0, 0, true, 12.05, 10.0), bv(1, 1, true, 11.9, 10.0)];
        assert_eq!(
            attack_target(&units[..1], &[], &teams, 0, ray, &fow),
            Some(Target::Unit(id(0)))
        );
        for owner in [0, 2] {
            units[1].owner = owner;
            buildings[0].owner = owner;
            assert_eq!(
                select::ranked_unit(&units, ray, &fow).map(|u| u.id),
                Some(id(1))
            );
            assert_eq!(select::click_pick_any(&units, ray, &fow), None);
            assert_eq!(attack_target(&units, &[], &teams, 0, ray, &fow), None);
            assert_eq!(
                attack_target(&units, &buildings[1..], &teams, 0, ray, &fow),
                Some(Target::Building(buildings[1].id))
            );
            assert_eq!(building_under(&buildings, at, &fow).map(|b| b.id), None);
            assert_eq!(attack_target(&[], &buildings, &teams, 0, ray, &fow), None);
            assert!(matches!(
                rmb_world_command(
                    &[id(1)],
                    &units,
                    &[],
                    &[],
                    &teams,
                    0,
                    ray,
                    false,
                    &fow,
                    &masks(),
                    &[],
                    None,
                    None
                ),
                Some(Command::Move { attack: false, .. })
            ));
        }
        let nodes = [nv(0, 1, 11.9, 10.0), nv(1, 1, 12.05, 10.0)];
        assert_eq!(node_under(&nodes, at, &fow), Some(nodes[0].id));
        assert_eq!(node_under(&nodes[1..], at, &fow), None);
    }

    /// Созревшая клетка поля с состоянием — то, что реально приезжает из ядра
    /// ([`crate::logic::view_nodes`]): у клетки всегда есть `field`.
    fn ripe_cell(index: u32, x: f32, y: f32) -> NodeView {
        let mut n = nv(index, sim::economy::RES_FOOD, x, y);
        n.field = Some(sim::field::Field {
            state: sim::field::FieldState::Ripe,
            timer: 0,
            transform: 1,
            stage: 0,
        });
        n
    }

    /// ПОЛЕ ЛОВИТ КЛИК ВЕЗДЕ, а не только у центров клеток.
    ///
    /// Клетки стоят решёткой с шагом `size = 1.6981` (`unit.script:6477`), а
    /// рисуются шире неё (патч 2.11 тайла, вспаханная декаль 2.812), поэтому
    /// поле выглядит сплошным ковром. С общим радиусом пика 0.6 тайла ПКМ
    /// отвечал лишь на ~39 % его площади: клик между клетками уходил в «идти
    /// на землю», и поле казалось неработающим.
    #[test]
    fn every_point_of_a_field_answers_the_order() {
        let step = sim::field::cell_step().to_num::<f32>();
        // Четыре соседние клетки одной ячейки решётки.
        let nodes = [
            ripe_cell(0, 20.0, 20.0),
            ripe_cell(1, 20.0 + step, 20.0),
            ripe_cell(2, 20.0, 20.0 + step),
            ripe_cell(3, 20.0 + step, 20.0 + step),
        ];
        let open = open();
        // Самая дальняя от всех центров точка ячейки — её середина.
        let mid = (20.0 + step / 2.0, 20.0 + step / 2.0);
        assert!(
            node_under(&nodes, mid, &open).is_some(),
            "середина ячейки решётки обязана попадать по полю"
        );
        // И середина ребра, и любая точка вдоль него.
        for k in 0..=10 {
            let t = step * k as f32 / 10.0;
            assert!(
                node_under(&nodes, (20.0 + t, 20.0), &open).is_some(),
                "точка {t} вдоль ребра решётки"
            );
        }
        // Берётся БЛИЖАЙШАЯ клетка, а не первая попавшаяся.
        assert_eq!(
            node_under(&nodes, (20.0 + step - 0.2, 20.0), &open).map(|n| n.index),
            Some(1)
        );
        // За краем поля пик не тянется: полтора шага от единственной клетки.
        let lone = [ripe_cell(0, 20.0, 20.0)];
        assert!(node_under(&lone, (20.0 + step * 1.5, 20.0), &open).is_none());
        // Дерево осталось со своим тесным радиусом: 0.9 тайла — уже мимо.
        let tree = [nv(7, sim::economy::RES_WOOD, 20.0, 20.0)];
        assert!(node_under(&tree, (20.9, 20.0), &open).is_none());
        assert!(node_under(&tree, (20.5, 20.0), &open).is_some());
    }

    #[test]
    fn attack_input_requires_a_non_priest_or_squad_representative() {
        let mut kill = masks();
        kill.units[0].priest = true;
        let mut units = [uv(0, 0, 0., 0.), uv(1, 1, 2., 0.)];
        let target = Target::Unit(id(1));
        assert!(!selection_can_attack(&[id(0)], &units, &[], target, &kill));
        units[0].squad = Some(0);
        let squad = crate::logic::SquadView {
            alive: true,
            owner: 0,
            formation: 0,
            dir: (0., 1.),
            grid: vec![Some(id(0))],
            officer: None,
            drummer: None,
            need_rebuild: false,
            representative: Some(id(0)),
        };
        assert!(selection_can_attack_with_squads(
            &[id(0)],
            &units,
            &[],
            target,
            &kill,
            &[squad]
        ));
    }

    /// ПКМ по вражескому ЮНИТУ и по вражескому ЗДАНИЮ — приказ атаки по цели
    /// (Я4, lock-target), а не attack-move в точку клика.
    #[test]
    fn rmb_on_enemy_is_attack_order() {
        let units = [uv(0, 0, 0.0, 0.0), uv(1, 1, 20.0, 20.0)];
        let blds = [bv(0, 1, true, 40.0, 40.0)];
        match rmb(
            &[id(0)],
            &units,
            &blds,
            &[],
            0,
            pick::Ray::vertical((20.1, 20.0)),
            false,
        ) {
            Some(Command::Attack { units: u, target }) => {
                assert_eq!(u, vec![id(0)]);
                assert_eq!(target, Target::Unit(id(1)));
            }
            other => panic!("ожидался Attack по юниту, получено {other:?}"),
        }
        match rmb(
            &[id(0)],
            &units,
            &blds,
            &[],
            0,
            pick::Ray::vertical((40.5, 40.5)),
            false,
        ) {
            Some(Command::Attack {
                target: Target::Building(b),
                ..
            }) => assert_eq!(b.index, 0),
            other => panic!("ожидался Attack по зданию, получено {other:?}"),
        }
        // Своё здание и свой юнит приказом атаки не становятся.
        let mut mine = [bv(0, 0, true, 40.0, 40.0)];
        mine[0].hp = mine[0].maxhp;
        assert!(matches!(
            rmb(
                &[id(0)],
                &units,
                &mine,
                &[],
                0,
                pick::Ray::vertical((40.5, 40.5)),
                false
            ),
            Some(Command::Move { attack: false, .. })
        ));
        // Союзник (та же команда лобби) — тоже не цель.
        let teams = [7u8, 7];
        assert!(matches!(
            rmb_world_command(
                &[id(0)],
                &units,
                &blds,
                &[],
                &teams,
                0,
                pick::Ray::vertical((20.1, 20.0)),
                false,
                &open(),
                &KillTable::default(),
                &[],
                None,
                None,
            ),
            Some(Command::Move { attack: false, .. })
        ));
        assert!(hostile(&[], 0, 1), "без таблицы команд чужой — враг");
        assert!(!hostile(&teams, 0, 1));
        assert!(!hostile(&[1, 2], 0, 0), "сам себе не враг");
    }

    /// Кирпич N-C13b: ПКМ по вражеской ПУШКЕ — обычный Move, а не Attack.
    ///
    /// `_unit_SelectedUnitsCanAttack` (unit.script:10137) спрашивает
    /// `_unit_CanKillIncludeAttMask`, а `cankill` пехоты — `{body, woodwall}`,
    /// материал орудия — `iron` (unit.script:635, 1716): ранить нечем, и ветка
    /// атаки (onmousedown.inc:494) не срабатывает, `move` остаётся `true`
    /// (:544). Подойдя, юниты забирают орудие захватом.
    #[test]
    fn rmb_on_enemy_cannon_is_move_not_attack() {
        let mut units = [
            uv(0, 0, 0.0, 0.0),
            uv(1, 1, 20.0, 20.0),
            uv(2, 1, 30.0, 30.0),
        ];
        units[1].class = 1; // вражеское орудие (материал iron)
        units[2].class = 2; // вражеский крестьянин (материал body)
        let kill = masks();
        let rmb_m = |at: (f32, f32)| {
            let ray = pick::Ray::vertical(at);
            rmb_world_command(
                &[id(0)],
                &units,
                &[],
                &[],
                &[],
                0,
                ray,
                false,
                &open(),
                &kill,
                &[],
                None,
                None,
            )
        };
        assert!(
            matches!(
                rmb_m((20.1, 20.0)),
                Some(Command::Move { attack: false, .. })
            ),
            "по пушке — обычный Move: ни ранить, ни attack-move"
        );
        assert!(
            matches!(rmb_m((30.1, 30.0)), Some(Command::Attack { .. })),
            "по крестьянину — Attack: его `body` пикинёром берётся (:1195)"
        );
        // Решает ВЫДЕЛЕНИЕ, а не цель: пикинёр орудие не берёт, а само орудие
        // берёт — в его `cankill` есть `iron` (unit.script:1716).
        assert!(!selection_can_attack(
            &[id(0)],
            &units,
            &[],
            Target::Unit(id(1)),
            &kill
        ));
        assert!(selection_can_attack(
            &[id(1)],
            &units,
            &[],
            Target::Unit(id(1)),
            &kill
        ));
        // Пустая таблица масок читается разрешительно: без данных клиент
        // приказ игрока не гасит.
        assert!(matches!(
            rmb(
                &[id(0)],
                &units,
                &[],
                &[],
                0,
                pick::Ray::vertical((20.1, 20.0)),
                false
            ),
            Some(Command::Attack { .. })
        ));
        // А вот пустое и «протухшее» выделение — это `Result := False`
        // (unit.script:10129): кандидатов нет, атаки нет.
        assert!(!selection_can_attack(
            &[],
            &units,
            &[],
            Target::Unit(id(2)),
            &kill
        ));
        assert!(
            !selection_can_attack(&[id(9)], &units, &[], Target::Unit(id(2)), &kill),
            "слот выделения не резолвится — кандидатом не считается"
        );
    }

    /// Тот же гейт по ЗДАНИЮ: каменный дом пикинёру не по зубам (`cankill` —
    /// `{body, woodwall}`, материал здания — `building`), значит ПКМ по нему —
    /// Move. Достаточно ОДНОГО умеющего в выделении, чтобы приказ атаки
    /// состоялся (`_unit_SelectedUnitsCanAttack` ищет любого, `:10133`) — а
    /// умеет орудие: `building` стои́т в его `cankill` (unit.script:1716).
    #[test]
    fn stone_building_needs_someone_who_can_hurt_it() {
        let mut units = [uv(0, 0, 0.0, 0.0), uv(1, 0, 1.0, 0.0)];
        units[1].class = 1; // своё орудие в выделении
        let blds = [bv(0, 1, true, 40.0, 40.0)];
        let kill = masks();
        let ray = pick::Ray::vertical((40.5, 40.5));
        let rmb_k = |sel: &[UnitId]| {
            rmb_world_command(
                sel,
                &units,
                &blds,
                &[],
                &[],
                0,
                ray,
                false,
                &open(),
                &kill,
                &[],
                None,
                None,
            )
        };
        assert!(
            matches!(rmb_k(&[id(0)]), Some(Command::Move { .. })),
            "камень пехотным `cankill` не берётся"
        );
        assert!(
            matches!(rmb_k(&[id(0), id(1)]), Some(Command::Attack { .. })),
            "хоть один умеющий — приказ атаки есть"
        );
    }

    /// Shift оборачивает полевой приказ в `Enqueue` с тем же содержимым.
    /// Приказы по зданию — в [`shift_queues_the_building_orders_too`].
    #[test]
    fn shift_wraps_order_into_enqueue() {
        let move_cmd = Command::Move {
            units: vec![id(0)],
            goal: to_v2((3.0, 4.0)),
            attack: true,
            dir: V2::ZERO,
        };
        match queued(move_cmd) {
            Command::Enqueue { units, order } => {
                assert_eq!(units, vec![id(0)]);
                assert_eq!(
                    order,
                    OrderRequest::Move {
                        goal: to_v2((3.0, 4.0)),
                        attack: true,
                        dir: V2::ZERO,
                    }
                );
            }
            other => panic!("ожидался Enqueue, получено {other:?}"),
        }
        let target = Target::Unit(id(9));
        assert!(matches!(
            queued(Command::Attack {
                units: vec![id(0)],
                target
            }),
            Command::Enqueue {
                order: OrderRequest::Attack { target: t },
                ..
            } if t == target
        ));
        let node = sim::NodeId {
            index: 2,
            generation: 0,
        };
        assert!(matches!(
            queued(Command::Gather {
                units: vec![id(0)],
                node
            }),
            Command::Enqueue {
                order: OrderRequest::Gather { node: n },
                ..
            } if n == node
        ));
        // Достройка чужого котлована — тоже очередь (onmousedown.inc:730).
        let build = Command::Build {
            units: vec![id(0)],
            target: sim::BuildingId {
                index: 1,
                generation: 0,
            },
        };
        assert!(matches!(
            queued(build),
            Command::Enqueue {
                order: OrderRequest::Build { .. },
                ..
            }
        ));
    }

    /// Shift на приказах ПО ЗДАНИЮ: закладка, достройка, ремонт и вход в
    /// шахту уходят в ХВОСТ очереди (`(not GetGUIShiftStateShift)` в
    /// `onmousedown.inc:253, 730, 737`), а стена и точка сбора — нет.
    #[test]
    fn shift_queues_the_building_orders_too() {
        let bld = sim::BuildingId {
            index: 4,
            generation: 0,
        };
        let peasants = vec![id(0), id(1)];

        // Закладка: строители команды становятся получателями очередного
        // приказа, класс/владелец/точка едут без изменений.
        let construct = Command::Construct {
            owner: 1,
            class: 7,
            pos: to_v2((12.0, 34.0)),
            builders: peasants.clone(),
        };
        match queued(construct) {
            Command::Enqueue { units, order } => {
                assert_eq!(units, peasants);
                assert_eq!(
                    order,
                    OrderRequest::Construct {
                        owner: 1,
                        class: 7,
                        pos: to_v2((12.0, 34.0)),
                    }
                );
            }
            other => panic!("ожидался Enqueue, получено {other:?}"),
        }

        // Ремонт достроенного и вход в шахту — та же обёртка.
        assert!(matches!(
            queued(Command::Repair {
                units: peasants.clone(),
                target: bld,
            }),
            Command::Enqueue {
                order: OrderRequest::Repair { target: t },
                ..
            } if t == bld
        ));
        assert!(matches!(
            queued(Command::GoInside {
                units: peasants.clone(),
                target: bld,
            }),
            Command::Enqueue {
                order: OrderRequest::GoInside { target: t },
                ..
            } if t == bld
        ));

        // Стена: `bClearOrders` жёстко истинен (writewall.inc:133) — Shift
        // ломаную в очередь не кладёт.
        assert!(matches!(
            queued(Command::BuildWall {
                owner: 1,
                class: 3,
                vertices: vec![(1, 1), (5, 1)],
                builders: peasants.clone(),
            }),
            Command::BuildWall { .. }
        ));
        // Точка сбора — свойство здания, а не приказ юнита.
        assert!(matches!(
            queued(rally_command(&[bld], (9.0, 9.0))),
            Command::SetRally { .. }
        ));
    }

    /// Маркер «идти сюда» — только за приказом по ЗЕМЛЕ и только без Shift.
    #[test]
    fn move_arrow_only_for_ground_move_without_shift() {
        let units = [uv(0, 0, 0.0, 0.0), uv(1, 1, 20.0, 20.0)];
        let blds = [bv(0, 1, true, 40.0, 40.0)];
        let nodes = [nv(3, 1, 60.0, 60.0)];
        let ground = (5.0, 6.0);

        let cmd = rmb(
            &[id(0)],
            &units,
            &blds,
            &nodes,
            0,
            pick::Ray::vertical(ground),
            false,
        )
        .unwrap();
        assert!(spawns_move_arrow(
            &cmd,
            &units,
            &blds,
            &nodes,
            pick::Ray::vertical(ground),
            false,
            &open()
        ));
        assert!(
            !spawns_move_arrow(
                &cmd,
                &units,
                &blds,
                &nodes,
                pick::Ray::vertical(ground),
                true,
                &open()
            ),
            "Shift-очередь стрелки не даёт"
        );

        // Attack-move по пустой земле (A+ПКМ) — стрелка есть.
        let cmd = rmb(
            &[id(0)],
            &units,
            &blds,
            &nodes,
            0,
            pick::Ray::vertical(ground),
            true,
        )
        .unwrap();
        assert!(spawns_move_arrow(
            &cmd,
            &units,
            &blds,
            &nodes,
            pick::Ray::vertical(ground),
            false,
            &open()
        ));

        // ПКМ по врагу, по дереву, по зданию — стрелки нет.
        for at in [(20.0, 20.0), (60.0, 60.0), (40.5, 40.5)] {
            let cmd = rmb(
                &[id(0)],
                &units,
                &blds,
                &nodes,
                0,
                pick::Ray::vertical(at),
                false,
            )
            .unwrap();
            assert!(
                !spawns_move_arrow(
                    &cmd,
                    &units,
                    &blds,
                    &nodes,
                    pick::Ray::vertical(at),
                    false,
                    &open()
                ),
                "приказ по цели в {at:?} не ставит стрелку"
            );
        }
        // Свой юнит под курсором — тоже цель, а не земля.
        assert!(!spawns_move_arrow(
            &Command::Move {
                units: vec![id(0)],
                goal: to_v2((0.0, 0.0)),
                attack: false,
                dir: V2::ZERO,
            },
            &units,
            &blds,
            &nodes,
            pick::Ray::vertical((0.0, 0.0)),
            false,
            &open()
        ));
    }

    #[test]
    fn rally_is_set_for_building() {
        let cmd = rally_command(
            &[
                sim::BuildingId {
                    index: 7,
                    generation: 1,
                },
                sim::BuildingId {
                    index: 9,
                    generation: 0,
                },
            ],
            (12.0, 34.0),
        );
        match cmd {
            Command::SetRally { buildings, pos } => {
                // Точка сбора уходит ВСЕМ выделенным зданиям, а не первому.
                assert_eq!(
                    buildings.iter().map(|b| b.index).collect::<Vec<_>>(),
                    vec![7, 9]
                );
                assert_eq!(pos, to_v2((12.0, 34.0)));
            }
            other => panic!("ожидался SetRally, получено {other:?}"),
        }
    }

    #[test]
    fn q_e_rotate_selected_squads_only() {
        // Юниты 0-1 — отряд 0 (фронт (0,1)), юнит 2 — свободный.
        let mut units = vec![uv(0, 0, 0.0, 0.0), uv(1, 0, 1.0, 0.0), uv(2, 0, 5.0, 5.0)];
        units[0].squad = Some(0);
        units[1].squad = Some(0);
        let yaws = vec![Some(crate::logic::yaw_from_dir(0.0, 1.0))];
        let sel = vec![id(0), id(1), id(2)];

        // E (по часовой на экране): (0,1) → (−√½, √½).
        let cmds = rotate_commands(&sel, &units, &yaws, true);
        assert_eq!(cmds.len(), 1, "одна команда на отряд, одиночка — мимо");
        let Command::Rotate { units: u, dir } = &cmds[0] else {
            panic!("ожидался Rotate, получено {:?}", cmds[0]);
        };
        assert_eq!(u, &vec![id(0), id(1)], "только члены отряда из выделения");
        let (dx, dy) = (dir.x.to_num::<f32>(), dir.y.to_num::<f32>());
        let h = 0.5f32.sqrt();
        assert!(
            (dx + h).abs() < 1e-3 && (dy - h).abs() < 1e-3,
            "E: по часовой на 45°, получено ({dx}, {dy})"
        );

        // Q (против часовой): (0,1) → (√½, √½).
        let cmds = rotate_commands(&sel, &units, &yaws, false);
        let Command::Rotate { dir, .. } = &cmds[0] else {
            panic!("ожидался Rotate");
        };
        let (dx, dy) = (dir.x.to_num::<f32>(), dir.y.to_num::<f32>());
        assert!(
            (dx - h).abs() < 1e-3 && (dy - h).abs() < 1e-3,
            "Q: против часовой на 45°, получено ({dx}, {dy})"
        );

        // Только одиночки — команд нет; отряд без yaw (мёртвый) — пропуск.
        assert!(rotate_commands(&[id(2)], &units, &yaws, true).is_empty());
        assert!(rotate_commands(&sel, &units, &[None], true).is_empty());
    }

    /// Фронт при Ctrl — ТЕКУЩЕЕ направление отряда, а не вектор на курсор
    /// (`SLogicFrmRotateSetStaticDir`, onmousedown.inc:570).
    #[test]
    fn current_front_is_squad_dir() {
        let mut units = vec![uv(0, 0, 0.0, 0.0), uv(1, 0, 1.0, 0.0), uv(2, 0, 9.0, 9.0)];
        units[0].squad = Some(0);
        units[1].squad = Some(0); // тот же отряд — считается один раз
        let yaws = vec![Some(crate::logic::yaw_from_dir(1.0, 0.0))];
        let (dx, dy) = current_front(&[id(0), id(1)], &units, &yaws).unwrap();
        assert!((dx - 1.0).abs() < 1e-5 && dy.abs() < 1e-5, "({dx}, {dy})");
        // Одиночка вне строя направления не даёт.
        assert_eq!(current_front(&[id(2)], &units, &yaws), None);
        // Два отряда с ортогональными фронтами — усреднение, длина 1.
        units[2].squad = Some(1);
        let yaws = vec![
            Some(crate::logic::yaw_from_dir(1.0, 0.0)),
            Some(crate::logic::yaw_from_dir(0.0, 1.0)),
        ];
        let (dx, dy) = current_front(&[id(0), id(2)], &units, &yaws).unwrap();
        let h = std::f32::consts::FRAC_1_SQRT_2;
        assert!(
            (dx - h).abs() < 1e-4 && (dy - h).abs() < 1e-4,
            "({dx}, {dy})"
        );
    }

    #[test]
    fn rotate_emits_one_command_per_squad() {
        let mut units = vec![uv(0, 0, 0.0, 0.0), uv(1, 0, 9.0, 9.0)];
        units[0].squad = Some(0);
        units[1].squad = Some(1);
        let yaws = vec![
            Some(crate::logic::yaw_from_dir(0.0, 1.0)),
            Some(crate::logic::yaw_from_dir(1.0, 0.0)),
        ];
        let cmds = rotate_commands(&[id(0), id(1)], &units, &yaws, true);
        assert_eq!(cmds.len(), 2, "по команде на каждый отряд выделения");
        for (cmd, want) in cmds.iter().zip([vec![id(0)], vec![id(1)]]) {
            let Command::Rotate { units: u, .. } = cmd else {
                panic!("ожидался Rotate");
            };
            assert_eq!(u, &want);
        }
    }

    // ---- панель офицера: набор РАДИУСОМ (кирпичи N-K88 / N-C48) ----------
    //
    // Клиент больше не собирает состав из выделения: он считает ДВА числа
    // панели — «есть ли барабанщик» (`showunitcontrol.inc:513-518`) и
    // «сколько свободных рядовых каждого типа рядом» (`:1454-1469`), — и
    // отдаёт миру офицера, тип рядового и маску
    // (`eventunitcontrol.inc:391-418`).

    /// Франция: в её ростере есть все классы m1-набора, на которых стоя́т эти
    /// тесты, — `pikeman` (`country.script:2685`), `musketeer` (`:2700`),
    /// `officer` (`:2728`), `drummer` (`:2733`) и `reiter` (`:2773`).
    fn fra() -> (u8, sim::nation::Nation) {
        let cid = sim::nation::cid_by_sid("fra").expect("Франция в списке наций");
        let nation = sim::nation::build(cid);
        (cid, nation)
    }

    /// Мир m1-набора с «офицером» на тайле (40, 40).
    fn officer_world() -> (sim::World, UnitId) {
        let mut w = sim::World::new(2, sim::Map::open(96, 96), sim::scenario::m1_classes());
        let officer = w.spawn(
            0,
            sim::scenario::CLASS_OFFICER,
            sim::Map::tile_center(40, 40),
        );
        (w, officer)
    }

    /// Гейт кнопки строя — БАРАБАНЩИК В РАДИУСЕ 24 тайла вокруг офицера
    /// (`showunitcontrol.inc:513-518`, `gc_gameplay_officersearchradius`,
    /// dmscript.global:205), а не барабанщик в выделении. Спека
    /// `squad-assembly.md` §10 п. 1.
    #[test]
    fn drummer_gate_is_a_radius_not_a_selection() {
        let (cid, nation) = fra();
        let (mut w, officer) = officer_world();
        // Офицер один: запись найдена (`bofficerexists`), барабанщика нет.
        let p = officer_panel(&w, officer, cid, &nation, true).expect("sid офицерский");
        assert_eq!(p.entry.officer, "officer");
        assert_eq!(p.entry.drummer, "drummer");
        assert!(!p.drummer, "барабанщика рядом нет");
        assert!(
            p.types.contains(&"pikeman"),
            "полоса состава французского офицера начинается с пикинёра"
        );

        // Барабанщик в 26 тайлах — дальше радиуса, кнопка так и гаснет.
        let far = w.spawn(
            0,
            sim::scenario::CLASS_DRUMMER,
            sim::Map::tile_center(66, 40),
        );
        assert!(
            !officer_panel(&w, officer, cid, &nation, true)
                .unwrap()
                .drummer
        );

        // Он же в десяти тайлах — гейт открыт.
        w.units[far.index as usize].pos = sim::Map::tile_center(50, 40);
        assert!(
            officer_panel(&w, officer, cid, &nation, true)
                .unwrap()
                .drummer
        );

        // Занятый (в отряде) барабанщик не годится: `TObj.squad < 0`
        // (`unit.script:6233-6234`).
        w.units[far.index as usize].squad = Some(0);
        assert!(
            !officer_panel(&w, officer, cid, &nation, true)
                .unwrap()
                .drummer
        );

        // Чужой барабанщик тоже: поиск идёт по `TObj.pl = plInd` (`:6221`).
        w.units[far.index as usize].squad = None;
        w.units[far.index as usize].owner = 1;
        assert!(
            !officer_panel(&w, officer, cid, &nation, true)
                .unwrap()
                .drummer
        );
    }

    /// `arrOfficerUnitsCount[j]` — свободные рядовые ЭТОГО типа в радиусе 24
    /// (`showunitcontrol.inc:1454-1469`): чужой тип, занятый отрядом,
    /// охраняющий и дальний в счёт не идут.
    #[test]
    fn roster_counts_free_units_of_the_type_within_the_radius() {
        let (cid, nation) = fra();
        let (mut w, officer) = officer_world();
        w.spawn(
            0,
            sim::scenario::CLASS_DRUMMER,
            sim::Map::tile_center(41, 40),
        );
        let mut near = Vec::new();
        for k in 0..16 {
            near.push(w.spawn(
                0,
                sim::scenario::CLASS_PIKEMAN,
                sim::Map::tile_center(38 + k % 4, 38 + k / 4),
            ));
        }
        // Мушкетёр — другой тип: он попадёт в СВОЮ клетку полосы, не в эту.
        w.spawn(
            0,
            sim::scenario::CLASS_MUSKETEER,
            sim::Map::tile_center(42, 40),
        );
        // Пикинёр за радиусом (26 тайлов) — не считается.
        w.spawn(
            0,
            sim::scenario::CLASS_PIKEMAN,
            sim::Map::tile_center(66, 40),
        );
        // Уже в отряде — не кандидат (`:6233-6234`).
        w.units[near[0].index as usize].squad = Some(0);
        // Охраняющий — исключён фильтром `_unit_IsGuard` (`:6221`).
        w.units[near[1].index as usize].stance = sim::Stance::Guard;

        let p = officer_panel(&w, officer, cid, &nation, true).expect("офицер");
        let j = p
            .types
            .iter()
            .position(|s| *s == "pikeman")
            .expect("пикинёр");
        assert_eq!(p.counts[j], 14, "16 рядом минус занятый и охраняющий");
        let m = p
            .types
            .iter()
            .position(|s| *s == "musketeer")
            .expect("мушкетёр");
        assert_eq!(p.counts[m], 1, "второй тип считается отдельно");

        // Без выбранного строя счётчики не считаются вовсе (`:1432`).
        let idle = officer_panel(&w, officer, cid, &nation, false).unwrap();
        assert!(idle.counts.iter().all(|c| *c == 0));
        assert!(idle.drummer, "гейт барабанщика считается всегда (`:513`)");
    }

    /// Лестница масок и порог кнопки: пехоте нужно 15 рядовых, коннице 40
    /// (`country.script:2404-2406`, `2497-2499`). Порог — СЫРОЕ число
    /// найденных: у пехоты офицер с барабанщиком в него не входят и едут
    /// сверх штата (`unit.script:6305-6308`), у конницы «офицер» стои́т в
    /// строю и считается наравне со всеми.
    #[test]
    fn mask_ladder_thresholds_count_the_raw_roster() {
        let line = sim::FormationKind::Line;
        let inf = data::formation::entry("officer", "drummer").expect("пехотный офицер");
        assert_eq!(mask_sizes(inf, line), vec![15, 36, 72, 120, 196, 400]);
        assert_eq!(mask_index(inf, line, 14), None, "меньше 15 — маски нет");
        assert_eq!(mask_index(inf, line, 15), Some(0));
        assert_eq!(mask_index(inf, line, 100), Some(2), "последняя подходящая");

        let cav = data::formation::entry("reiter", "reiter").expect("конная запись");
        assert_eq!(mask_sizes(cav, line), vec![40, 90, 160]);
        assert_eq!(mask_index(cav, line, 39), None);
        assert_eq!(mask_index(cav, line, 40), Some(0), "ровно сорок всадников");

        // Артиллерия: один тип строя, лестница с двойки (`country.script:2564`).
        let art = data::formation::entry("cannon", "cannon").expect("пушечная запись");
        let art_line = mask_sizes(art, line);
        assert_eq!(art_line.first(), Some(&2), "LINE2PUS = две пушки");
        assert!(
            mask_sizes(art, sim::FormationKind::Square).is_empty()
                && mask_sizes(art, sim::FormationKind::Kare).is_empty(),
            "у артиллерии заполнен только formations[0] (`country.script:2258`)"
        );
        assert_eq!(mask_index(art, line, 2), Some(0), "пара пушек — уже отряд");
    }

    /// Конница и артиллерия строятся БЕЗ офицера и барабанщика: у их записей
    /// `officersid = drummersid = units[0]` (`country.script:2492-2493`,
    /// `2259-2260`), поиск себя не исключает — «барабанщиком» находится сам
    /// всадник, и гейт кнопки открыт даже у одиночки.
    #[test]
    fn cavalry_is_its_own_officer_and_drummer() {
        let (cid, nation) = fra();
        let mut w = sim::World::new(2, sim::Map::open(96, 96), sim::scenario::m1_classes());
        let first = w.spawn(
            0,
            sim::scenario::CLASS_REITER,
            sim::Map::tile_center(40, 40),
        );
        let p = officer_panel(&w, first, cid, &nation, true).expect("всадник — сам себе офицер");
        assert_eq!(p.entry.officer, "reiter");
        assert!(p.drummer, "барабанщиком найден он сам (dist = 0)");
        let j = p.types.iter().position(|s| *s == "reiter").expect("рейтар");
        assert_eq!(p.counts[j], 1, "себя же и посчитал");
        assert_eq!(
            mask_index(p.entry, sim::FormationKind::Line, p.counts[j]),
            None,
            "одного всадника мало на PRUS3"
        );

        // Тридцать девять — мало, сороковой открывает кнопку.
        for k in 1..40 {
            w.spawn(
                0,
                sim::scenario::CLASS_REITER,
                sim::Map::tile_center(40 + k % 8, 40 + k / 8),
            );
        }
        let p = officer_panel(&w, first, cid, &nation, true).unwrap();
        let j = p.types.iter().position(|s| *s == "reiter").unwrap();
        assert_eq!(p.counts[j], 40, "«офицер» посчитан наравне со всеми");
        assert_eq!(mask_index(p.entry, sim::FormationKind::Line, 40), Some(0));
    }

    /// Команда сборки — тег клетки `'<unitsid>|<maskSID>'`
    /// (`showunitcontrol.inc:1682-1685`, `eventunitcontrol.inc:393-416`):
    /// офицер панели, класс рядового и КОНКРЕТНАЯ маска, уже сдвинутая
    /// счётчиком размера. Состава в команде нет вовсе.
    #[test]
    fn assemble_command_carries_the_officer_the_type_and_the_mask() {
        let (cid, nation) = fra();
        let (mut w, officer) = officer_world();
        w.spawn(
            0,
            sim::scenario::CLASS_DRUMMER,
            sim::Map::tile_center(41, 40),
        );
        for k in 0..40 {
            w.spawn(
                0,
                sim::scenario::CLASS_PIKEMAN,
                sim::Map::tile_center(36 + k % 8, 36 + k / 8),
            );
        }
        let p = officer_panel(&w, officer, cid, &nation, true).unwrap();
        let line = sim::FormationKind::Line;
        let cmd = assemble_command(&p, line, "pikeman", 0).expect("40 пикинёров — LINE36");
        assert_eq!(
            cmd,
            Command::AssembleSquad {
                officer,
                soldier: sim::scenario::CLASS_PIKEMAN,
                formation: data::formation::index_of("LINE36").unwrap(),
            }
        );
        // Счётчик «сжать» меняет ПРИМЕНЯЕМУЮ маску (`:1665-1667`, `:1684`).
        let smaller = assemble_command(&p, line, "pikeman", 1).unwrap();
        assert_eq!(
            smaller,
            Command::AssembleSquad {
                officer,
                soldier: sim::scenario::CLASS_PIKEMAN,
                formation: data::formation::index_of("LINE15").unwrap(),
            }
        );
        // Пол — нулевая маска, ниже не уедешь (`:1668-1669`).
        assert_eq!(assemble_command(&p, line, "pikeman", 9), Some(smaller));
        // Тип, которого рядом нет: клетка выключена, команды нет
        // (`binsufficient`, `:1670`, `:1687-1688`).
        assert_eq!(assemble_command(&p, line, "musketeer", 0), None);
        // Каре — другая тройка масок, но лестница та же.
        assert!(assemble_command(&p, sim::FormationKind::Kare, "pikeman", 0).is_some());
    }

    /// Ядро понимает нашу команду дословно: тот же мир, та же маска — отряд
    /// ровно на 36 рядовых, офицер и барабанщик сверх штата
    /// (`unit.script:6293`, `6305-6308`). Проводка «клиент → ядро», без
    /// которой числа панели остаются числами.
    #[test]
    fn the_command_builds_the_squad_the_panel_promised() {
        let (cid, nation) = fra();
        let (mut w, officer) = officer_world();
        let drummer = w.spawn(
            0,
            sim::scenario::CLASS_DRUMMER,
            sim::Map::tile_center(41, 40),
        );
        for k in 0..40 {
            w.spawn(
                0,
                sim::scenario::CLASS_PIKEMAN,
                sim::Map::tile_center(36 + k % 8, 36 + k / 8),
            );
        }
        let p = officer_panel(&w, officer, cid, &nation, true).unwrap();
        let cmd = assemble_command(&p, sim::FormationKind::Line, "pikeman", 0).unwrap();
        w.step(&[cmd]);
        assert_eq!(w.squads.len(), 1, "отряд собран");
        assert_eq!(w.squads[0].base_count, 36, "маска LINE36");
        assert_eq!(w.squads[0].officer, Some(officer));
        assert_eq!(w.squads[0].drummer, Some(drummer));
    }

    /// После успеха выделен ТОЛЬКО новый отряд (`_control_SelectOnlySquad`,
    /// `writesquadnew.inc:62-63`, `control.script:735-738`). Отряд рождается
    /// в ядре позже клика, поэтому заявка ждёт факта — офицер получил номер
    /// отряда, — и молча уходит, если игрок тронул выделение сам.
    #[test]
    fn selection_follows_the_new_squad() {
        let mut units = vec![uv(0, 0, 0.0, 0.0), uv(1, 0, 1.0, 0.0), uv(2, 0, 2.0, 0.0)];
        let applied = vec![id(0)];
        let req = AssembleSelect {
            officer: id(0),
            applied: applied.clone(),
        };
        // Команда ещё в пути: выделение не трогаем, заявка живёт.
        let (picked, next) = assemble_select_step(req, &applied, &units);
        assert_eq!(picked, None);
        let req = next.expect("заявка ждёт отряда");
        // Ядро собрало отряд — выделен он целиком, и только он.
        for u in units.iter_mut() {
            u.squad = Some(0);
        }
        let (picked, next) = assemble_select_step(req.clone(), &applied, &units);
        assert_eq!(picked, Some(vec![id(0), id(1), id(2)]));
        assert_eq!(next, None, "заявка отработала");
        // Игрок выделил своё — заявка уходит молча.
        let (picked, next) = assemble_select_step(req, &[id(2)], &units);
        assert_eq!(picked, None);
        assert_eq!(next, None);
        // Офицер погиб между кликом и исполнением — тоже уходит (§8 п. 9).
        let mut dead = units.clone();
        dead[0].alive = false;
        dead[0].squad = None;
        let (picked, next) = assemble_select_step(
            AssembleSelect {
                officer: id(0),
                applied: applied.clone(),
            },
            &applied,
            &dead,
        );
        assert_eq!(picked, None);
        assert_eq!(next, None);
    }

    /// G переключает стойку Guard по большинству: все Normal → Guard, большинство
    /// Guard → Normal, ничья → Normal (снять).
    #[test]
    fn guard_majority_toggle() {
        let mut units = vec![uv(0, 0, 0.0, 0.0), uv(1, 0, 1.0, 0.0), uv(2, 0, 2.0, 0.0)];
        let sel = vec![id(0), id(1), id(2)];
        // Все Normal → включить Guard.
        assert!(matches!(
            guard_command(&sel, &units),
            Some(Command::SetStance {
                stance: sim::Stance::Guard,
                ..
            })
        ));
        // Большинство в Guard → снять в Normal.
        units[0].stance = sim::Stance::Guard;
        units[1].stance = sim::Stance::Guard;
        assert!(matches!(
            guard_command(&sel, &units),
            Some(Command::SetStance {
                stance: sim::Stance::Normal,
                ..
            })
        ));
        // Ничья (1 на 1) → снять.
        units[1].stance = sim::Stance::Normal;
        let tie = vec![id(0), id(1)];
        assert!(matches!(
            guard_command(&tie, &units),
            Some(Command::SetStance {
                stance: sim::Stance::Normal,
                ..
            })
        ));
        // Пустое выделение — команды нет.
        assert!(guard_command(&[], &units).is_none());
    }

    #[test]
    fn stand_ground_majority_toggle() {
        let mut units = vec![uv(0, 0, 0.0, 0.0), uv(1, 0, 1.0, 0.0), uv(2, 0, 2.0, 0.0)];
        let sel = vec![id(0), id(1), id(2)];
        // Все выключены → включить.
        assert!(matches!(
            stand_ground_command(&sel, &units),
            Some(Command::StandGround { on: true, .. })
        ));
        // Большинство включено → выключить.
        units[0].stand_ground = true;
        units[1].stand_ground = true;
        assert!(matches!(
            stand_ground_command(&sel, &units),
            Some(Command::StandGround { on: false, .. })
        ));
        // Ничья (1 на 1) → выключить.
        units[1].stand_ground = false;
        let tie = vec![id(0), id(1)];
        assert!(matches!(
            stand_ground_command(&tie, &units),
            Some(Command::StandGround { on: false, .. })
        ));
    }

    /// Кирпич N-C22 ч. 2: приказ охраны по цели.
    ///
    /// Главное здесь — что получателей считает ЯДРО, а не клиент: тест зовёт
    /// `sim::guard::recipients` на настоящем `World` и требует, чтобы
    /// [`drop_guards`] снял с выделения РОВНО её список. Своей сортировки,
    /// гейтов и лимита у клиента нет вовсе — если они заведутся, этот тест
    /// разойдётся с ядром и упадёт.
    #[test]
    fn guard_recipients_come_from_the_core_and_leave_the_selection() {
        use sim::{Map, World};
        // Мир: цель — юнит стороны 0 в (10,10); четверо охранников на разных
        // дистанциях, порядок в выделении НАРОЧНО не по дистанции.
        let mut w = World::new(5, Map::open(64, 64), sim::scenario::m1_classes());
        w.set_resources(0, [1_000_000; sim::NUM_RESOURCES]);
        let v = |x: i64, y: i64| V2::new(Fx::from_num(x), Fx::from_num(y));
        let target_unit = w.spawn(0, 0, v(10, 10));
        let far = w.spawn(0, 0, v(20, 10));
        let near = w.spawn(0, 0, v(11, 10));
        let mid = w.spawn(0, 0, v(13, 10));
        let sel = vec![far, near, mid];

        let got = sim::guard::recipients(&w, &sel, Target::Unit(target_unit));
        assert_eq!(
            got.len(),
            sim::guard::MAX_GUARDS,
            "лимит двух ближайших — число ядра (gc_MaxGuardOrderCount)"
        );
        assert_eq!(got, vec![near, mid], "и порядок отбора тоже ядра");

        // Приказ уходит ВСЕМУ выделению — отбор делает ядро на исполнении.
        let cmd = guard_target_command(&sel, Target::Unit(target_unit)).expect("выделение есть");
        match &cmd {
            Command::Guard { units, target } => {
                assert_eq!(units, &sel, "в команде всё выделение, а не двое");
                assert_eq!(*target, Target::Unit(target_unit));
            }
            other => panic!("ожидалась Guard, пришло {other:?}"),
        }
        // Shift — в хвост очереди (`bClearOrders := not Shift`, :399).
        match queued(cmd) {
            Command::Enqueue {
                units,
                order: OrderRequest::Guard { target },
            } => {
                assert_eq!(units, sel);
                assert_eq!(target, Target::Unit(target_unit));
            }
            other => panic!("Shift обязан дать Enqueue(Guard), пришло {other:?}"),
        }

        // Снятие выделения — РОВНО по списку ядра.
        let mut current = vec![far, near, mid, target_unit];
        drop_guards(&mut current, &got);
        assert_eq!(
            current,
            vec![far, target_unit],
            "исчезают получившие приказ, остальные остаются"
        );
        // Пустой список ничего не трогает (цель-враг, приказа не было).
        let before = current.clone();
        drop_guards(&mut current, &[]);
        assert_eq!(current, before);
        // Пустое выделение команды не рождает.
        assert!(guard_target_command(&[], Target::Unit(target_unit)).is_none());
    }

    /// Обстрел точки: без Shift — приказ поверх очереди, с Shift — в хвост
    /// (`bClearOrders := not Shift`, onmousedown.inc:417). Точка едет ровно
    /// та, что под курсором; цели в приказе нет (player.script:2471).
    #[test]
    fn attack_point_carries_the_world_point_and_honours_shift() {
        let sel = vec![id(0), id(1)];
        let cmd = attack_point_command(&sel, (12.5, -3.25)).expect("выделение непустое");
        match &cmd {
            Command::AttackPoint { units, point } => {
                assert_eq!(units, &sel, "приказ уходит всему выделению — фильтр в ядре");
                assert_eq!(point.x, Fx::from_num(12.5));
                assert_eq!(point.y, Fx::from_num(-3.25));
            }
            other => panic!("ожидалась AttackPoint, пришло {other:?}"),
        }
        // Shift-вариант: та же точка, но в хвост очереди.
        match queued(cmd) {
            Command::Enqueue {
                units,
                order: OrderRequest::AttackPoint { point },
            } => {
                assert_eq!(units, sel);
                assert_eq!(point.x, Fx::from_num(12.5));
                assert_eq!(point.y, Fx::from_num(-3.25));
            }
            other => panic!("Shift обязан дать Enqueue(AttackPoint), пришло {other:?}"),
        }
        // Пустое выделение — команды нет вовсе.
        assert!(attack_point_command(&[], (1.0, 1.0)).is_none());
    }

    /// ПКМ по миникарте — не «приказ идти», а ПОЛНЫЙ тракт правой кнопки
    /// (`eventminimap.inc:45-55`). Три ветки, которых у нас не было:
    /// взведённый режим охраны/обстрела съедает нажатие целиком, призрак
    /// постройки отменяется вместо приказа, выбор палитры редактора снимается.
    #[test]
    fn minimap_rmb_runs_the_whole_right_button_tract() {
        // Обычный случай: ничего не взведено, есть выделение — только приказ.
        let plain = minimap_rmb(false, true, false, false, true);
        assert_eq!(
            plain,
            MinimapRmb {
                order: true,
                ..MinimapRmb::default()
            }
        );
        // Взведён guard/attackpoint: гашение со звуком и НИ приказа, ни
        // отказа от палитры — у оригинала это ветка `if`, а не `else`.
        let modes = minimap_rmb(true, true, true, false, true);
        assert!(modes.cancel_modes, "режимы гасит ПКМ по миникарте тоже");
        assert!(!modes.order, "приказа в этой ветке нет");
        assert!(!modes.cancel_editor, "палитра живёт в `else`");
        // Призрак постройки: `_misc_GUICancelBuilding` вместо приказа
        // (`RButton` открывает кисть только при `pickedbldhnd = 0`).
        let ghost = minimap_rmb(false, true, false, true, true);
        assert!(ghost.cancel_building);
        assert!(!ghost.order, "с призраком в руке приказа нет");
        // Призрак гаснет даже когда нажатие ушло на гашение режимов:
        // `RButtonUp` синтезируется безусловно, следом за `RButton`.
        assert!(minimap_rmb(true, true, false, true, true).cancel_building);
        // Палитра редактора — `:468-473`, со звуком отмены.
        assert!(minimap_rmb(false, true, true, false, false).cancel_editor);
        // Наблюдатель (`bProcess = False`): гашение режимов и кисти выше
        // гейта и живёт, всё остальное — нет.
        let watcher = minimap_rmb(true, false, true, true, true);
        assert_eq!(
            watcher,
            MinimapRmb {
                cancel_modes: true,
                ..MinimapRmb::default()
            }
        );
        // Пустое выделение — приказывать некому.
        assert!(!minimap_rmb(false, true, false, false, false).order);
    }

    /// Режим движения приказа с миникарты берётся из `goinattackmode` ровно
    /// как у приказа по полю (`onmousedown.inc:809-813`, ключевая `:811`):
    /// раньше миникарта всегда слала мирный марш.
    #[test]
    fn minimap_order_carries_the_attack_mode() {
        let sel = vec![id(1), id(2)];
        match minimap_move_command(&sel, (7.0, 9.0), true).expect("выделение непустое")
        {
            Command::Move {
                units,
                goal,
                attack,
                dir,
            } => {
                assert_eq!(units, sel);
                assert_eq!(goal.x, Fx::from_num(7.0));
                assert_eq!(goal.y, Fx::from_num(9.0));
                assert!(attack, "с взведённой `A` миникарта шлёт attack-move");
                assert_eq!(dir, V2::ZERO, "протяжки по миникарте нет");
            }
            other => panic!("ожидался Move, пришло {other:?}"),
        }
        assert!(
            matches!(
                minimap_move_command(&sel, (7.0, 9.0), false),
                Some(Command::Move { attack: false, .. })
            ),
            "без режима — обычный марш"
        );
        assert!(minimap_move_command(&[], (1.0, 1.0), true).is_none());
    }

    /// Счётчик размера идёт по лестнице масок
    /// (`showunitcontrol.inc:1657-1669`, `formations.md` §11.1).
    ///
    /// Число на клетке полосы — размер ПОКАЗАННОЙ маски (`scount`, `:1696`),
    /// и он же уезжает в команду (`stag`, `:1682-1684`): у ста пикинёров
    /// шеренга садится на 72 (индекс 2), а «сжать» ведёт её вниз до самой
    /// малой и там упирается.
    #[test]
    fn formation_size_counter_walks_the_mask_ladder() {
        let entry = data::formation::entry("officer", "drummer").expect("пехотный офицер");
        let line = sim::FormationKind::Line;
        assert_eq!(shown_mask(entry, line, 100, 0), Some((2, 72)));
        assert_eq!(shown_mask(entry, line, 100, 1), Some((1, 36)));
        assert_eq!(shown_mask(entry, line, 100, 2), Some((0, 15)));
        assert_eq!(
            shown_mask(entry, line, 100, 7),
            Some((0, 15)),
            "пол — нулевая маска, а не «строя нет» (`:1668-1669`)"
        );
        // Не набрано даже на самую малую — `binsufficient` (`:1670`).
        assert_eq!(shown_mask(entry, line, 14, 0), None);
        assert_eq!(shown_mask(entry, line, 14, 3), None);

        // Потолок счётчика — максимум по ТИПАМ РЯДОВЫХ одного ряда (`:1663`,
        // `:1701`): богатый тип поднимает потолок и соседям.
        assert_eq!(mask_index_max(entry, line, &[100, 14, 0]), 2);
        assert_eq!(mask_index_max(entry, line, &[14, 0]), 0, "маски нет — ноль");
        assert_eq!(
            mask_index_max(entry, line, &[15]),
            0,
            "одна маска — пары нет"
        );
    }

    /// Шаг кнопок «сжать» и «расширить» дословно по оригиналу
    /// (`eventunitcontrol.inc:453-466`): уменьшение прибавляет и потом
    /// зажимает, увеличение сначала зажимает потолком и лишь потом отнимает.
    #[test]
    fn formation_size_buttons_step_exactly_as_the_original() {
        // «Уменьшить»: +1 с потолком.
        assert_eq!(form_size_step(0, 2, true), 1);
        assert_eq!(form_size_step(2, 2, true), 2, "выше потолка не уйти");
        assert_eq!(form_size_step(0, 0, true), 0, "потолок ноль — стоим");
        // «Расширить»: -1 с полом.
        assert_eq!(form_size_step(2, 2, false), 1);
        assert_eq!(form_size_step(0, 2, false), 0, "ниже нуля не уйти");
        // Асимметрия: счётчик выше потолка (панель показала другой набор) —
        // одно нажатие «расширить» даёт `max - 1`, а не `cur - 1`.
        assert_eq!(
            form_size_step(9, 2, false),
            1,
            "сначала зажать потолком (`:460-461`), потом отнять (`:462`)"
        );
    }

    /// Отряд пополнения и роспуска — с НАИМЕНЬШИМ номером, а не первый в
    /// порядке выделения: оригинал перебирает `gPlayer[plInd].squads` по
    /// индексу и берёт первый с `fSelected`
    /// (`_player_GetFirstSelectedSquad`, player.script:732-736). Ядро
    /// выбирает так же (`World::first_selected_squad`), и клиент обязан
    /// показать выделение того же отряда.
    #[test]
    fn fill_and_disband_take_the_squad_with_the_smallest_slot() {
        let mut units = vec![uv(0, 0, 0.0, 0.0), uv(1, 0, 1.0, 0.0), uv(2, 0, 2.0, 0.0)];
        units[0].squad = Some(3);
        units[1].squad = Some(1);
        units[2].squad = Some(1);
        // Порядок выделения — сначала юнит отряда 3.
        let sel = vec![id(0), id(1), id(2)];
        assert_eq!(first_selected_squad(&sel, &units), Some(1));
        assert_eq!(squad_members(&units, 1), vec![id(1), id(2)]);
        // Команда несёт ВСЁ выделение: отбор отряда — дело ядра.
        assert_eq!(
            fill_command(&sel, &units),
            Some(Command::FillSquad { units: sel.clone() })
        );
        assert_eq!(
            disband_command(&sel, &units),
            Some(Command::DisbandSquad { units: sel })
        );
    }

    /// Отряда в выделении нет — команды нет вовсе (`pSquad<>nil`,
    /// onshortcut.inc:471, `:483`): одиночки ни пополнить, ни распустить.
    /// Смена строя при этом уходит в ветку `psquad = nil` (`:418-425`) —
    /// команды тоже нет, только номер строя (N-C145).
    #[test]
    fn no_squad_in_selection_sends_nothing() {
        let units = vec![uv(0, 0, 0.0, 0.0), uv(1, 0, 1.0, 0.0)];
        let sel = vec![id(0), id(1)];
        assert_eq!(first_selected_squad(&sel, &units), None);
        assert!(fill_command(&sel, &units).is_none());
        assert!(disband_command(&sel, &units).is_none());
        assert!(set_formation_command(&sel, &units, sim::FormationKind::Kare).is_none());
    }

    /// N-C145: выделенному отряду J/K/L и кнопки строя шлют
    /// `SetSquadFormation` по ВСЕМУ выделению — ветка `psquad <> nil`
    /// (`onshortcut.inc:426-451`), перебор отрядов делает ядро.
    #[test]
    fn a_selected_squad_gets_its_formation_changed_at_once() {
        let mut units = vec![uv(0, 0, 0.0, 0.0), uv(1, 0, 1.0, 0.0), uv(2, 0, 2.0, 0.0)];
        units[1].squad = Some(1);
        units[2].squad = Some(1);
        let sel = vec![id(0), id(1), id(2)];
        assert_eq!(
            set_formation_command(&sel, &units, sim::FormationKind::Square),
            Some(Command::SetSquadFormation {
                units: sel,
                kind: sim::FormationKind::Square,
            })
        );
    }

    /// `_misc_AddUnitsToSelection` (misc.script:6452-6471) именно ДОБАВЛЯЕТ:
    /// выделение не очищается (`onshortcut.inc:494`), поэтому после роспуска
    /// бывшие члены остаются выделенными поштучно, а всё прочее выделение —
    /// на месте. Дублей нет: `SetGameObjectPickedByHandle(goHnd, True)`
    /// повторным вызовом ничего не меняет.
    #[test]
    fn disband_keeps_the_members_selected_one_by_one() {
        let mut cur = vec![id(5), id(1)];
        add_units_to_selection(&mut cur, &[id(1), id(2), id(3)]);
        assert_eq!(cur, vec![id(5), id(1), id(2), id(3)]);
    }

    /// `_control_SelectOnlySquad` (control.script:730-764) у оригинала видит
    /// отряд УЖЕ пополненным: новобранцы попадают в выделение тем же кадром.
    /// У нас команда идёт через lockstep, поэтому заявка ждёт нового состава
    /// и гаснет, как только он пришёл.
    #[test]
    fn fill_selection_waits_for_the_recruits() {
        let mut units = vec![uv(0, 0, 0.0, 0.0), uv(1, 0, 1.0, 0.0), uv(2, 0, 2.0, 0.0)];
        units[0].squad = Some(0);
        units[1].squad = Some(0);
        let old = vec![id(0), id(1)];
        let req = FillSelect {
            squad: 0,
            seen: old.clone(),
            applied: old.clone(),
        };
        // Кадр до прихода команды: выделение не трогаем, заявка живёт.
        let (picked, next) = fill_select_step(req, &old, &units);
        assert_eq!(picked, None);
        let req = next.expect("заявка жива, пока состав прежний");
        // Ядро дослало новобранца — вот теперь выделение как у оригинала.
        units[2].squad = Some(0);
        let (picked, next) = fill_select_step(req, &old, &units);
        assert_eq!(picked, Some(vec![id(0), id(1), id(2)]));
        assert_eq!(next, None, "заявка отработала");
    }

    /// Заявка не спорит с игроком: тронул выделение сам — заявка уходит
    /// молча. Пополнять было некем (`addCount = 0`, player.script:1023) —
    /// мир не меняется, и заявка НИЧЕГО не делает: ждёт своего повода, как
    /// оригинал ждёт возврата из `_player_FillSquad`. Таймера у неё нет.
    #[test]
    fn fill_selection_yields_to_the_player_and_waits_quietly() {
        let mut units = vec![uv(0, 0, 0.0, 0.0), uv(1, 0, 1.0, 0.0)];
        units[0].squad = Some(0);
        units[1].squad = Some(0);
        let applied = vec![id(0), id(1)];
        let req = FillSelect {
            squad: 0,
            seen: applied.clone(),
            applied: applied.clone(),
        };
        let (picked, next) = fill_select_step(req.clone(), &[id(1)], &units);
        assert_eq!((picked, next), (None, None), "игрок сменил выделение");
        // Пополнять было некем: сколько кадров ни крути — ни одного касания
        // выделения, заявка молча ждёт своего повода.
        let mut req = req;
        for _ in 0..1000 {
            let (picked, next) = fill_select_step(req, &applied, &units);
            assert_eq!(picked, None, "заявка тронула выделение без повода");
            req = next.expect("повода уйти у заявки не было");
        }
    }

    /// Живой мир на настоящих классах игры; `None` — `extracted/*.ron` не
    /// сгенерированы (чужая машина без копии игры), тест молча выходит.
    fn live_world() -> Option<sim::World> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extracted");
        let udb = sim::classgen::SpecDb::load(&dir.join("units.ron")).ok()?;
        let bdb = sim::classgen::BuildingDb::load(&dir.join("buildings.ron")).ok()?;
        let mut units = sim::classgen::build(&udb);
        let mut buildings = sim::classgen::build_buildings(&bdb);
        sim::classgen::attach_production(&mut buildings, &mut units);
        let mut w =
            sim::World::new(2, sim::Map::open(96, 96), units).with_building_classes(buildings);
        // Выстрел башни стоит железа и угля (unit.script:1705-1706): этот тест
        // не про нехватку.
        for p in 0..2u8 {
            w.set_resources(p, [1_000_000; sim::NUM_RESOURCES]);
        }
        Some(w)
    }

    /// Кирпич N-C110: «стоп», собранный КЛИЕНТОМ по выделенным постройкам,
    /// гасит огонь башни — проверка на наблюдаемом (снаряды), а не на факте
    /// отправки команды.
    ///
    /// Обе половины сценария оригинала идут через клиентские функции: приказ
    /// обстрела точки — [`attack_point_buildings_command`]
    /// (`onmousedown.inc:417`), «стоп» — [`stop_buildings_command`]
    /// (`onshortcut.inc:314` → `player.script:566-571`). Выделение построек
    /// НЕ фильтруется по «башне»: в команду уезжают все три постройки, а
    /// отбирает ядро (`player.script:569`, `readstop.inc:19-20`).
    #[test]
    fn stop_built_by_the_client_puts_out_the_towers_fire() {
        let Some(mut w) = live_world() else { return };
        let bcls = |sid: &str| {
            sim::classgen::building_index(&w.building_classes, sid)
                .unwrap_or_else(|| panic!("нет здания {sid}"))
        };
        let (tow, sto) = (bcls("eurtow"), bcls("eursto"));
        let at = |x: i64, y: i64| V2::new(Fx::from_num(x), Fx::from_num(y));
        let tower = w
            .place_building_forced(0, tow, at(20, 20))
            .expect("башня встала");
        let store = w
            .place_building_forced(0, sto, at(20, 40))
            .expect("склад встал");
        let sel = vec![tower, store];

        // 15 тайлов — внутри окна башни `[550, 1500]` px (unit.script:2227).
        let fire = attack_point_buildings_command(&sel, (35.0, 20.0)).expect("выделение есть");
        assert!(
            matches!(&fire, Command::AttackPointBuildings { buildings, .. } if buildings == &sel),
            "в команду уходит ВСЁ выделение построек: {fire:?}"
        );
        w.step(&[fire]);
        let mut fired = 0usize;
        for _ in 0..4 {
            w.step(&[]);
            fired = fired.max(sim::projectile::alive(&w));
        }
        assert!(fired > 0, "до «стоп» башня обязана стрелять");

        let stop = stop_buildings_command(&sel).expect("выделение есть");
        assert!(
            matches!(&stop, Command::StopBuildings { buildings } if buildings == &sel),
            "фильтра «только башня» у клиента нет: {stop:?}"
        );
        w.step(&[stop]);
        assert_eq!(
            w.building(tower).expect("башня жива").attack_point,
            None,
            "«стоп» снял приказ обстрела (unit.script:4767-4774)"
        );
        // Уже летящие снаряды досчитывают своё; новых быть не должно.
        for _ in 0..60 {
            w.step(&[]);
        }
        assert_eq!(
            sim::projectile::alive(&w),
            0,
            "после «стоп» башня по точке больше не бьёт"
        );
        assert!(
            w.building(store).expect("склад жив").alive,
            "складу — ничего"
        );
    }

    /// Пустое выделение построек команды не рождает — ни «стопа», ни обстрела:
    /// у оригинала при пустом списке цикл `player.script:566` не делает ни
    /// одного оборота, и отказа тоже нет (`stop-order.md` §7 п. 8).
    #[test]
    fn no_buildings_selected_means_no_building_command() {
        assert!(stop_buildings_command(&[]).is_none());
        assert!(attack_point_buildings_command(&[], (1.0, 2.0)).is_none());
    }
}
