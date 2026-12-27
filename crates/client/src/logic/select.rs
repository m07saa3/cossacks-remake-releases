//! Выделение (M3 UX v0): клик с учётом радиуса класса, рамка (выпуклый
//! четырёхугольник — проекция экранного прямоугольника на землю), отряд
//! целиком (как C3), Shift-добавление, группы Ctrl+1..9 / 1..9.
//! Чистая логика: экран → мир переводит вызывающий (Bevy-слой).

use crate::logic::fow::Fow;
use crate::logic::pick;
use crate::logic::{BuildingView, UnitView};
use sim::{BuildingId, UnitId};

/// Число групп управления (клавиши 0..9) — `gCtrlGroups[player][0..9]`,
/// ровно 10 на игрока (classes.script:7660).
pub const GROUPS: usize = 10;

fn pick_nearest(
    units: &[UnitView],
    ray: pick::Ray,
    keep: impl Fn(&UnitView) -> bool,
) -> Option<UnitId> {
    let at = (ray.ground.0, ray.ground.2);
    let mut best: Option<(f32, UnitId)> = None;
    for u in units {
        // Юнит в коридоре выхода тычком не берётся: он ещё «рождается»
        // (`gc_statetag_essential_birth`, `unit-birth-exit.md` §3.5).
        //
        // Сидящий внутри здания — тоже: выбор под курсором требует
        // ВИДИМОСТИ и КОЛЛИЗИИ (`GetGameObjectVisibleByHandle` и
        // `GetGameObjectCollisionDetectionByHandle`, `control.script:181`), а
        // вход в шахту снимает оба флага
        // (`units/unit.inc/ontagstates.inc:861-862`).
        if !u.alive || u.birth || u.hidden || !keep(u) {
            continue;
        }
        // Луч против КОРОБКИ юнита (`control.script:184`), а не круг на
        // земле: коробка узкая и в рост, поэтому всадник и пикинёр берутся
        // тычком в корпус ([`pick`]). Коробка КЛАССОВАЯ: у артиллерии своя,
        // шире и ниже эталонной (`objects/units/cannon.prop:49-54`), и её
        // кладёт во взгляд клиент ([`pick::apply_class_boxes`]).
        let (ray, center) = ray.in_unit_frame(u);
        if !u.pick_box.hits(ray, center) {
            continue;
        }
        // Победитель — минимум `(1 + dist)/prio` (`:260`), где `dist`
        // считается от ТОЧКИ ПОД МЫШЬЮ до позиции объекта (`:188`).
        // Приоритеты видов целей у нас пока одинаковы (`prio = 0.5`,
        // `:180`), поэтому сравнение сводится к дистанции — но формула
        // сохранена, чтобы приоритеты можно было ввести не переписывая
        // выбор победителя.
        let (dx, dy) = (u.x - at.0, u.y - at.1);
        let score = pick::relative_dst((dx * dx + dy * dy).sqrt(), pick::PRIO_DEFAULT);
        if best.is_none_or(|(bd, _)| score < bd) {
            best = Some((score, u.id));
        }
    }
    best.map(|(_, id)| id)
}

/// Клик по своему юниту: ближайший в радиусе пика.
pub fn click_pick_own(units: &[UnitView], side: u8, ray: pick::Ray) -> Option<UnitId> {
    pick_nearest(units, ray, |u| u.owner == side)
}

/// Клик по врагу (контекст attack-move для ПКМ). Враг В ТУМАНЕ целью не
/// становится — [`in_fog`].
pub fn click_pick_enemy(
    units: &[UnitView],
    side: u8,
    ray: pick::Ray,
    fow: &impl PickVisibility,
) -> Option<UnitId> {
    let id = pick_nearest(units, ray, |u| {
        u.owner != side && fow.shows(u.owner, u.x, u.y)
    })?;
    let u = units.get(id.index as usize)?;
    fow.los(u.x, u.y).then_some(id)
}

/// Выбор юнита под курсором независимо от владельца
/// (`_control_GetUnitUnderCursor`, onmousedown.inc:683). Движущийся паром
/// участвует в выборе на общих основаниях. Если у своего парома при нажатии
/// ПКМ нет `bRally`, сухопутная группа при успешном размещении получает
/// приказ движения в точку нажатия (naval.md §6.7).
pub fn click_pick_any(
    units: &[UnitView],
    ray: pick::Ray,
    fow: &impl PickVisibility,
) -> Option<UnitId> {
    let u = ranked_unit(units, ray, fow)?;
    fow.los(u.x, u.y).then_some(u.id)
}

/// Visibility for ranking and the LOS check on the winner.
pub trait PickVisibility {
    fn los(&self, x: f32, y: f32) -> bool;
    fn shows(&self, owner: u8, x: f32, y: f32) -> bool;
}

impl PickVisibility for Fow {
    fn los(&self, x: f32, y: f32) -> bool {
        self.is_visible(x, y)
    }

    fn shows(&self, _owner: u8, x: f32, y: f32) -> bool {
        self.los(x, y)
    }
}

pub fn ranked_unit<'a>(
    units: &'a [UnitView],
    ray: pick::Ray,
    fow: &impl PickVisibility,
) -> Option<&'a UnitView> {
    let id = pick_nearest(units, ray, |u| fow.shows(u.owner, u.x, u.y))?;
    units.get(id.index as usize)
}

/// `control.script:270-272` — объект, ПОБЕДИВШИЙ в выборе под курсором, но
/// стоящий в тумане, обнуляется:
///
/// ```text
/// var bVisible := (not GetFOWEnable) or (GetFOWLOSData(x(nearest), z(nearest))>0);
/// if (not bVisible) then nearestHnd := 0;
/// ```
///
/// До ранжирования исключаются скрытые чужие объекты, после него —
/// победитель вне LOS, включая свои и союзные объекты.
pub fn in_fog(fow: &Fow, x: f32, y: f32) -> bool {
    !fow.is_visible(x, y)
}

/// Клик по СВОЕМУ зданию: ворота по коробке луча, остальные по футпринту.
/// Здание выделяется только когда под курсором нет своего юнита — панель
/// оригинала показывает либо войска, либо постройку, но не смесь.
/// Недострой выделяется наравне с готовым (`showunitcontrol.inc:727`:
/// у него просто не выводятся параметры).
pub fn click_pick_building(
    buildings: &[BuildingView],
    side: u8,
    ray: pick::Ray,
) -> Option<BuildingId> {
    let at = (ray.ground.0, ray.ground.2);
    let mut hits = buildings.iter().filter(|b| {
        b.alive
            && b.owner == side
            && b.gate_pick_box
                .or(b.pick_box)
                .map_or_else(|| b.contains(at), |bounds| bounds.hits(ray, (b.x, b.y)))
    });
    let first = hits.next()?;
    // Completed walls and gates have the same cursor priority (my=1).
    // In an overlapping hit region prefer the nearer anchor, not the older slot
    // (control.script:188, 231, 258-266; dmscript.global:227).
    if first.is_wall && first.built {
        let distance = |b: &BuildingView| (b.x - at.0).hypot(b.y - at.1);
        let mut best = first;
        let mut best_distance = distance(first);
        for candidate in hits.filter(|b| b.is_wall && b.built) {
            let candidate_distance = distance(candidate);
            if candidate_distance < best_distance {
                best = candidate;
                best_distance = candidate_distance;
            }
        }
        return Some(best.id);
    }
    Some(first.id)
}

/// Центр футпринта — точка, по которой здание проверяется на попадание в кадр
/// и в рамку.
fn building_center(b: &BuildingView) -> (f32, f32) {
    ((b.min_x + b.max_x) * 0.5, (b.min_y + b.max_y) * 0.5)
}

/// Свои здания выбранных классов в кадре или по всей карте.
///
/// Здание у оригинала — такой же объект выборки, как юнит: `onmousedown.inc:
/// 281-292` зовёт `_misc_SelectAllUnitsOfType(cid, id, ...)` по тому, что
/// вернул `_control_GetUnitUnderCursor(True)`, а тот зданий не исключает
/// (фильтр `control.script:183` — только по игроку). Отсюда «двойной клик по
/// казарме выделяет все казармы на экране».
pub fn same_type_pick_buildings(
    buildings: &[BuildingView],
    side: u8,
    classes: &[u16],
    in_view: impl Fn(f32, f32) -> bool,
) -> Vec<BuildingId> {
    buildings
        .iter()
        .filter(|b| b.alive && b.owner == side && classes.contains(&b.class))
        .filter(|b| {
            let (x, y) = building_center(b);
            in_view(x, y)
        })
        .map(|b| b.id)
        .collect()
}

fn is_water(u: &UnitView) -> bool {
    u.naval.is_water()
}

/// Признаки НАБРАННОГО — `_control_GetSelectionInfo` (`control.script:363-407`).
///
/// Считаются по ВСЕМУ списку набранного, БЕЗ проверки владельца: цикл
/// `:382-406` смотрит только `_unit_GetObjProp <> nil`. Отсюда две неочевидные
/// вещи, которые надо переносить буквально: вражеский солдат в рамке делает
/// `land = true` и вытесняет из выделения МОИ здания (`:390-391` против
/// `onselection.inc:46-47`), а вражеский НЕ охраняющий солдат поднимает
/// `non_guard` и выбрасывает МОИХ охраняющих (`:398-399` против `:52-53`).
/// Своих от чужих отделяет уже сам фильтр, строкой `onselection.inc:43`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PickedInfo {
    /// `build` — в наборе есть здание (любого игрока).
    pub building: bool,
    /// `lUnit` — есть СУХОПУТНЫЙ юнит.
    pub land: bool,
    /// `wUnit` — есть водный юнит.
    pub water: bool,
    /// `nonGuard` — среди сухопутных есть хоть один НЕ на приказе «охрана».
    ///
    /// НЕ ДОСЛОВНО, и вот граница: оригинал спрашивает `_unit_IsGuard`
    /// (`control.script:398`), а тот проходит ВСЮ очередь приказов до первого
    /// пустого (`unit.script:3498-3506`), тогда как условие ВЫБРОСА смотрит
    /// только текущий приказ (`onselection.inc:52`). В снимке клиента очереди
    /// нет — только текущий приказ ([`UnitView::guarding`]), поэтому здесь он
    /// же. Разойтись это может ровно на юните с ОТЛОЖЕННОЙ охраной в очереди
    /// (Shift+G поверх марша): оригинал сочтёт его охраняющим, мы — нет.
    pub non_guard: bool,
}

/// «Рациональная оптимизация» `control.script:373-378`: больше тысячи
/// набранных объектов — сразу «это сухопутные юниты, и среди них есть не
/// охраняющие», без единого прохода. Комментарий оригинала объясняет почему:
/// «no chance to select 1000 buildings or ships or guard units».
pub const RATIONAL_LIMIT: usize = 1000;

/// Разбор ПРОИЗВОЛЬНОГО набора: `_control_GetSelectionInfo` не знает, откуда
/// взялся список, — он обходит `GameManagerPickedObjects` (`:382`), а тот
/// наполняют и рамка, и рука (`_misc_SetUnitsToSelection`,
/// `_misc_SelectAllUnitsOfType`). Поэтому разбор вынесен отдельно от
/// трапеции, и им же ходят все набирающие пути ([`filter_selection`]).
///
/// `buildings` — СКОЛЬКО зданий в наборе: на режим они не влияют (`build` в
/// [`sel_mode`] не участвует), но идут в счёт «рациональной оптимизации».
pub fn info_of(units: &[UnitView], picked: &[UnitId], buildings: usize) -> PickedInfo {
    let live = || {
        picked.iter().filter_map(|id| {
            units
                .get(id.index as usize)
                .filter(|u| u.alive && u.id == *id)
        })
    };
    if live().count() + buildings > RATIONAL_LIMIT {
        return PickedInfo {
            land: true,
            non_guard: true,
            ..PickedInfo::default()
        };
    }
    let mut info = PickedInfo {
        building: buildings > 0,
        ..PickedInfo::default()
    };
    for u in live() {
        // Порядок веток дословный (`:390-400`): здание, потом вода, потом
        // земля — объект попадает РОВНО в одну.
        if is_water(u) {
            info.water = true;
        } else {
            info.land = true;
            if !u.guarding {
                info.non_guard = true;
            }
        }
        if info.building && info.land && info.water && info.non_guard {
            break; // `:402-403`
        }
    }
    info
}

/// Разбор набранного РАМКОЙ. `quad` — та же трапеция, что у [`rect_pick`].
///
/// `also` — уже выделенные юниты при Shift-рамке. Они не декорация: режим
/// набора `spmAdd` (`onmousemove.inc:156-157`) ДЕРЖИТ прежде набранное в
/// списке `GameManagerPickedObjects`, а фильтр обходит именно его целиком
/// (`onselection.inc:37`). Значит не охраняющий из ПРЕЖНЕГО выделения тоже
/// поднимает `nonGuard` и выбрасывает охраняющих, попавших в новую рамку.
/// При замене (`spmRunTime`) передаётся пусто.
///
/// Прежде выделенные ЗДАНИЯ в счёт не идут: до тысячи построек в выделении не
/// доходит — «no chance to select 1000 buildings» (`control.script:373`).
/// Предикат `visible` ограничивает и признаки, и число набранных объектов:
/// скрытая туманом цель не должна менять выделение других объектов.
///
/// # Посылка, которую ночью не проверить
///
/// Что в `GameManagerPickedObjects` лежат и ЧУЖИЕ объекты, скриптами прямо не
/// сказано: список наполняет движок. Подпёрта посылка двумя вещами. Фильтр
/// отбирает своих ОТДЕЛЬНОЙ строкой `TObj(pobj).pl = myPlInd`
/// (`onselection.inc:43`) — отбирать было бы не из чего, будь список уже
/// своим. И в самом `_control_GetSelectionInfo` (`control.script:382-406`)
/// проверки владельца НЕТ ни одной, хотя признаки идут прямо в приоритет.
///
/// Если посылка неверна, здесь регресс, видимый игроку, и опровергает её
/// ровно одна сцена: рамка, накрывающая МОЙ охраняющий юнит и ЧУЖОГО солдата
/// рядом. У нас выделение выйдет ПУСТЫМ; если в оригинале мой охраняющий
/// останется выделенным — в [`info_of`] нужен отбор по владельцу.
pub fn selection_info(
    units: &[UnitView],
    buildings: &[BuildingView],
    quad: &[(f32, f32); 4],
    also: &[UnitId],
    visible: impl Fn(u8, f32, f32) -> bool,
) -> PickedInfo {
    // В Shift-рамке старая группа может насчитывать тысячи бойцов. Отмечаем
    // один раз только актуальные поколения. Дубли и устаревшие ID не должны
    // менять ни порядок слотов, ни число объектов для RATIONAL_LIMIT.
    let mut previous = Vec::new();
    if !also.is_empty() {
        previous.resize(units.len(), false);
        for id in also {
            let slot = id.index as usize;
            if units.get(slot).is_some_and(|u| u.id == *id) {
                previous[slot] = true;
            }
        }
    }
    let picked: Vec<UnitId> = units
        .iter()
        .enumerate()
        .filter(|(i, u)| {
            u.alive
                && !u.birth
                && !u.hidden
                && visible(u.owner, u.x, u.y)
                && (previous.get(*i) == Some(&true) || point_in_quad(quad, (u.x, u.y)))
        })
        .map(|(_, u)| u.id)
        .collect();
    let blds = buildings
        .iter()
        .filter(|b| {
            b.alive && visible(b.owner, b.x, b.y) && point_in_quad(quad, building_center(b))
        })
        .count();
    info_of(units, &picked, blds)
}

/// Отсев `onselection.inc:43-53` по уже посчитанным признакам — БЕЗ разворота
/// отрядов (`:64-99`): его добавляют вызывающие, которым он положен.
pub fn drop_filtered(
    units: &[UnitView],
    side: u8,
    picked: &[UnitId],
    info: PickedInfo,
) -> Vec<UnitId> {
    picked
        .iter()
        .copied()
        .filter(|id| {
            units.get(id.index as usize).is_some_and(|u| {
                u.alive
                    && !u.birth
                    && u.id == *id
                    && u.owner == side
                    && match sel_mode(info) {
                        SelMode::Water => is_water(u),
                        SelMode::Units => !is_water(u) && !(info.non_guard && u.guarding),
                        SelMode::Buildings => false,
                    }
            })
        })
        .collect()
}

/// Прогон ГОТОВОГО набора через фильтр `OnSelection` — для путей, которые
/// собирают выделение руками, а не рамкой.
///
/// Эти пути тоже через фильтр проходят, и пропустить это легко: явный вызов
/// в начале `_misc_SetUnitsToSelection` закомментирован (`misc.script:6415`),
/// зато процедура ЗАКАНЧИВАЕТСЯ вызовом `_misc_UpdateSelection` (`:6447`), а
/// та зовёт фильтр живой строкой (`misc.script:6368-6373`, сам вызов на
/// `:6372`). Тем же хвостом заканчиваются `_misc_AddUnitsToSelection`
/// (`:6469`) и `_misc_SelectAllUnitsOfType` (`:6598`). Список набранного при
/// этом не пуст: процедура сама набивает его
/// `SetGameObjectPickedByHandle(goHnd, True)` (`:6440`) между
/// `GameManagerStartSelection` (`:6420`) и `GameManagerCancelSelection`
/// (`:6442`).
///
/// Отсюда наблюдаемое: Ctrl+ЛКМ по солдату, вызов группы цифрой и выборка
/// крестьян ВЫБРАСЫВАЮТ охраняющих, если среди набранных есть хоть один не
/// охраняющий. Тем же хвостом заканчиваются `_control_SelectAllUnits`
/// (`control.script:72` — Ctrl+A и Ctrl+Alt+A) и иконка типа в панели
/// (`eventunitcontrol.inc:217`), а при Shift-добавлении фильтр видит
/// ОБЪЕДИНЕНИЕ старого выделения с новым (`misc.script:6600-6601` -> `:6469`),
/// поэтому старые охраняющие вылетают наравне с новыми.
///
/// Расхождения не дают только одиночный клик (набор из одного объекта не
/// поднимает `nonGuard` против себя) и выборки ЗДАНИЙ — у них своя ветка
/// `selBuild`.
///
/// Оговорка про иконку типа в панели: у оригинала `gSelectedObjects` держит
/// только ОДИНОЧЕК — члены отряда уходят в `gSelectedSquads`
/// (`onselection.inc:88-92`, ветка не-отряда `:135`), поэтому разворот на этом
/// пути там не срабатывает никогда. В нашей плоской модели частично
/// оставленный отряд вернётся целиком; это внутри записанного долга «иконки
/// отрядов».
///
/// Связка «отсев без разворота отрядов» (`drop_filtered` на путях
/// `same_type_pick_any` и Shift-добавления) имеет неназванное следствие:
/// у оригинала охраняющий член отряда, выброшенный на `onselection.inc:52-53`,
/// ВОЗВРАЩАЕТСЯ ветвью отряда `:94-97` через не охраняющего однополчанина, а
/// на этих путях у нас возврата нет. Сегодня недостижимо (выделение отряда
/// атомарно, смешанный статус охраны внутри отряда не собрать); закрывается
/// вместе с долгом разворота, записанным в шапке `same_type_pick`.
pub fn filter_selection(units: &[UnitView], side: u8, picked: &[UnitId]) -> Vec<UnitId> {
    let info = info_of(units, picked, 0);
    let kept = drop_filtered(units, side, picked, info);
    expand_squads(units, &kept)
}

/// Режим выделения — `onselection.inc:14-16`. Юниты вытесняют корабли,
/// корабли вытесняют здания; СМЕШАННОГО выделения не бывает.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelMode {
    /// `selUnit = bUnitExists`.
    Units,
    /// `selWater = (not bUnitExists) and bWaterUnitExists`.
    Water,
    /// `selBuild = (not bUnitExists) and (not bWaterUnitExists)`.
    Buildings,
}

pub fn sel_mode(info: PickedInfo) -> SelMode {
    if info.land {
        SelMode::Units
    } else if info.water {
        SelMode::Water
    } else {
        SelMode::Buildings
    }
}

/// Зовётся только в режиме [`SelMode::Buildings`] — гейт стоит у вызывающего
/// ([`crate::input::select_system`]), как `else if selBuild` оригинала
/// (`onselection.inc:161-162`). Внутри ветки ограничения на число зданий НЕТ:
/// каждое подходящее уходит в `gSelectedObjects` (`onselection.inc:166-167`).
pub fn rect_pick_buildings(
    buildings: &[BuildingView],
    side: u8,
    quad: &[(f32, f32); 4],
) -> Vec<BuildingId> {
    buildings
        .iter()
        .filter(|b| b.alive && b.owner == side)
        .filter(|b| point_in_quad(quad, building_center(b)))
        .map(|b| b.id)
        .collect()
}

/// Слияние двух списков зданий без дублей — `_misc_AddUnitsToSelection` для
/// построек (Shift+ЛКМ, `onmousedown.inc:320-321`).
pub fn merge_buildings(a: &[BuildingId], b: &[BuildingId]) -> Vec<BuildingId> {
    let mut out = a.to_vec();
    for id in b {
        if !out.contains(id) {
            out.push(*id);
        }
    }
    out
}

/// Выброс мёртвых и переиспользованных слотов из списка выделенных зданий.
pub fn cleanup_buildings(sel: &mut Vec<BuildingId>, buildings: &[BuildingView]) {
    sel.retain(|id| {
        buildings
            .get(id.index as usize)
            .is_some_and(|b| b.alive && b.id == *id)
    });
}

/// Юнит в отряде выделяется всем отрядом (как C3). Вход — базовый набор,
/// выход — с достроенными отрядами; сортировка по индексу, без дублей.
pub fn expand_squads(units: &[UnitView], base: &[UnitId]) -> Vec<UnitId> {
    let mut squads = Vec::new();
    let mut out: Vec<UnitId> = Vec::new();
    for id in base {
        match units.get(id.index as usize) {
            Some(u) if u.alive && u.id == *id => match u.squad {
                Some(s) => {
                    let i = usize::from(s);
                    if i >= squads.len() {
                        squads.resize(i + 1, false);
                    }
                    squads[i] = true;
                }
                None => out.push(*id),
            },
            _ => {}
        }
    }
    if !squads.is_empty() {
        for u in units {
            if u.alive
                && u.squad
                    .is_some_and(|s| squads.get(usize::from(s)) == Some(&true))
            {
                out.push(u.id);
            }
        }
    }
    out.sort_by_key(|id| id.index);
    out.dedup();
    out
}

/// Точка внутри выпуклого четырёхугольника (обход в любую сторону).
pub fn point_in_quad(quad: &[(f32, f32); 4], p: (f32, f32)) -> bool {
    let mut pos = false;
    let mut neg = false;
    for k in 0..4 {
        let a = quad[k];
        let b = quad[(k + 1) % 4];
        let cross = (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0);
        pos |= cross > 0.0;
        neg |= cross < 0.0;
        if pos && neg {
            return false;
        }
    }
    true
}

/// Рамка: свои живые внутри четырёхугольника (при наклонной камере рамка
/// экрана на земле — трапеция); отряд целиком, если попал хоть один солдат.
///
/// Это ветка `selUnit` фильтра `OnSelection` (`onselection.inc:60-139`), и
/// вместе с ней переносятся три отсева:
///
/// * **только свои** — `TObj(pobj).pl = myPlInd` (`:43`); союзник в рамку
///   попадает, но в выделение НЕ идёт никогда;
/// * **не эта среда** — при `selUnit` водные вылетают (`not selWater`,
///   `:49-50`); см. [`is_water`];
/// * **охраняющие** — `if selUnit and bNonGuardExists and orders[0] = guard`
///   (`:52-53`): попал в рамку хоть один НЕ охраняющий сухопутный (хоть
///   ЧУЖОЙ — [`PickedInfo`]), и все охраняющие вылетают. Одни охраняющие в
///   рамке — остаются все.
///
/// Порядок «сначала отсев, потом отряды» — тоже оригинала: `:52-53` стоит
/// выше ветки отряда `:64-99`, а та помечает picked ВЕСЬ отряд (`:94-97`).
/// Поэтому охраняющий боец возвращается в выделение, если в рамку попал
/// его не охраняющий однополчанин, — и не возвращается, если весь отряд на
/// охране.
pub fn rect_pick(
    units: &[UnitView],
    side: u8,
    quad: &[(f32, f32); 4],
    info: PickedInfo,
) -> Vec<UnitId> {
    let picked: Vec<UnitId> = units
        .iter()
        .filter(|u| u.alive && !u.hidden && point_in_quad(quad, (u.x, u.y)))
        .map(|u| u.id)
        .collect();
    let mut expanded = expand_squads(units, &drop_filtered(units, side, &picked, info));
    drop_hidden(&mut expanded, units);
    expanded
}

/// Все свои юниты класса `class`, для которых `in_view(x, y)` истинно —
/// «выделить всех того же типа» (`_misc_SelectAllUnitsOfType`, misc.script:6540).
/// Для Ctrl+ЛКМ / двойного клика / клавиши Z `in_view` отсекает по кадру
/// (`GetGameObjectIsVolumeClippedByHandle`); для Ctrl+Z — `|_, _| true`.
///
/// Отряды НЕ разворачиваются: берётся ровно тип, иначе выборка «всех
/// пикинёров» затянула бы офицеров и барабанщиков их отрядов (долг:
/// `_unit_GetUnitForSelectionByType` берёт по последнему рядовому отряда).
pub fn same_type_pick(
    units: &[UnitView],
    side: u8,
    class: u16,
    in_view: impl Fn(f32, f32) -> bool,
) -> Vec<UnitId> {
    same_type_pick_any(units, side, &[class], in_view)
}

/// То же для НЕСКОЛЬКИХ типов сразу — режим `bselectallunitsonz`
/// (`onshortcut.inc:562-608`): порядок результата — по индексу юнита, как и у
/// однотипной выборки.
pub fn same_type_pick_any(
    units: &[UnitView],
    side: u8,
    classes: &[u16],
    in_view: impl Fn(f32, f32) -> bool,
) -> Vec<UnitId> {
    let picked: Vec<UnitId> = units
        .iter()
        .filter(|u| {
            u.alive
                && !u.birth
                && !u.hidden
                && u.owner == side
                && classes.contains(&u.class)
                && in_view(u.x, u.y)
        })
        .map(|u| u.id)
        .collect();
    // Набранное руками тоже проходит `OnSelection` — хвост
    // `_misc_SelectAllUnitsOfType` (`misc.script:6598`), см.
    // [`filter_selection`]. Значит один не охраняющий однотипный выбрасывает
    // из выборки всех охраняющих.
    //
    // Берётся [`drop_filtered`], а не [`filter_selection`]: разворот отрядов
    // (`onselection.inc:64-99`) на этом пути у нас не делается — это отдельный
    // долг, записанный в шапке [`same_type_pick`], и кирпич его не трогает.
    let info = info_of(units, &picked, 0);
    drop_filtered(units, side, &picked, info)
}

/// Типы, по которым сработает «выделить всех того же типа»
/// (`onshortcut.inc:555-596`).
///
/// * `all_types = false` (умолчание профиля, `bselectallunitsonz = 0`) — ровно
///   ОДИН тип: у оригинала он берётся из первого выделенного отряда/юнита;
/// * `all_types = true` — НАБОР типов всего выделения: оригинал обходит
///   выделенные отряды (`:564-585`) и одиночек (`:586-596`), складывая
///   `cid*gc_country_maxmembers + id` в список без повторов. Наш аналог такого
///   ключа — `UnitView::class` (класс уже единственный для пары «нация+тип»).
///
/// Порядок сохраняется от выделения: дубликаты выбрасываются, а не сортируются
/// — так же, как `gIntegerList.IndexOf` у оригинала.
pub fn same_type_classes(units: &[UnitView], sel: &[UnitId], all_types: bool) -> Vec<u16> {
    selected_classes(
        sel.iter().filter_map(|id| {
            let u = units.get(id.index as usize)?;
            (u.alive && u.id == *id).then_some(u.class)
        }),
        all_types,
    )
}

pub fn same_type_building_classes(
    buildings: &[BuildingView],
    sel: &[BuildingId],
    all_types: bool,
) -> Vec<u16> {
    selected_classes(
        sel.iter().filter_map(|id| {
            let b = buildings.get(id.index as usize)?;
            (b.alive && b.id == *id).then_some(b.class)
        }),
        all_types,
    )
}

fn selected_classes(classes: impl Iterator<Item = u16>, all_types: bool) -> Vec<u16> {
    let mut out = Vec::new();
    for class in classes {
        if !out.contains(&class) {
            out.push(class);
        }
        if !all_types {
            break;
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Выборки клавиатуры (`select|*`, hotkeys.cfg:153-207)
// ---------------------------------------------------------------------------

/// `select|allbuildings` — ВСЕ свои здания (`_control_SelectAllUnits(True,
/// False)`, control.script:26-73, вызов onshortcut.inc:527-530).
///
/// У оригинала это тот же проход по объектам игрока, что и у `Ctrl+A`, только
/// с обратным условием `objbbuilding`: юнитам при этом снимается пометка
/// (`SetGameObjectPickedByHandle(goHnd, False)`, `:57`) — смешанного выделения
/// «здания + юниты» не бывает. Отсюда у нас `sel.current.clear()` на стороне
/// вызова.
///
/// Фильтр видимости (`GetGameObjectVisibleByHandle`, `:41`) — это «объект не
/// сидит внутри»; у зданий он всегда истинен, поэтому здесь его нет.
pub fn all_buildings(buildings: &[BuildingView], side: u8) -> Vec<BuildingId> {
    buildings
        .iter()
        .filter(|b| b.alive && b.owner == side)
        .map(|b| b.id)
        .collect()
}

/// `select|allpeasants` (`idle = false`) и `select|idlepeasants`
/// (`idle = true`) — `_control_SelectAllPeasants` (control.script:104-152) и
/// `_control_SelectIdlePeasants` (`:422-485`).
///
/// Обе чистят выделение целиком (`_control_DeselectAllUnits(False)`, `:106`,
/// `:425`) и набирают своих крестьян: `usage = gc_obj_usage_peasant` (`:440`) и
/// «виден», то есть не сидит внутри здания (`gc_statetag_visual_none`, `:448`,
/// `:130`). Разница ровно одна — у простаивающих дополнительно требуется
/// «приказа нет и юнит стоит» ([`UnitView::idle`]).
///
/// **Не дословно**: у оригинала список простаивающих считается по-разному на
/// хосте и на клиенте (`_net_IsClient` ветка `:442-457` смотрит ещё и на
/// `TrackPointMovementMode`, а приказ проверяет на `<> gainres`, а не на
/// `= none`). У нас мир один на всех и приказ виден целиком, поэтому ветка
/// одна — хостовая (`:460`).
pub fn peasants(
    units: &[UnitView],
    side: u8,
    idle: bool,
    is_peasant: impl Fn(u16) -> bool,
) -> Vec<UnitId> {
    let picked: Vec<_> = peasant_candidates(units, side, idle, is_peasant).collect();
    // Первичный gSelectedObjects содержит одиночек, но OnSelection
    // пересобирает его и раскрывает отряды по picked (control.script:150,484,
    // misc.script:6372, onselection.inc:18–21,64–98).
    filter_selection(units, side, &picked)
}

/// Кандидаты до фильтра и разворота отрядов. Счётчик использует именно их.
pub fn peasant_candidates<'a>(
    units: &'a [UnitView],
    side: u8,
    idle: bool,
    is_peasant: impl Fn(u16) -> bool + 'a,
) -> impl Iterator<Item = UnitId> + 'a {
    units
        .iter()
        .filter(move |u| u.alive && u.owner == side && !u.hidden && !u.birth)
        .filter(move |u| is_peasant(u.class))
        .filter(move |u| !idle || u.idle)
        .map(|u| u.id)
}

/// `select|idlemines` — свои ДОСТРОЕННЫЕ шахты, в которых есть свободное
/// место (`_control_SelectIdleMines`, control.script:489-531).
///
/// Условие оригинала (`:513`) буквально: `usage = gc_obj_usage_mine` и
/// `inCount + insidereserved < peasantabsorber + individual.addpeasantabsorber`,
/// где `inCount` — сидящие внутри, а `insidereserved` — те, кто уже идёт
/// внутрь. Второе слагаемое у нас не поле, а проход по приказам
/// ([`sim::mine::reserved`]), поэтому функция берёт мир, а не снимок.
///
/// `usage` спрашивается НАПРЯМУЮ, а не через [`sim::mine::is_mine`]: та
/// считает шахтой и всякое здание с `peasantabsorber > 0` (мельницу,
/// например), а `_control_SelectIdleMines` сравнивает именно usage.
///
/// Резерв (`insidereserved`) считается ОДНИМ проходом по юнитам на все здания,
/// а не вызовом [`sim::mine::reserved`] на каждую шахту: тот перебирает юнитов
/// заново, то есть стоил бы O(шахт x юнитов), а счётчик полосы ресурсов
/// (`resbar::idle_scan`) зовёт эту функцию каждый второй кадр. Условие
/// поштучно то же — каждый слот `GoInside` живого юнита в ЭТО здание,
/// включая хвост очереди (сверка поколения ловит переиспользованный слот).
pub fn idle_mines(w: &sim::World, side: u8) -> Vec<BuildingId> {
    let mut reserved = vec![0i64; w.buildings.len()];
    for u in w.units.iter().filter(|u| u.alive) {
        for slot in 0..sim::orders::len(u) {
            let sim::Order::GoInside { target, .. } = sim::orders::slot(u, slot) else {
                continue;
            };
            let i = target.index as usize;
            if w.buildings
                .get(i)
                .is_some_and(|b| b.generation == target.generation)
            {
                reserved[i] += 1;
            }
        }
    }
    let mut out = Vec::new();
    for (i, b) in w.buildings.iter().enumerate() {
        if !b.alive || b.owner != side || !b.built {
            continue;
        }
        let mine = w
            .building_classes
            .get(b.class as usize)
            .is_some_and(|bc| bc.usage == sim::building::USAGE_MINE);
        if !mine {
            continue;
        }
        let inside = b.inside.len() as i64 + reserved[i];
        if inside < sim::mine::capacity(w, i) {
            out.push(sim::BuildingId {
                index: i as u32,
                generation: b.generation,
            });
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Семантика мыши: нажатие, резинка, двойной клик
// (`docs/spec/input-cursors.md` §13.3–13.6)
// ---------------------------------------------------------------------------

/// Порог начала рамки — 0.005 МИРОВЫХ единиц, ПОКООРДИНАТНО: условие старта
/// `Abs(x-prevx) > eps or Abs(z-prevz) > eps` (`onmousemove.inc:32`, `:152`).
/// 0.005 тайла ≈ 0.27 px экрана, то есть порога фактически нет: сдвиг мыши на
/// пиксель уже даёт рамку. Сравнение ПОКООРДИНАТНОЕ, а не по длине вектора:
/// по диагонали такой порог строже — сдвиг 0.004+0.004 (длина 0.0057) рамку
/// ещё не начинает.
pub const DRAG_EPS_WORLD: f32 = 0.005;

/// Порог в режимах точки атаки и охраны (`onmousemove.inc:33-34`). Этих
/// режимов у клиента пока нет — константа держит число до их появления.
pub const DRAG_EPS_MODE: f32 = 0.25;

/// Запасной ЭКРАННЫЙ порог: курсор не спроецировался на землю (смотрит выше
/// горизонта) — мировых координат нет, сравнивать нечего. Числа оригинала тут
/// нет: у него мир под курсором есть всегда.
pub const DRAG_EPS_PX: f32 = 3.0;

/// Окно двойного клика — `KeyDoubleDelay = 0.5` c (`menu.cfg:33`).
pub const DOUBLE_CLICK_SEC: f32 = 0.5;

/// Два нажатия ближе окна — двойной клик. В оригинале флаг `Double` приходит
/// от движка (`onmousedown.inc:76`), порог задан конфигом базового контрола.
pub fn is_double(prev: Option<f32>, now: f32) -> bool {
    prev.is_some_and(|t| now - t < DOUBLE_CLICK_SEC)
}

/// Цель мирового нажатия с тем же приоритетом, что у click_select.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClickTarget {
    Unit(UnitId),
    Building(BuildingId),
}

pub fn click_target(
    units: &[UnitView],
    buildings: &[BuildingView],
    side: u8,
    ray: pick::Ray,
) -> Option<ClickTarget> {
    click_pick_own(units, side, ray)
        .map(ClickTarget::Unit)
        .or_else(|| click_pick_building(buildings, side, ray).map(ClickTarget::Building))
}

/// Пара быстрых нажатий должна относиться к одной цели. После двойного
/// клика следующий начинает новую пару; пустое место разрывает пару.
pub fn world_double(
    previous: &mut Option<(ClickTarget, f32)>,
    target: Option<ClickTarget>,
    now: f32,
) -> bool {
    let double = target.is_some_and(|target| {
        previous.is_some_and(|(old, t)| old == target && is_double(Some(t), now))
    });
    *previous = if double {
        None
    } else {
        target.map(|target| (target, now))
    };
    double
}

/// Режим набора рамкой. Выбирается ОДИН РАЗ на её старте
/// (`onmousemove.inc:156-162`): отпустить Shift посреди протяжки поздно.
/// Снимающей рамки не существует — `spmRemove` мёртв в двух местах сразу
/// (`onmousemove.inc:159-161`, `onselection.inc:34`), поэтому Ctrl тянет
/// обычную рамку.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickMode {
    /// `spmRunTime` — выделение заменяется набранным.
    Replace,
    /// `spmAdd` — набранное добавляется к снимку выделения на старте рамки.
    Add,
}

/// Резинка выделения между нажатием и отпусканием ЛКМ.
///
/// Порог считается **не от точки нажатия**, а от первой пробы координат ПОСЛЕ
/// нажатия: первое движение с зажатой ЛКМ только запоминает мировые `x/z` и
/// взводит `gbool_gui_isselectionstarted` (`onmousemove.inc:142-147`),
/// сравнение идёт со следующего движения (`:152`). Якорем самого
/// прямоугольника при этом остаётся точка нажатия (§15 п. 15).
#[derive(Default)]
pub struct Rubber {
    /// Первая проба мировых координат после нажатия — якорь ПОРОГА.
    probe: Option<(f32, f32)>,
    /// Она же в экранных пикселях — для запасного порога.
    probe_px: Option<(f32, f32)>,
    /// Набор идёт: `None` — ещё клик, `Some` — уже рамка.
    mode: Option<PickMode>,
    /// Снимок выделения на старте рамки (нужен только `spmAdd`).
    base: Vec<UnitId>,
}

impl Rubber {
    /// Движение мыши с зажатой ЛКМ. `world` — точка под курсором на земле
    /// (`None` — курсор мимо земли), `base` — выделение на этот момент.
    /// Возвращает `true`, если рамка началась ИМЕННО СЕЙЧАС.
    pub fn motion(
        &mut self,
        px: (f32, f32),
        world: Option<(f32, f32)>,
        eps: f32,
        shift: bool,
        base: &[UnitId],
    ) -> bool {
        if self.mode.is_some() {
            return false; // набор уже идёт — режим не пересматривается
        }
        if self.probe_px.is_none() {
            // Первая проба: только запомнить (`onmousemove.inc:142-147`).
            self.probe_px = Some(px);
            self.probe = world;
            return false;
        }
        let started = match (self.probe, world) {
            // Мир под курсором есть с обеих сторон — порог оригинала.
            (Some(a), Some(b)) => (b.0 - a.0).abs() > eps || (b.1 - a.1).abs() > eps,
            // Мира нет хотя бы с одной стороны (курсор выше горизонта; у
            // оригинала такого случая не бывает) — запасной ЭКРАННЫЙ порог от
            // той же первой пробы. Земля, появившаяся под курсором позже,
            // становится мировым якорем для следующих кадров.
            _ => {
                if self.probe.is_none() {
                    self.probe = world;
                }
                self.probe_px
                    .is_some_and(|p| (px.0 - p.0).hypot(px.1 - p.1) > DRAG_EPS_PX)
            }
        };
        if started {
            self.mode = Some(if shift {
                PickMode::Add
            } else {
                PickMode::Replace
            });
            self.base = base.to_vec();
        }
        started
    }

    /// Режим набора, если рамка уже началась.
    pub fn mode(&self) -> Option<PickMode> {
        self.mode
    }

    /// Рамка натянута (её надо рисовать и живьём пересчитывать выделение).
    pub fn active(&self) -> bool {
        self.mode.is_some()
    }

    /// A captured or hidden unit must not be restored from the Shift-drag base.
    pub fn prune_base(&mut self, units: &[UnitView], side: u8) {
        self.base.retain(|id| {
            units
                .get(id.index as usize)
                .is_some_and(|u| u.id == *id && u.alive && !u.hidden && u.owner == side)
        });
    }

    /// Снимок выделения на старте рамки.
    pub fn base(&self) -> &[UnitId] {
        &self.base
    }
}

/// Живой набор рамкой. Пересчитывается КАЖДЫЙ кадр протяжки: движок сам зовёт
/// `OnSelection` по ходу набора (`onselection.inc:18-19`), и выделение живёт
/// вместе с рамкой, а не появляется по факту отпускания. Отпускание в
/// оригинале не набирает ничего — только `GameManagerCancelSelection`
/// (`onmousedown.inc:377-390`).
pub fn rubber_pick(
    units: &[UnitView],
    side: u8,
    quad: &[(f32, f32); 4],
    mode: PickMode,
    base: &[UnitId],
    info: PickedInfo,
) -> Vec<UnitId> {
    let picked = rect_pick(units, side, quad, info);
    match mode {
        PickMode::Replace => picked,
        // `spmAdd` не «дописывает мимо фильтра»: прежде набранное остаётся в
        // списке picked (`onmousemove.inc:156-157`) и проходит те же отсевы
        // `onselection.inc:46-53`. Значит Shift-рамка с не охраняющим внутри
        // выбрасывает охраняющих и из СТАРОГО выделения.
        PickMode::Add => merge(&keep_filtered(units, side, base, info), &picked),
    }
}

/// Прежнее выделение проходит тот же фильтр среды, что и новый набор.
fn keep_filtered(units: &[UnitView], side: u8, base: &[UnitId], info: PickedInfo) -> Vec<UnitId> {
    let mode = if info.land || info.water {
        sel_mode(info)
    } else {
        sel_mode(info_of(units, base, 0))
    };
    base.iter()
        .copied()
        .filter(|id| {
            units.get(id.index as usize).is_some_and(|u| {
                u.alive
                    && u.id == *id
                    && !u.hidden
                    && u.owner == side
                    && match mode {
                        SelMode::Water => is_water(u),
                        SelMode::Units => !is_water(u) && !(info.non_guard && u.guarding),
                        SelMode::Buildings => false,
                    }
            })
        })
        .collect()
}

/// Что делает с выделением ОДНО НАЖАТИЕ ЛКМ (`onmousedown.inc:280-357`).
#[derive(Clone, Debug, PartialEq)]
pub enum ClickResult {
    /// Не трогать выделение: Shift по уже выделенному (ветка снятия под
    /// `GetGUIShiftStateCtrl` недостижима, `:322-342`) и Shift/Ctrl по
    /// пустому месту (`:348`).
    Keep,
    /// Новый состав войск (выделенное здание при этом снимается).
    Units(Vec<UnitId>),
    /// Свои здания под курсором (войска снимаются). Список, а не одно:
    /// `onselection.inc:162-169` кладёт в `gSelectedObjects` КАЖДОЕ
    /// подходящее здание, а Ctrl+ЛКМ и двойной клик набирают все постройки
    /// того же типа в кадре. Разделение панели на «войска ИЛИ постройки»
    /// остаётся нашим (`showunitcontrol.inc:582-583`).
    Buildings(Vec<BuildingId>),
    /// Снять всё — клик по пустому без модификаторов (`:348-350`).
    Clear,
    /// То же место, но идёт протяжка ПКМ: `GameManagerCancelBrush` вместо
    /// `_control_DeselectAllUnits` — кисть гаснет, ВЫДЕЛЕНИЕ ЦЕЛО
    /// (`onmousedown.inc:351-354`).
    CancelBrush,
}

/// Выделение НА НАЖАТИИ: в оригинале одиночный клик решается в `'LButton'`
/// (`onmousedown.inc:110`, ветка `:280-357`), а `'LButtonUp'` (`:364`) только
/// закрывает набор, гасит режимы и заказывает звук — новых объектов не
/// набирает. Таблица модификаторов — спека §13.5.
///
/// `brush` — идёт ли протяжка ПКМ (`GameManagerIsBrushMode`): она перехватывает
/// единственную ветку «пусто без модификаторов» (`:351-354`).
#[allow(clippy::too_many_arguments)] // это и есть таблица «клик → результат»
pub fn click_select(
    units: &[UnitView],
    buildings: &[BuildingView],
    side: u8,
    ray: pick::Ray,
    shift: bool,
    ctrl: bool,
    double: bool,
    brush: bool,
    current: &[UnitId],
    current_buildings: &[BuildingId],
    in_view: impl Fn(f32, f32) -> bool,
) -> ClickResult {
    // Цель берётся `_control_GetUnitUnderCursor(True)` — только СВОИ объекты
    // (`onmousedown.inc:280`, фильтр `control.script:183`): враг и союзник
    // равны пустому месту.
    // Юнит и ворота берутся коробкой (`control.script:184`), остальные
    // здания пока по точке на земле того же луча.
    let Some(id) = click_pick_own(units, side, ray) else {
        return match click_pick_building(buildings, side, ray) {
            // Модификаторы над зданием работают так же, как над юнитом
            // (ветка `:281-292` спрашивает `_control_GetUnitUnderCursor`, а
            // не «юнит ли это»), поэтому таблица §4.2 переносится целиком:
            // Ctrl/двойной — все того же типа в кадре, Shift — добавление,
            // Shift по уже выделенному — ничего.
            // Shift по зданию, когда выделены ВОЙСКА, не делает ничего:
            // `_misc_AddUnitsToSelection` здание добавит (`:320-321`), но
            // следом `FilterPickedObjects` выбросит его — `bUnitExists`
            // истинен, а `selBuild` требует, чтобы юнитов не было вовсе
            // (`onselection.inc:14-16, 46-47`).
            Some(_) if shift && !current.is_empty() => ClickResult::Keep,
            Some(b) if ctrl || double => {
                let picked = match buildings.get(b.index as usize).map(|v| v.class) {
                    Some(class) => same_type_pick_buildings(buildings, side, &[class], in_view),
                    None => vec![b],
                };
                ClickResult::Buildings(if shift {
                    merge_buildings(current_buildings, &picked)
                } else {
                    picked
                })
            }
            Some(b) if shift => {
                if current_buildings.contains(&b) {
                    ClickResult::Keep
                } else {
                    ClickResult::Buildings(merge_buildings(current_buildings, &[b]))
                }
            }
            Some(b) => ClickResult::Buildings(vec![b]),
            None if shift || ctrl => ClickResult::Keep,
            // Пустое место без модификаторов: при активной кисти ПКМ
            // отменяется КИСТЬ, а выделение остаётся (`:351-354`), и только
            // без неё снимается всё (`:349-350`).
            None if brush => ClickResult::CancelBrush,
            None => ClickResult::Clear,
        };
    };
    // Ctrl+ЛКМ или двойной клик — все того же типа В КАДРЕ
    // (`_misc_SelectAllUnitsOfType(..., bOnAllMap=False, bShift)`, `:281-292`).
    if ctrl || double {
        let picked = match units.get(id.index as usize).map(|u| u.class) {
            Some(class) => same_type_pick(units, side, class, in_view),
            None => expand_squads(units, &[id]),
        };
        // Фильтр `OnSelection` проходит и здесь: у `_misc_SelectAllUnitsOfType`
        // он в хвосте (`misc.script:6598`), у Shift-добавления — в хвосте
        // `_misc_AddUnitsToSelection` (`:6469`), и оба видят ВЕСЬ набор, а не
        // только новичков. Значит Shift+Ctrl по не охраняющему выбрасывает
        // охраняющих и из прежнего выделения. Подробности — [`filter_selection`].
        let picked = if shift {
            merge(current, &picked)
        } else {
            picked
        };
        return ClickResult::Units(filter_selection(units, side, &picked));
    }
    if shift {
        // Shift по уже выделенному — ничего (`:322-342`), по невыделенному —
        // добавление (`:320-321`).
        if current.contains(&id) {
            return ClickResult::Keep;
        }
        let picked = merge(current, &expand_squads(units, &[id]));
        return ClickResult::Units(filter_selection(units, side, &picked));
    }
    // Одиночный клик расхождения не даёт (набор из одного объекта или одного
    // отряда не поднимает `nonGuard` против себя), но идёт тем же путём:
    // `_misc_SetUnitsToSelection` → `_misc_UpdateSelection` (`misc.script:6447`).
    ClickResult::Units(filter_selection(units, side, &expand_squads(units, &[id])))
}

/// Центр масс живого выделения (`_control_MoveCameraToUnitsListCenter`) —
/// точка, куда камера едет по двойному нажатию цифры группы и по Space.
pub fn center_of_mass(sel: &[UnitId], units: &[UnitView]) -> Option<(f32, f32)> {
    let (mut sx, mut sy, mut n) = (0.0f32, 0.0f32, 0u32);
    for id in sel {
        if let Some(u) = units.get(id.index as usize) {
            if u.alive && u.id == *id {
                sx += u.x;
                sy += u.y;
                n += 1;
            }
        }
    }
    (n > 0).then(|| (sx / n as f32, sy / n as f32))
}

/// Shift-добавление: объединение без дублей.
pub fn merge(a: &[UnitId], b: &[UnitId]) -> Vec<UnitId> {
    let mut out: Vec<UnitId> = a.iter().chain(b).copied().collect();
    out.sort_by_key(|id| id.index);
    out.dedup();
    out
}

/// Вычистить мёртвых и переиспользованные слоты (сменился generation).
pub fn cleanup(sel: &mut Vec<UnitId>, units: &[UnitView]) {
    sel.retain(|id| matches!(units.get(id.index as usize), Some(u) if u.alive && u.id == *id));
}

/// Выбросить из ВЫДЕЛЕНИЯ тех, кто СЕЛ ВНУТРЬ здания.
///
/// Оригинал делает ровно это: `_unit_DoHideInside` вешает на юнита
/// `visual_hide` ВМЕСТЕ с `essential_birth` (`unit.script:3092-3097`), а
/// ветка `essential_birth` снимает выделение и само право быть
/// выбранным:
///
/// ```text
/// SetGameObjectMyPlayableObject(false);
/// SetGameObjectPickedByHandle(myHnd, False);
/// gSelectedObjects.Remove(myHnd);
/// ```
///
/// (`units/unit.inc/ontagstates.inc:897-899`). Поэтому панель выделения
/// пустеет, как только крестьяне вошли в шахту.
///
/// СТРОЙ КТРЛ-ГРУППЫ этим НЕ трогается: из `gCtrlGroups` юнит
/// выпадает только СМЕРТЬЮ (`unit.script:3990-3998`), и вышедший из
/// шахты крестьянин снова берётся своим номером.
pub fn drop_hidden(sel: &mut Vec<UnitId>, units: &[UnitView]) {
    sel.retain(|id| !matches!(units.get(id.index as usize), Some(u) if u.id == *id && u.hidden));
}

/// Группы Ctrl+0..9 (индексы 0..9). Мёртвые вычищаются при выделении группы.
#[derive(Default)]
pub struct Groups {
    slots: [Vec<UnitId>; GROUPS],
    buildings: [Vec<BuildingId>; GROUPS],
}

impl Groups {
    /// Ctrl+N: запомнить текущее выделение как группу n (0..9).
    pub fn store(&mut self, n: usize, sel: &[UnitId]) {
        if n < GROUPS {
            self.slots[n] = sel.to_vec();
            self.buildings[n].clear();
        }
    }

    /// Shift+N (onshortcut.inc:757–806). Состав не фильтруем по видимости
    /// при записи, иначе вышедшие из шахты потеряют свою группу.
    pub fn append(&mut self, n: usize, units: &[UnitId], buildings: &[BuildingId]) {
        if n >= GROUPS {
            return;
        }
        let slot = &mut self.slots[n];
        let mut seen: std::collections::BTreeSet<_> =
            slot.iter().map(|id| (id.index, id.generation)).collect();
        slot.extend(
            units
                .iter()
                .copied()
                .filter(|id| seen.insert((id.index, id.generation))),
        );
        let objects = &mut self.buildings[n];
        for &id in buildings.iter().rev() {
            if !objects.contains(&id) {
                objects.push(id);
            }
        }
    }

    pub fn recall_buildings(
        &mut self,
        n: usize,
        buildings: &[BuildingView],
        side: u8,
    ) -> Vec<BuildingId> {
        let Some(slot) = self.buildings.get_mut(n) else {
            return Vec::new();
        };
        cleanup_buildings(slot, buildings);
        slot.iter()
            .rev()
            .copied()
            .filter(|id| buildings[id.index as usize].owner == side)
            .collect()
    }

    /// N: выделить группу — возвращает живой состав (и подчищает хранимый).
    pub fn recall(&mut self, n: usize, units: &[UnitView]) -> Vec<UnitId> {
        let Some(slot) = self.slots.get_mut(n) else {
            return Vec::new();
        };
        cleanup(slot, units);
        // Состав группы сидящего в шахте ПОМНИТ, а выделяет только
        // вышедших — см. [`drop_hidden`].
        let mut out = slot.clone();
        drop_hidden(&mut out, units);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Юнит в КОРИДОРЕ ВЫХОДА не берётся ни одним способом выбора: ни тычком,
    /// ни рамкой, ни «выделить всех крестьян». `gc_statetag_essential_birth`
    /// снимает его с выбора мышью целиком (`unit-birth-exit.md` §3.5), и
    /// поэтому же под ним нет кольца.
    #[test]
    fn a_newborn_in_the_gate_cannot_be_selected() {
        let mut u = uv(0, 0, 10.0, 10.0);
        u.birth = true;
        let born = [u];
        let grown = {
            let mut g = born;
            g[0].birth = false;
            g
        };
        let ray = pick::Ray::vertical((10.0, 10.0));
        assert_eq!(click_pick_own(&born, 0, ray), None, "тычок");
        assert!(
            click_pick_own(&grown, 0, ray).is_some(),
            "за воротами берётся"
        );

        let quad = [(0.0, 0.0), (20.0, 0.0), (20.0, 20.0), (0.0, 20.0)];
        let info = |us: &[UnitView]| selection_info(us, &[], &quad, &[], |_, _, _| true);
        assert!(rect_pick(&born, 0, &quad, info(&born)).is_empty(), "рамка");
        assert_eq!(rect_pick(&grown, 0, &quad, info(&grown)).len(), 1);

        assert!(
            peasants(&born, 0, false, |_| true).is_empty(),
            "«выделить всех крестьян»"
        );
        assert_eq!(peasants(&grown, 0, false, |_| true).len(), 1);
    }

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
            direct_attack: false,
            walking: false,
            carry: sim::Carry::NONE,
            weapon_slot: 0,
            work: crate::logic::WorkKind::None,
            work_beat: 0,
            work_face: None,
            idle: false,
        }
    }

    /// Туман, который ничего не скрывает (`SetFOWEnable(False)`).
    fn open() -> Fow {
        Fow::default()
    }

    /// Признаки набранного по одним юнитам — зданий в этих тестах нет.
    fn info(units: &[UnitView], quad: &[(f32, f32); 4]) -> PickedInfo {
        selection_info(units, &[], quad, &[], |_, _, _| true)
    }

    fn in_squad(mut u: UnitView, s: u16) -> UnitView {
        u.squad = Some(s);
        u
    }

    fn of_class(mut u: UnitView, c: u16) -> UnitView {
        u.class = c;
        u
    }

    /// Опция профиля `bselectallunitsonz` (`onshortcut.inc:562-596`):
    /// выключена — тип ПЕРВОГО выделенного, включена — все типы выделения без
    /// повторов, в порядке выделения.
    #[test]
    fn z_takes_one_type_or_all_selected_types() {
        let units = vec![
            of_class(uv(0, 0, 0.0, 0.0), 7),
            of_class(uv(1, 0, 1.0, 0.0), 3),
            of_class(uv(2, 0, 2.0, 0.0), 7),
            of_class(uv(3, 0, 3.0, 0.0), 9),
            of_class(uv(4, 1, 4.0, 0.0), 3),
        ];
        let sel = vec![id(0), id(1), id(2)];
        assert_eq!(same_type_classes(&units, &sel, false), vec![7]);
        assert_eq!(
            same_type_classes(&units, &sel, true),
            vec![7, 3],
            "повтор класса 7 в список не идёт второй раз"
        );
        // Выборка по набору типов берёт только СВОИХ (класс 3 у чужого — мимо).
        let picked = same_type_pick_any(&units, 0, &[7, 3], |_, _| true);
        assert_eq!(picked, vec![id(0), id(1), id(2)]);
        // Пустое и мёртвое выделение типов не даёт — Z ничего не делает.
        assert!(same_type_classes(&units, &[], true).is_empty());
        let graveyard = vec![dead(uv(0, 0, 0.0, 0.0))];
        assert!(same_type_classes(&graveyard, &[id(0)], true).is_empty());
    }

    fn dead(mut u: UnitView) -> UnitView {
        u.alive = false;
        u
    }

    fn id(index: u32) -> UnitId {
        UnitId {
            index,
            generation: 0,
        }
    }

    fn bv(index: u32, owner: u8, cx: f32, cy: f32) -> BuildingView {
        BuildingView {
            inside: Vec::new(),
            absorb_free: false,
            id: BuildingId {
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
            hp: 100,
            maxhp: 100,
            built: true,
            progress: 1.0,
            variation: 0,
            rally: (cx, cy),
            rally_set: false,
            can_rally: false,
            is_wall: false,
            gate_pick_box: None,
            pick_box: None,
        }
    }

    #[test]
    fn shift_frame_counts_each_live_slot_once_before_building_threshold() {
        let quad = [(0., 0.), (2., 0.), (2., 2.), (0., 2.)];
        let mut units: Vec<_> = (0..1003).map(|i| guard(uv(i, 0, 10., 10.))).collect();
        units[0].id.generation = 10;
        units[1].x = 1.;
        units[1].y = 1.;
        units[1000].birth = true;
        units[1000].guarding = false;
        units[1001].alive = false;
        units[1001].guarding = false;
        units[1002].owner = 1;
        units[1002].guarding = false;
        let mut base: Vec<_> = (0..1002).rev().map(id).collect();
        base.extend([id(1), id(u32::MAX)]);
        let buildings = [bv(0, 1, 1., 1.)];
        // 999 уникальных охраняющих и чужая постройка. Слот 0 переиспользован.
        let info = selection_info(&units, &buildings, &quad, &base, |_, _, _| true);
        assert!(info.building && info.land && !info.non_guard);
        base.extend([units[0].id, id(0)]);
        let info = selection_info(&units, &buildings, &quad, &base, |_, _, _| true);
        assert!(info.non_guard && !info.building);
        let info = selection_info(&units, &[], &quad, &base, |_, _, _| true);
        assert!(!info.non_guard);
        // Чужой не охраняющий влияет на фильтр и в малой рамке.
        units[1002].x = 1.;
        units[1002].y = 1.;
        let info = selection_info(&units, &[], &quad, &[id(2)], |_, _, _| true);
        assert!(info.non_guard);
        assert!(rubber_pick(&units, 0, &quad, PickMode::Add, &[id(2)], info).is_empty());
    }

    /// §16 п. 13: порог ПОКООРДИНАТНЫЙ, мировой, и отсчитывается от первой
    /// пробы ПОСЛЕ нажатия, а не от точки нажатия
    /// (`onmousemove.inc:142-147`, условие `:152`).
    #[test]
    fn rubber_threshold_is_per_axis_from_first_probe() {
        let mut r = Rubber::default();
        // Первое движение только запоминает точку: рамки нет, как бы далеко
        // курсор ни уехал от места нажатия.
        assert!(!r.motion(
            (100.0, 100.0),
            Some((10.0, 10.0)),
            DRAG_EPS_WORLD,
            false,
            &[]
        ));
        assert!(!r.active());
        // 0.004 по X и 0.004 по Z: покоординатно порога нет, хотя ДЛИНА
        // вектора (0.00566) его уже превысила бы.
        assert!(!r.motion(
            (101.0, 101.0),
            Some((10.004, 10.004)),
            DRAG_EPS_WORLD,
            false,
            &[]
        ));
        assert!(!r.active());
        // 0.006 по одной оси — старт.
        assert!(r.motion(
            (102.0, 100.0),
            Some((10.006, 10.0)),
            DRAG_EPS_WORLD,
            false,
            &[]
        ));
        assert!(r.active());
        // Повторные движения старт не «переоткрывают».
        assert!(!r.motion(
            (150.0, 150.0),
            Some((11.0, 11.0)),
            DRAG_EPS_WORLD,
            false,
            &[]
        ));
    }

    /// Режим набора выбирается ОДИН раз на старте рамки
    /// (`onmousemove.inc:156-162`): отпущенный посреди протяжки Shift его не
    /// меняет, снимок выделения для `spmAdd` тоже остаётся стартовым.
    /// Ctrl в выборе режима не участвует вовсе — снимающей рамки нет.
    #[test]
    fn rubber_mode_is_chosen_once_at_start() {
        let mut r = Rubber::default();
        r.motion((0.0, 0.0), Some((0.0, 0.0)), DRAG_EPS_WORLD, true, &[id(1)]);
        assert!(r.motion((1.0, 0.0), Some((1.0, 0.0)), DRAG_EPS_WORLD, true, &[id(1)]));
        assert_eq!(r.mode(), Some(PickMode::Add));
        assert_eq!(r.base(), &[id(1)]);
        assert!(!r.motion((2.0, 0.0), Some((2.0, 0.0)), DRAG_EPS_WORLD, false, &[]));
        assert_eq!(r.mode(), Some(PickMode::Add), "Shift отпустили — поздно");
        assert_eq!(r.base(), &[id(1)]);
    }

    /// §16 п. 12: рамка живая. Юнит входит в выделение, пока он внутри, и
    /// выпадает, как только рамка ушла, — отпускание кнопки ничего не решает.
    /// §16 п. 15: Shift-протяжка добавляет к прежнему выделению.
    #[test]
    fn rubber_pick_is_live_and_add_keeps_previous() {
        let units = [uv(0, 0, 1.0, 1.0), uv(1, 0, 5.0, 5.0)];
        let over = [(0.0, 0.0), (2.0, 0.0), (2.0, 2.0), (0.0, 2.0)];
        let away = [(8.0, 8.0), (9.0, 8.0), (9.0, 9.0), (8.0, 9.0)];
        assert_eq!(
            rubber_pick(
                &units,
                0,
                &over,
                PickMode::Replace,
                &[],
                info(&units, &over)
            ),
            vec![id(0)]
        );
        assert_eq!(
            rubber_pick(
                &units,
                0,
                &away,
                PickMode::Replace,
                &[],
                info(&units, &away)
            ),
            Vec::new(),
            "рамка уехала — юнит выпал ещё до отпускания"
        );
        assert_eq!(
            rubber_pick(
                &units,
                0,
                &away,
                PickMode::Add,
                &[id(1)],
                info(&units, &away)
            ),
            vec![id(1)],
            "Shift-рамка не теряет прежнее выделение"
        );
        assert_eq!(
            rubber_pick(
                &units,
                0,
                &over,
                PickMode::Add,
                &[id(1)],
                info(&units, &over)
            ),
            vec![id(0), id(1)]
        );
    }

    /// Таблица §13.5 «клик → результат», решаемая НА НАЖАТИИ
    /// (`onmousedown.inc:280-357`).
    #[test]
    fn click_table_is_resolved_on_press() {
        let mut a = uv(0, 0, 1.0, 1.0);
        a.class = 2;
        let mut b = uv(1, 0, 4.0, 4.0); // тот же тип, в кадре
        b.class = 2;
        let mut c = uv(2, 0, 7.0, 7.0); // тот же тип, ВНЕ кадра
        c.class = 2;
        let enemy = uv(3, 1, 20.0, 20.0);
        let units = [a, b, c, enemy];
        let blds = [bv(0, 0, 30.0, 30.0), bv(1, 1, 40.0, 40.0)];
        let frame = |x: f32, _y: f32| x < 5.0;
        let click = |at: (f32, f32), shift, ctrl, double, cur: &[UnitId]| {
            click_select(
                &units,
                &blds,
                0,
                pick::Ray::vertical(at),
                shift,
                ctrl,
                double,
                false,
                cur,
                &[],
                frame,
            )
        };
        let own = (1.0, 1.0);
        // ЛКМ по своему — замена выделения.
        assert_eq!(
            click(own, false, false, false, &[id(1)]),
            ClickResult::Units(vec![id(0)])
        );
        // Shift по невыделенному — добавление; по уже выделенному — ничего.
        assert_eq!(
            click(own, true, false, false, &[id(1)]),
            ClickResult::Units(vec![id(0), id(1)])
        );
        assert_eq!(click(own, true, false, false, &[id(0)]), ClickResult::Keep);
        // Ctrl+ЛКМ и двойной клик — все того же типа В КАДРЕ (не по карте).
        let in_frame = ClickResult::Units(vec![id(0), id(1)]);
        assert_eq!(click(own, false, true, false, &[]), in_frame);
        assert_eq!(click(own, false, false, true, &[]), in_frame);
        // Ctrl+Shift — то же с добавлением.
        assert_eq!(
            click(own, true, true, false, &[id(2)]),
            ClickResult::Units(vec![id(0), id(1), id(2)])
        );
        // Пустое место: без модификаторов снимает всё, с Shift/Ctrl — ничего.
        let empty = (50.0, 50.0);
        assert_eq!(
            click(empty, false, false, false, &[id(0)]),
            ClickResult::Clear
        );
        assert_eq!(
            click(empty, true, false, false, &[id(0)]),
            ClickResult::Keep
        );
        assert_eq!(
            click(empty, false, true, false, &[id(0)]),
            ClickResult::Keep
        );
        // Враг равен пустому месту (`control.script:183`).
        assert_eq!(
            click((20.0, 20.0), false, false, false, &[id(0)]),
            ClickResult::Clear
        );
        // Своё здание выделяется, чужое — нет.
        assert_eq!(
            click((30.0, 30.0), false, false, false, &[]),
            ClickResult::Buildings(vec![BuildingId {
                index: 0,
                generation: 0
            }])
        );
        assert_eq!(
            click((40.0, 40.0), false, false, false, &[]),
            ClickResult::Clear
        );
    }

    /// Здания выделяются ГРУППОЙ, как в оригинале: `gSelectedObjects` держит
    /// все подходящие постройки (`onselection.inc:162-169`), а модификаторы
    /// клика над зданием те же, что над юнитом (`onmousedown.inc:281-292,
    /// 320-321`) — Ctrl/двойной берут все того же типа в кадре, Shift
    /// добавляет, Shift по уже выделенному не делает ничего.
    #[test]
    fn buildings_are_selected_as_a_group() {
        let units: [UnitView; 0] = [];
        let mut a = bv(0, 0, 2.0, 2.0);
        a.class = 5;
        let mut b = bv(1, 0, 6.0, 2.0); // тот же тип, в кадре
        b.class = 5;
        let mut far = bv(2, 0, 30.0, 2.0); // тот же тип, ВНЕ кадра
        far.class = 5;
        let mut other = bv(3, 0, 2.0, 6.0); // другой тип
        other.class = 7;
        let enemy = bv(4, 1, 10.0, 10.0);
        let blds = [a, b, far, other, enemy];
        let frame = |x: f32, _y: f32| x < 10.0;
        let bid = |i: u32| BuildingId {
            index: i,
            generation: 0,
        };
        let mixed = [bid(3), bid(0), bid(1)];
        let first = same_type_building_classes(&blds, &mixed, false);
        assert_eq!(first, [7]);
        assert_eq!(
            same_type_pick_buildings(&blds, 0, &first, |_, _| true),
            [bid(3)]
        );
        let all = same_type_building_classes(&blds, &mixed, true);
        assert_eq!(all, [7, 5]);
        assert_eq!(
            same_type_pick_buildings(&blds, 0, &all, frame),
            [bid(0), bid(1), bid(3)]
        );
        let click = |at: (f32, f32), shift, ctrl, double, cur: &[BuildingId]| {
            click_select(
                &units,
                &blds,
                0,
                pick::Ray::vertical(at),
                shift,
                ctrl,
                double,
                false,
                &[],
                cur,
                frame,
            )
        };
        // Одиночный клик — ровно одно здание.
        assert_eq!(
            click((2.0, 2.0), false, false, false, &[]),
            ClickResult::Buildings(vec![bid(0)])
        );
        // Ctrl и двойной — все постройки того же типа В КАДРЕ.
        let in_frame = ClickResult::Buildings(vec![bid(0), bid(1)]);
        assert_eq!(click((2.0, 2.0), false, true, false, &[]), in_frame);
        assert_eq!(click((2.0, 2.0), false, false, true, &[]), in_frame);
        // Shift добавляет к уже выделенным.
        assert_eq!(
            click((2.0, 6.0), true, false, false, &[bid(0)]),
            ClickResult::Buildings(vec![bid(0), bid(3)])
        );
        // Shift по уже выделенному — ничего (ветка снятия недостижима).
        assert_eq!(
            click((2.0, 2.0), true, false, false, &[bid(0)]),
            ClickResult::Keep
        );
        // Ctrl+Shift — все того же типа В КАДРЕ с добавлением.
        assert_eq!(
            click((2.0, 2.0), true, true, false, &[bid(3)]),
            ClickResult::Buildings(vec![bid(3), bid(0), bid(1)])
        );
        // Чужое здание в выборку не попадает.
        assert_eq!(
            click((10.0, 10.0), false, false, false, &[]),
            ClickResult::Clear
        );
    }

    #[test]
    fn rapid_clicks_on_different_buildings_replace_selection() {
        // Два здания одного типа и владельца.
        let buildings = [bv(0, 0, 2., 2.), bv(1, 0, 8., 2.)];
        let mut previous = None;
        let mut selected = Vec::new();
        let mut press = |x, now, ctrl: bool| {
            let ray = pick::Ray::vertical((x, 2.));
            let target = (!ctrl)
                .then(|| click_target(&[], &buildings, 0, ray))
                .flatten();
            let double = world_double(&mut previous, target, now);
            let ClickResult::Buildings(ids) = click_select(
                &[],
                &buildings,
                0,
                ray,
                false,
                ctrl,
                double,
                false,
                &[],
                &selected,
                |_, _| true,
            ) else {
                panic!("expected buildings");
            };
            selected = ids.clone();
            ids
        };
        assert_eq!(press(2., 1., true).len(), 2);
        assert_eq!(press(2., 1.05, false), vec![buildings[0].id]);
        assert_eq!(press(8., 1.1, false), vec![buildings[1].id]);
        assert_eq!(press(2., 1.2, false), vec![buildings[0].id]);
        assert_eq!(press(2., 1.3, false).len(), 2);
        assert_eq!(press(2., 1.4, false), vec![buildings[0].id]);
    }

    #[test]
    fn overlapping_gate_and_wall_choose_nearest_completed_anchor() {
        let mut gate = bv(0, 0, 4.0, 4.0);
        gate.is_wall = true;
        gate.gate_pick_box = pick::GatePickBox::new("eursga", 14);
        let mut wall = bv(1, 0, 6.0, 4.0);
        wall.is_wall = true;
        let ray = pick::Ray::vertical((5.75, 4.0));
        let wall_id = wall.id;
        for buildings in [[gate.clone(), wall.clone()], [wall, gate]] {
            assert_eq!(click_pick_building(&buildings, 0, ray), Some(wall_id));
            assert_eq!(
                click_target(&[], &buildings, 0, ray),
                Some(ClickTarget::Building(wall_id))
            );
            assert_eq!(
                click_select(
                    &[],
                    &buildings,
                    0,
                    ray,
                    false,
                    false,
                    false,
                    false,
                    &[],
                    &[],
                    |_, _| true,
                ),
                ClickResult::Buildings(vec![wall_id])
            );
        }
    }

    /// Shift по зданию при ВЫДЕЛЕННЫХ ВОЙСКАХ не делает ничего: добавленное
    /// здание тут же выбрасывает фильтр, потому что `bUnitExists` истинен
    /// (`onselection.inc:14-16, 46-47`). Без Shift то же место заменяет
    /// выделение на здание — там войска сняты ещё до фильтра.
    #[test]
    fn shift_over_a_building_is_ignored_while_units_are_selected() {
        let units = [uv(0, 0, 30.0, 30.0)];
        let mut b = bv(0, 0, 2.0, 2.0);
        b.class = 5;
        let blds = [b];
        let frame = |_x: f32, _y: f32| true;
        let bid = BuildingId {
            index: 0,
            generation: 0,
        };
        let click = |shift, ctrl, cur: &[UnitId]| {
            click_select(
                &units,
                &blds,
                0,
                pick::Ray::vertical((2.0, 2.0)),
                shift,
                ctrl,
                false,
                false,
                cur,
                &[],
                frame,
            )
        };
        assert_eq!(click(true, false, &[id(0)]), ClickResult::Keep);
        assert_eq!(click(true, true, &[id(0)]), ClickResult::Keep);
        assert_eq!(
            click(false, false, &[id(0)]),
            ClickResult::Buildings(vec![bid])
        );
        assert_eq!(
            click(false, true, &[id(0)]),
            ClickResult::Buildings(vec![bid])
        );
    }

    /// Рамка набирает ЗДАНИЯ — свои, живые, по центру футпринта
    /// (`onselection.inc:162-169`); чужие и мёртвые отсекаются
    /// (`:43`, `TObj.pl = myPlInd`).
    #[test]
    fn frame_takes_own_buildings_by_footprint_center() {
        let mut dead = bv(2, 0, 4.0, 4.0);
        dead.alive = false;
        let blds = [bv(0, 0, 2.0, 2.0), bv(1, 1, 3.0, 3.0), dead];
        let quad = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
        let got = rect_pick_buildings(&blds, 0, &quad);
        assert_eq!(got.len(), 1, "своё живое: {got:?}");
        assert_eq!(got[0].index, 0);
        // Рамка мимо — пусто.
        let away = [(50.0, 50.0), (60.0, 50.0), (60.0, 60.0), (50.0, 60.0)];
        assert!(rect_pick_buildings(&blds, 0, &away).is_empty());
    }

    /// §13.9: клик по пустому месту ПРИ АКТИВНОЙ кисти ПКМ отменяет кисть, а
    /// выделение не трогает (`onmousedown.inc:351-354`); без кисти та же точка
    /// снимает всё (`:349-350`). Ветка одна — «пусто и без модификаторов»:
    /// клик по своему юниту кисть не перехватывает.
    #[test]
    fn empty_click_cancels_brush_instead_of_deselecting() {
        let units = [uv(0, 0, 1.0, 1.0)];
        let blds: [BuildingView; 0] = [];
        let frame = |_x: f32, _y: f32| true;
        let click = |at, shift, ctrl, brush, cur: &[UnitId]| {
            click_select(
                &units,
                &blds,
                0,
                pick::Ray::vertical(at),
                shift,
                ctrl,
                false,
                brush,
                cur,
                &[],
                frame,
            )
        };
        let empty = (50.0, 50.0);
        let cur = [id(0)];
        assert_eq!(
            click(empty, false, false, true, &cur),
            ClickResult::CancelBrush
        );
        assert_eq!(click(empty, false, false, false, &cur), ClickResult::Clear);
        // Shift/Ctrl по пустому и без кисти ничего не делали — не делают и с
        // ней (у оригинала ветка кисти живёт ВНУТРИ «без модификаторов»).
        assert_eq!(click(empty, true, false, true, &cur), ClickResult::Keep);
        // Свой юнит под курсором — обычная замена выделения, кисть ни при чём.
        assert_eq!(
            click((1.0, 1.0), false, false, true, &[]),
            ClickResult::Units(vec![id(0)])
        );
    }

    /// Запасной ЭКРАННЫЙ порог обязан работать в том единственном случае, ради
    /// которого написан: курсор ни разу не спроецировался на землю (смотрим
    /// выше горизонта), мировых координат нет — рамка тянется по экрану.
    #[test]
    fn screen_fallback_starts_when_ground_is_missing() {
        let mut r = Rubber::default();
        assert!(!r.motion((100.0, 100.0), None, DRAG_EPS_WORLD, false, &[]));
        assert!(
            !r.motion((102.0, 100.0), None, DRAG_EPS_WORLD, false, &[]),
            "2 px — меньше запасного порога"
        );
        assert!(r.motion((104.0, 100.0), None, DRAG_EPS_WORLD, false, &[]));
        assert_eq!(r.mode(), Some(PickMode::Replace));
    }

    /// §16 п. 14: окно двойного клика — `KeyDoubleDelay = 0.5` c
    /// (`menu.cfg:33`), без допуска по смещению курсора.
    #[test]
    fn double_click_window_is_half_a_second() {
        assert!(is_double(Some(1.0), 1.45));
        assert!(!is_double(Some(1.0), 1.55));
        assert!(!is_double(None, 1.0), "первый клик двойным не бывает");
    }

    #[test]
    fn click_picks_nearest_within_radius() {
        let units = [uv(0, 0, 0.0, 0.0), uv(1, 0, 0.3, 0.0), uv(2, 0, 5.0, 5.0)];
        // Между 0 и 1, чуть ближе к 1.
        assert_eq!(
            click_pick_own(&units, 0, pick::Ray::vertical((0.17, 0.0))),
            Some(id(1))
        );
        // Далеко от всех — пусто (радиус пика ~0.35).
        assert_eq!(
            click_pick_own(&units, 0, pick::Ray::vertical((2.0, 2.0))),
            None
        );
        // Чужих не выделяем; врага пик находит.
        assert_eq!(
            click_pick_own(&units, 1, pick::Ray::vertical((0.0, 0.0))),
            None
        );
        assert_eq!(
            click_pick_enemy(&units, 1, pick::Ray::vertical((0.0, 0.0)), &open()),
            Some(id(0))
        );
    }

    /// Клик берёт коробку СВОЕГО класса, а не эталонную на всех: у пушки она
    /// шире по краям и ниже по верху (`objects/units/cannon.prop:49-54`).
    #[test]
    fn click_uses_the_class_box_of_the_unit() {
        let cannon = pick::hit_box_from_aabb([-0.35, 0.1, -0.35], [0.35, 0.6, 0.35], true);
        let mut units = [uv(0, 0, 0.0, 0.0), uv(1, 0, 10.0, 0.0)];
        units[0].class = 1;
        units[0].pick_box = cannon;

        // Край лафета в 0.3 тайла: по пушке клик проходит...
        assert_eq!(
            click_pick_own(&units, 0, pick::Ray::vertical((0.3, 0.0))),
            Some(id(0))
        );
        // ...а по пехотинцу с эталонной коробкой (±0.25) — нет.
        assert_eq!(
            click_pick_own(&units, 0, pick::Ray::vertical((10.3, 0.0))),
            None
        );

        // Верх силуэта на 0.8 тайла: пехота ловится, пушка — уже нет.
        let over = |x: f32| pick::Ray::new((x, 1.0, -4.0), (x, 16.0));
        assert_eq!(click_pick_own(&units, 0, over(10.0)), Some(id(1)));
        assert_eq!(click_pick_own(&units, 0, over(0.0)), None);
    }

    /// Сторож: путь клика обязан спрашивать коробку у ВЗГЛЯДА. Вернуть сюда
    /// эталонную константу — значит молча отобрать у артиллерии её края
    /// и подарить лишнюю высоту. Комментарии режутся ДО поиска.
    #[test]
    fn click_takes_the_box_from_the_view_not_from_a_constant() {
        let src = include_str!("select.rs").replace("\r\n", "\n");
        let code = src.split("#[cfg(test)]").next().expect("код до тестов");
        let code: String = code
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            code.contains("u.pick_box.hits("),
            "пик обязан идти классовой коробкой взгляда (control.script:184)"
        );
        assert!(
            !code.contains("UNIT_MIN") && !code.contains("UNIT_MAX"),
            "эталонная константа вернулась в путь клика — артиллерия снова \
             кликается коробкой пехоты"
        );
    }

    /// Туман выключен — пик работает как раньше; туман включён и враг в
    /// неразведанном — цели нет вовсе.
    #[test]
    fn fog_nullifies_pick_under_cursor() {
        let units = [uv(0, 1, 0.0, 0.0), uv(1, 1, 0.25, 0.0)];
        let mut fow = Fow::new(64.0, 64.0);
        fow.recompute([]); // всё неразведано
        assert_eq!(
            click_pick_enemy(&units, 0, pick::Ray::vertical((0.0, 0.0)), &fow),
            None
        );
        assert_eq!(
            click_pick_any(&units, pick::Ray::vertical((0.0, 0.0)), &fow),
            None
        );
        fow.recompute([crate::logic::fow::Source {
            x: 0.0,
            y: 0.0,
            dov: 20,
        }]);
        assert_eq!(
            click_pick_enemy(&units, 0, pick::Ray::vertical((0.0, 0.0)), &fow),
            Some(id(0))
        );
        assert_eq!(
            click_pick_any(&units, pick::Ray::vertical((0.0, 0.0)), &fow),
            Some(id(0))
        );
    }

    #[test]
    fn fog_hidden_unit_does_not_mask_visible_pick() {
        let units = [uv(0, 1, 11.9, 10.0), uv(1, 1, 12.05, 10.0)];
        let mut fow = Fow::new(64.0, 64.0);
        fow.recompute([crate::logic::fow::Source {
            x: 10.0,
            y: 10.0,
            dov: 1,
        }]);
        assert!(fow.is_visible(units[0].x, units[0].y));
        assert!(!fow.is_visible(units[1].x, units[1].y));
        let ray = pick::Ray::vertical((12.02, 10.0));
        for views in [&units[..1], &units[..]] {
            assert_eq!(click_pick_enemy(views, 0, ray, &fow), Some(id(0)));
            assert_eq!(click_pick_any(views, ray, &fow), Some(id(0)));
        }
        fow.set_enabled(false);
        assert_eq!(click_pick_enemy(&units, 0, ray, &fow), Some(id(1)));
        assert_eq!(click_pick_any(&units, ray, &fow), Some(id(1)));
    }

    #[test]
    fn click_picks_own_building_by_footprint() {
        let mk = |index: u32, owner: u8, cx: f32, cy: f32| BuildingView {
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
            hp: 100,
            maxhp: 100,
            built: true,
            progress: 1.0,
            variation: 0,
            rally: (cx, cy),
            rally_set: false,
            can_rally: false,
            is_wall: false,
            gate_pick_box: None,
            pick_box: None,
        };
        let blds = [mk(0, 0, 10.0, 10.0), mk(1, 1, 20.0, 20.0)];
        assert_eq!(
            click_pick_building(&blds, 0, pick::Ray::vertical((10.9, 9.2))).map(|b| b.index),
            Some(0)
        );
        assert_eq!(
            click_pick_building(&blds, 0, pick::Ray::vertical((12.5, 10.0))),
            None
        );
        assert_eq!(
            click_pick_building(&blds, 0, pick::Ray::vertical((20.0, 20.0))),
            None,
            "чужое"
        );
    }

    #[test]
    fn click_ignores_dead() {
        let units = [dead(uv(0, 0, 0.0, 0.0)), uv(1, 0, 0.1, 0.0)];
        assert_eq!(
            click_pick_own(&units, 0, pick::Ray::vertical((0.0, 0.0))),
            Some(id(1))
        );
    }

    fn inside(mut u: UnitView) -> UnitView {
        u.hidden = true;
        u
    }

    /// Сидящий в шахте под курсор не попадает: вход снимает с него
    /// и видимость, и коллизию (`units/unit.inc/ontagstates.inc:861-862`), а
    /// выбор под курсором требует обоих (`control.script:181`).
    #[test]
    fn click_ignores_a_unit_inside_a_building() {
        let units = [inside(uv(0, 0, 0.0, 0.0)), uv(1, 0, 0.1, 0.0)];
        assert_eq!(
            click_pick_own(&units, 0, pick::Ray::vertical((0.0, 0.0))),
            Some(id(1)),
            "тычок в шахтёра берёт соседа, а не его"
        );
        let only = [inside(uv(0, 0, 0.0, 0.0))];
        assert_eq!(
            click_pick_own(&only, 0, pick::Ray::vertical((0.0, 0.0))),
            None,
            "больше взять некого — пусто"
        );
    }

    /// Вошёл в шахту — выпал из ВЫДЕЛЕНИЯ (`gSelectedObjects.Remove`,
    /// `units/unit.inc/ontagstates.inc:899`), но НЕ из ктрл-группы: из
    /// `gCtrlGroups` уносит только смерть (`unit.script:3990-3998`).
    #[test]
    fn entering_a_building_drops_the_unit_from_the_selection_but_not_from_a_group() {
        let mut units = vec![uv(0, 0, 0.0, 0.0), uv(1, 0, 1.0, 0.0)];
        let mut g = Groups::default();
        g.store(0, &[id(0), id(1)]);

        let mut sel = vec![id(0), id(1)];
        units[1] = inside(units[1]);
        drop_hidden(&mut sel, &units);
        assert_eq!(sel, vec![id(0)], "сидящий ушёл из выделения");
        assert_eq!(g.recall(0, &units), vec![id(0)], "и группой не выделяется");

        // Вышел обратно — группа помнит его тем же номером.
        units[1].hidden = false;
        assert_eq!(g.recall(0, &units), vec![id(0), id(1)]);

        // Смерть — дело другое: из группы вычищается навсегда.
        units[1] = dead(units[1]);
        assert_eq!(g.recall(0, &units), vec![id(0)]);
        units[1].alive = true;
        assert_eq!(g.recall(0, &units), vec![id(0)]);
    }

    #[test]
    fn squad_expands_from_single_soldier() {
        let units = [
            in_squad(uv(0, 0, 0.0, 0.0), 7),
            in_squad(uv(1, 0, 1.0, 0.0), 7),
            dead(in_squad(uv(2, 0, 2.0, 0.0), 7)),
            uv(3, 0, 3.0, 0.0),
            in_squad(uv(4, 0, 4.0, 0.0), 8),
        ];
        // Клик по солдату отряда 7 → весь живой отряд 7, без чужих отрядов.
        assert_eq!(expand_squads(&units, &[id(0)]), vec![id(0), id(1)]);
        // Смесь: одиночка + солдат отряда.
        assert_eq!(
            expand_squads(&units, &[id(3), id(1)]),
            vec![id(0), id(1), id(3)]
        );
    }

    #[test]
    fn rect_takes_own_and_whole_squads() {
        let units = [
            in_squad(uv(0, 0, 1.0, 1.0), 3),
            in_squad(uv(1, 0, 9.0, 9.0), 3), // вне рамки, но отряд попал
            uv(2, 0, 2.0, 2.0),
            uv(3, 1, 1.5, 1.5), // враг в рамке — не выделяется
            uv(4, 0, 9.0, 1.0), // свой вне рамки
        ];
        let quad = [(0.0, 0.0), (3.0, 0.0), (3.0, 3.0), (0.0, 3.0)];
        let got = rect_pick(&units, 0, &quad, info(&units, &quad));
        assert_eq!(got, vec![id(0), id(1), id(2)]);
    }

    #[test]
    fn quad_containment_any_winding() {
        let q = [(0.0, 0.0), (2.0, 0.0), (2.0, 2.0), (0.0, 2.0)];
        let r = [(0.0, 0.0), (0.0, 2.0), (2.0, 2.0), (2.0, 0.0)];
        assert!(point_in_quad(&q, (1.0, 1.0)));
        assert!(point_in_quad(&r, (1.0, 1.0)));
        assert!(!point_in_quad(&q, (3.0, 1.0)));
        assert!(!point_in_quad(&r, (-0.1, 1.0)));
    }

    #[test]
    fn same_type_filters_by_class_owner_and_view() {
        let mut a = uv(0, 0, 1.0, 1.0);
        a.class = 2;
        let mut b = uv(1, 0, 50.0, 50.0); // тот же тип, но вне кадра
        b.class = 2;
        let mut enemy = uv(2, 1, 1.0, 1.0); // чужой того же типа
        enemy.class = 2;
        let mut other = uv(3, 0, 1.0, 1.0); // свой, другой тип
        other.class = 5;
        let mut hidden = uv(4, 0, 1.0, 1.0);
        hidden.class = 2;
        hidden.hidden = true;
        let units = [a, b, enemy, other, hidden];
        // В кадре (x < 10): только свой юнит класса 2 в кадре.
        let frame = |x: f32, _y: f32| x < 10.0;
        assert_eq!(same_type_pick(&units, 0, 2, frame), vec![id(0)]);
        // По всей карте: оба свои класса 2.
        assert_eq!(
            same_type_pick(&units, 0, 2, |_, _| true),
            vec![id(0), id(1)]
        );
    }

    #[test]
    fn center_of_mass_of_live_selection() {
        let units = [
            uv(0, 0, 0.0, 0.0),
            uv(1, 0, 4.0, 2.0),
            dead(uv(2, 0, 100.0, 100.0)),
        ];
        assert_eq!(
            center_of_mass(&[id(0), id(1), id(2)], &units),
            Some((2.0, 1.0)),
            "мёртвый не входит в центр"
        );
        assert_eq!(center_of_mass(&[], &units), None);
    }

    #[test]
    fn merge_is_shift_add_without_dupes() {
        let a = vec![id(1), id(3)];
        let b = vec![id(2), id(3)];
        assert_eq!(merge(&a, &b), vec![id(1), id(2), id(3)]);
    }

    #[test]
    fn cleanup_drops_dead_and_reused_slots() {
        let units = [
            uv(0, 0, 0.0, 0.0),
            dead(uv(1, 0, 0.0, 0.0)),
            UnitView {
                id: UnitId {
                    index: 2,
                    generation: 5,
                },
                ..uv(2, 0, 0.0, 0.0)
            },
        ];
        let mut sel = vec![id(0), id(1), id(2)]; // id(2) — старое поколение
        cleanup(&mut sel, &units);
        assert_eq!(sel, vec![id(0)]);
    }

    /// `Ctrl+B` берёт ВСЕ свои живые здания и ничего чужого
    /// (`_control_SelectAllUnits(True, False)`, control.script:26-73).
    #[test]
    fn all_buildings_takes_own_and_alive() {
        let mut bs = vec![
            bv(0, 0, 10.0, 10.0),
            bv(1, 1, 20.0, 20.0), // чужое
            bv(2, 0, 30.0, 30.0),
            bv(3, 0, 40.0, 40.0),
        ];
        bs[3].alive = false;
        let got = all_buildings(&bs, 0);
        assert_eq!(got, vec![bs[0].id, bs[2].id]);
        assert!(all_buildings(&bs, 2).is_empty(), "у чужой стороны — пусто");
    }

    /// `Ctrl+\`` — все крестьяне, `Ctrl+P`/`` ` `` — только простаивающие
    /// (control.script:104-140 против :422-485). Разница ровно в одном флаге
    /// [`UnitView::idle`]; сидящий в шахте не попадает ни туда, ни туда
    /// (`gc_statetag_visual_none`, :214, :448).
    #[test]
    fn peasants_selection_splits_idle_from_all() {
        const PEASANT: u16 = 3;
        let peasant = |c: u16| c == PEASANT;
        let mut us = vec![
            uv(0, 0, 1.0, 1.0), // крестьянин, простаивает
            uv(1, 0, 2.0, 2.0), // крестьянин, работает
            uv(2, 0, 3.0, 3.0), // крестьянин в шахте
            uv(3, 0, 4.0, 4.0), // мушкетёр
            uv(4, 1, 5.0, 5.0), // чужой крестьянин
        ];
        for u in [0usize, 1, 2, 4] {
            us[u].class = PEASANT;
        }
        us[0].idle = true;
        us[2].idle = true;
        us[2].hidden = true;
        us[4].idle = true;

        let all = peasants(&us, 0, false, peasant);
        assert_eq!(all, vec![us[0].id, us[1].id], "чужой и сидящий не в счёт");
        let idle = peasants(&us, 0, true, peasant);
        assert_eq!(idle, vec![us[0].id], "работающий крестьянин не простаивает");
    }

    /// `Ctrl+M` — свои достроенные шахты с недобором: `inside + reserved <
    /// peasantabsorber` (control.script:503-513). Мельница под условие не
    /// подходит, хотя вместимость у неё есть, — оригинал сравнивает `usage`.
    #[test]
    fn idle_mines_are_own_built_and_undermanned() {
        use sim::building::{BuildingClass, Footprint};
        let mut mine = BuildingClass::simple("eurgol", 1000, Footprint::rect(3, 3));
        mine.usage = sim::building::USAGE_MINE;
        mine.peasant_absorber = 2;
        let mut mill = BuildingClass::simple("eurmil", 1000, Footprint::rect(3, 3));
        mill.peasant_absorber = 5; // вместимость есть, usage — не шахта
        let mut w = sim::World::new(2, sim::Map::open(64, 64), Vec::new())
            .with_building_classes(vec![mine, mill]);
        let at = |x: i32, y: i32| sim::V2::new(sim::Fx::from_num(x), sim::Fx::from_num(y));
        let full = w.place_building_forced(0, 0, at(10, 10)).expect("шахта");
        let free = w.place_building_forced(0, 0, at(20, 20)).expect("шахта");
        let alien = w.place_building_forced(1, 0, at(30, 30)).expect("шахта");
        let _mill = w.place_building_forced(0, 1, at(40, 40)).expect("мельница");
        // Полная шахта: два места, два сидящих.
        w.buildings[full.index as usize].inside = vec![
            sim::UnitId {
                index: 0,
                generation: 0,
            },
            sim::UnitId {
                index: 1,
                generation: 0,
            },
        ];
        // Недобор ровно в одну душу.
        w.buildings[free.index as usize].inside = vec![sim::UnitId {
            index: 2,
            generation: 0,
        }];

        assert_eq!(idle_mines(&w, 0), vec![free], "полная и мельница не в счёт");
        assert_eq!(idle_mines(&w, 1), vec![alien], "у соседа своя пустая шахта");
        // Фундамент шахты не выбирается: условие `TObj.bbuilt` (:503).
        w.buildings[free.index as usize].built = false;
        assert!(
            idle_mines(&w, 0).is_empty(),
            "фундамент — не шахта с недобором"
        );
    }

    #[test]
    fn groups_store_recall_and_purge_dead() {
        let mut units = vec![uv(0, 0, 0.0, 0.0), uv(1, 0, 1.0, 0.0)];
        let mut g = Groups::default();
        g.store(0, &[id(0), id(1)]);
        assert_eq!(g.recall(0, &units), vec![id(0), id(1)]);
        units[1] = dead(units[1]);
        assert_eq!(g.recall(0, &units), vec![id(0)], "мёртвый вычищен");
        assert_eq!(g.recall(5, &units), Vec::new(), "пустая группа — пусто");
    }

    fn guard(mut u: UnitView) -> UnitView {
        u.guarding = true;
        u
    }

    /// `bNonGuardExists` (`control.script:398-399`) + `onselection.inc:52-53`:
    /// попал в рамку хоть один НЕ охраняющий сухопутный — все охраняющие из
    /// выделения вылетают. Одни охраняющие — остаются все.
    #[test]
    fn a_single_non_guard_throws_every_guard_out_of_the_frame() {
        let quad = [(0.0, 0.0), (6.0, 0.0), (6.0, 6.0), (0.0, 6.0)];
        let mixed = [
            guard(uv(0, 0, 1.0, 1.0)),
            guard(uv(1, 0, 2.0, 2.0)),
            uv(2, 0, 3.0, 3.0),
        ];
        assert_eq!(
            rect_pick(&mixed, 0, &quad, info(&mixed, &quad)),
            vec![id(2)],
            "один не охраняющий выбрасывает обоих охраняющих"
        );
        let all_guard = [guard(uv(0, 0, 1.0, 1.0)), guard(uv(1, 0, 2.0, 2.0))];
        assert_eq!(
            rect_pick(&all_guard, 0, &quad, info(&all_guard, &quad)),
            vec![id(0), id(1)],
            "охраняющие попали одни — остаются"
        );
    }

    /// `_control_GetSelectionInfo` считает признаки БЕЗ проверки владельца
    /// (`control.script:382-406`), а своих отбирает уже фильтр
    /// (`onselection.inc:43`). Отсюда два наблюдаемых следствия ЧУЖОГО юнита
    /// в рамке: он выбрасывает мои охраняющие войска и вытесняет мои здания.
    #[test]
    fn a_foreign_soldier_in_the_frame_decides_for_my_selection() {
        let quad = [(0.0, 0.0), (6.0, 0.0), (6.0, 6.0), (0.0, 6.0)];
        // Враг не охраняет — `non_guard`, значит мой охраняющий вылетает,
        // а сам враг в выделение не попадает: остаётся ПУСТО.
        let units = [guard(uv(0, 0, 1.0, 1.0)), uv(1, 1, 2.0, 2.0)];
        let i = selection_info(&units, &[], &quad, &[], |_, _, _| true);
        assert!(i.land && i.non_guard, "признаки считаются и по чужим");
        assert_eq!(rect_pick(&units, 0, &quad, i), Vec::new());
        // Вражеский солдат + МОЁ здание: `lUnit` поднят, значит режим —
        // «юниты», и здания не набираются вовсе.
        let blds = [bv(0, 0, 3.0, 3.0)];
        // Индекс в `id` = позиция в списке: [`info_of`] смотрит набор по
        // индексам, как и весь снимок (`logic::view_units` нумерует слоты).
        let enemy = [uv(0, 1, 2.0, 2.0)];
        let i = selection_info(&enemy, &blds, &quad, &[], |_, _, _| true);
        assert_eq!(sel_mode(i), SelMode::Units, "юниты вытесняют здания");
        // Без чужого юнита та же рамка отдаёт здание.
        let i = selection_info(&[], &blds, &quad, &[], |_, _, _| true);
        assert_eq!(sel_mode(i), SelMode::Buildings);
        assert_eq!(rect_pick_buildings(&blds, 0, &quad), vec![blds[0].id]);
    }

    #[test]
    fn fog_hidden_units_do_not_change_frame_selection() {
        let quad = [(0.0, 0.0), (60.0, 0.0), (60.0, 60.0), (0.0, 60.0)];
        let units = [guard(uv(0, 0, 1.0, 1.0)), uv(1, 1, 40.0, 40.0)];
        let enemy = [uv(0, 1, 40.0, 40.0)];
        let blds = [bv(0, 0, 3.0, 3.0)];
        let mut fow = Fow::new(64.0, 64.0);
        fow.recompute([crate::logic::fow::Source {
            x: 1.0,
            y: 1.0,
            dov: 10,
        }]);
        let visible = |owner, x, y| owner == 0 || fow.is_visible(x, y);
        assert!(visible(0, 1.0, 1.0));
        assert!(!visible(1, 40.0, 40.0));
        for views in [&units[..1], &units[..]] {
            let info = selection_info(views, &[], &quad, &[], visible);
            assert_eq!(rect_pick(views, 0, &quad, info), vec![id(0)]);
            let info = selection_info(views, &[], &quad, &[id(0)], visible);
            assert_eq!(
                rubber_pick(views, 0, &quad, PickMode::Add, &[id(0)], info),
                vec![id(0)]
            );
        }
        for views in [&[][..], &enemy[..]] {
            let info = selection_info(views, &blds, &quad, &[], visible);
            assert_eq!(sel_mode(info), SelMode::Buildings);
        }
        fow.recompute([
            crate::logic::fow::Source {
                x: 1.0,
                y: 1.0,
                dov: 10,
            },
            crate::logic::fow::Source {
                x: 40.0,
                y: 40.0,
                dov: 10,
            },
        ]);
        let visible = |owner, x, y| owner == 0 || fow.is_visible(x, y);
        assert!(visible(1, 40.0, 40.0));
        let info = selection_info(&units, &[], &quad, &[], visible);
        assert!(rect_pick(&units, 0, &quad, info).is_empty());
        let info = selection_info(&enemy, &blds, &quad, &[], visible);
        assert_eq!(sel_mode(info), SelMode::Units);
    }

    #[test]
    fn fog_invisible_unit_in_lit_cell_does_not_change_frame_info() {
        let quad = [(0., 0.), (20., 0.), (20., 20.), (0., 20.)];
        let mut units = [guard(uv(0, 0, 1., 1.)), uv(1, 1, 2., 2.)];
        let visible = |_, _, _| true;
        let absent = selection_info(&units[..1], &[], &quad, &[], visible);
        units[1].hidden = true;
        let hidden = selection_info(&units, &[], &quad, &[], visible);
        assert_eq!(hidden, absent);
        assert_eq!(rect_pick(&units, 0, &quad, hidden), vec![id(0)]);
        units[1].owner = 0;
        assert_eq!(rect_pick(&units, 0, &quad, hidden), vec![id(0)]);
        units[1].owner = 1;
        units[1].hidden = false;
        let shown = selection_info(&units, &[], &quad, &[], visible);
        assert!(shown.non_guard);
        assert!(rect_pick(&units, 0, &quad, shown).is_empty());
    }

    #[test]
    fn fog_hidden_building_does_not_cross_rational_limit() {
        let quad = [(0.0, 0.0), (60.0, 0.0), (60.0, 60.0), (0.0, 60.0)];
        let units: Vec<_> = (0..RATIONAL_LIMIT as u32)
            .map(|i| guard(uv(i, 0, 1.0, 1.0)))
            .collect();
        let blds = [bv(0, 1, 40.0, 40.0)];
        let mut fow = Fow::new(64.0, 64.0);
        fow.recompute([crate::logic::fow::Source {
            x: 1.0,
            y: 1.0,
            dov: 10,
        }]);
        let visible = |owner, x, y| owner == 0 || fow.is_visible(x, y);
        for buildings in [&[][..], &blds[..]] {
            let info = selection_info(&units, buildings, &quad, &[], visible);
            assert_eq!(rect_pick(&units, 0, &quad, info).len(), RATIONAL_LIMIT);
        }
        fow.set_enabled(false);
        let info = selection_info(&units, &blds, &quad, &[], |_, x, y| fow.is_visible(x, y));
        assert!(rect_pick(&units, 0, &quad, info).is_empty());
    }

    /// Отсев охраняющих стоит ВЫШЕ ветки отряда (`:52-53` против `:64-99`), а
    /// ветка отряда помечает picked ВЕСЬ отряд (`:94-97`). Значит охраняющий
    /// боец возвращается в выделение вместе с не охраняющим однополчанином —
    /// и не возвращается, если на охране весь отряд.
    #[test]
    fn a_squad_comes_back_whole_through_its_non_guarding_member() {
        let quad = [(0.0, 0.0), (6.0, 0.0), (6.0, 6.0), (0.0, 6.0)];
        let mixed = [
            in_squad(guard(uv(0, 0, 1.0, 1.0)), 7),
            in_squad(uv(1, 0, 2.0, 2.0), 7),
        ];
        assert_eq!(
            rect_pick(&mixed, 0, &quad, info(&mixed, &quad)),
            vec![id(0), id(1)],
            "однополчанин без охраны тянет отряд целиком"
        );
        let whole = [
            in_squad(guard(uv(0, 0, 1.0, 1.0)), 7),
            in_squad(guard(uv(1, 0, 2.0, 2.0)), 7),
            uv(2, 0, 3.0, 3.0),
        ];
        assert_eq!(
            rect_pick(&whole, 0, &quad, info(&whole, &quad)),
            vec![id(2)],
            "весь отряд на охране — рядом стоящий одиночка выбрасывает его"
        );
    }

    /// «Рациональная оптимизация» `control.script:371-378`: больше
    /// [`RATIONAL_LIMIT`] набранных — сразу «сухопутные, есть не охраняющие»,
    /// без прохода по списку. Наблюдаемо: рамка на тысячу с лишним
    /// ОХРАНЯЮЩИХ юнитов оставляет выделение пустым.
    #[test]
    fn above_a_thousand_picked_the_check_is_skipped() {
        assert_eq!(RATIONAL_LIMIT, 1000, "control.script:373");
        let quad = [(0.0, 0.0), (600.0, 0.0), (600.0, 600.0), (0.0, 600.0)];
        let many: Vec<UnitView> = (0..=RATIONAL_LIMIT as u32)
            .map(|i| guard(uv(i, 0, (i % 500) as f32, (i / 500) as f32)))
            .collect();
        assert_eq!(many.len(), RATIONAL_LIMIT + 1);
        let i = selection_info(&many, &[], &quad, &[], |_, _, _| true);
        assert_eq!(
            i,
            PickedInfo {
                land: true,
                non_guard: true,
                building: false,
                water: false,
            },
            "проход пропущен — признаки взяты константами"
        );
        assert!(
            rect_pick(&many, 0, &quad, i).is_empty(),
            "мнимый «не охраняющий» выбрасывает всех охраняющих"
        );
        // Ровно предел — честный проход, и он не находит не охраняющих
        // (индексы в `id` = позиции в списке, иначе [`expand_squads`] не
        // сойдётся сам с собой).
        let ok: Vec<UnitView> = (0..RATIONAL_LIMIT as u32)
            .map(|i| guard(uv(i, 0, (i % 500) as f32, (i / 500) as f32)))
            .collect();
        let i = selection_info(&ok, &[], &quad, &[], |_, _, _| true);
        assert!(i.land && !i.non_guard, "тысяча ровно — предел не перейдён");
        assert_eq!(rect_pick(&ok, 0, &quad, i).len(), ok.len());
    }

    /// `spmAdd` (`onmousemove.inc:156-157`) держит прежде набранное в списке
    /// picked, и фильтр обходит его целиком (`onselection.inc:37`). Значит
    /// Shift-рамка — не «дописать мимо правил»: не охраняющий с любой стороны
    /// выбрасывает охраняющих и из СТАРОГО выделения.
    #[test]
    fn shift_frame_re_filters_the_previous_selection() {
        // Охраняющий уже выделен и стоит ВНЕ новой рамки; в рамку попал
        // не охраняющий — прежний охраняющий обязан вылететь.
        let units = [guard(uv(0, 0, 9.0, 9.0)), uv(1, 0, 1.0, 1.0)];
        let quad = [(0.0, 0.0), (3.0, 0.0), (3.0, 3.0), (0.0, 3.0)];
        let base = [id(0)];
        let i = selection_info(&units, &[], &quad, &base, |_, _, _| true);
        assert!(i.non_guard, "не охраняющий из рамки поднимает признак");
        assert_eq!(
            rubber_pick(&units, 0, &quad, PickMode::Add, &base, i),
            vec![id(1)],
            "прежний охраняющий переоценён фильтром и выпал"
        );
        // Зеркально: не охраняющий лежит в ПРЕЖНЕМ выделении, а в рамку попал
        // охраняющий — признак берётся и с прежних, значит новый не войдёт.
        let units = [uv(0, 0, 9.0, 9.0), guard(uv(1, 0, 1.0, 1.0))];
        let base = [id(0)];
        let i = selection_info(&units, &[], &quad, &base, |_, _, _| true);
        assert!(i.non_guard, "признак считается и по прежде набранным");
        assert_eq!(
            rubber_pick(&units, 0, &quad, PickMode::Add, &base, i),
            vec![id(0)],
            "охраняющий в Shift-рамку не добавился"
        );
        // А без не охраняющих обе стороны целы.
        let units = [guard(uv(0, 0, 9.0, 9.0)), guard(uv(1, 0, 1.0, 1.0))];
        let i = selection_info(&units, &[], &quad, &base, |_, _, _| true);
        assert!(!i.non_guard);
        assert_eq!(
            rubber_pick(&units, 0, &quad, PickMode::Add, &base, i),
            vec![id(0), id(1)]
        );
    }

    /// Фильтр `OnSelection` — не привилегия рамки. Пути, собирающие выделение
    /// руками, заканчиваются `_misc_UpdateSelection` (`misc.script:6447`,
    /// `:6469`, `:6598`, `control.script:150`, `:484`), а та зовёт фильтр
    /// живой строкой (`misc.script:6372`). Сторож держит три таких пути:
    /// Ctrl+ЛКМ (`_misc_SelectAllUnitsOfType`), вызов группы и выборку
    /// крестьян.
    #[test]
    fn hand_made_selections_go_through_the_same_filter() {
        let all = |_: f32, _: f32| true;
        // Ctrl+ЛКМ по однотипным: двое охраняют, один нет — остаётся один.
        let units = [
            guard(of_class(uv(0, 0, 1.0, 1.0), 5)),
            guard(of_class(uv(1, 0, 2.0, 2.0), 5)),
            of_class(uv(2, 0, 3.0, 3.0), 5),
        ];
        assert_eq!(
            same_type_pick(&units, 0, 5, all),
            vec![id(2)],
            "не охраняющий однотипный выбрасывает охраняющих из выборки"
        );
        // Все на охране — выборка целая.
        let guards = [
            guard(of_class(uv(0, 0, 1.0, 1.0), 5)),
            guard(of_class(uv(1, 0, 2.0, 2.0), 5)),
        ];
        assert_eq!(same_type_pick(&guards, 0, 5, all), vec![id(0), id(1)]);

        // Вызов группы: состав фильтруется тем же [`filter_selection`].
        assert_eq!(
            filter_selection(&units, 0, &[id(0), id(1), id(2)]),
            vec![id(2)],
            "группа со смешанной охраной отдаёт только не охраняющих"
        );
        assert_eq!(
            filter_selection(&units, 0, &[id(0), id(1)]),
            vec![id(0), id(1)],
            "в группе одни охраняющие — она цела"
        );

        // Крестьяне: тот же фильтр в хвосте `_control_SelectAllPeasants`.
        let peas = [
            guard(of_class(uv(0, 0, 1.0, 1.0), 3)),
            of_class(uv(1, 0, 2.0, 2.0), 3),
        ];
        assert_eq!(
            peasants(&peas, 0, false, |c| c == 3),
            vec![id(1)],
            "охраняющий крестьянин вылетает при не охраняющем соседе"
        );
    }

    /// Одиночный клик расхождения не даёт — набор из одного объекта или
    /// одного ОТРЯДА не поднимает `nonGuard` против себя, — а отряд со
    /// смешанной охраной возвращается целым: ветка `:64-99` метит picked всех
    /// (`:94-97`) уже после отсева `:52-53`.
    #[test]
    fn a_single_click_never_loses_its_own_target() {
        let lone = [guard(uv(0, 0, 1.0, 1.0))];
        assert_eq!(
            click_select(
                &lone,
                &[],
                0,
                pick::Ray::vertical((1.0, 1.0)),
                false,
                false,
                false,
                false,
                &[],
                &[],
                |_, _| true
            ),
            ClickResult::Units(vec![id(0)]),
            "клик по охраняющему выделяет его"
        );
        let squad = [
            in_squad(guard(uv(0, 0, 1.0, 1.0)), 4),
            in_squad(uv(1, 0, 1.5, 1.5), 4),
        ];
        assert_eq!(
            click_select(
                &squad,
                &[],
                0,
                pick::Ray::vertical((1.0, 1.0)),
                false,
                false,
                false,
                false,
                &[],
                &[],
                |_, _| true
            ),
            ClickResult::Units(vec![id(0), id(1)]),
            "отряд со смешанной охраной выделяется целиком"
        );
    }
}
