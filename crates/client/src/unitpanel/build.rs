//! Сборка кадра панели из мира: выделение → левый блок и сетка клеток
//! (найм, апгрейды, строи офицера, постройки крестьянина).

use super::*;
use hotkeys::form_kinds;

/// Классы выделения: (класс, сколько, представитель) в порядке появления —
/// порядок детерминирован обходом выделения, а не HashMap.
///
/// Это `gSelection[cid][id]` (`showunitcontrol.inc:364-386`), набираемый по
/// `gSelectedObjects`, — а туда бойцы отрядов НЕ попадают вовсе:
/// `onselection.inc:64` `if TObj(pObj).squad >= 0` уводит их в ветку отряда
/// (`:88` `fSelected`, `:90` `gSelectedSquads.AddPointer`), а
/// `gSelectedObjects.Add` стоит в `else` (`:121-137`, вызов `:135`). У нас
/// `sel.current` держит самих бойцов ([`client::logic::select::expand_squads`]),
/// поэтому отсев — здесь: отряд в списке типов представлен ОДНОЙ клеткой
/// ([`squad_slots`]), а не тремя видами (кирпич N-C78).
pub(super) fn selection_types(sel: &[UnitId], game: &Game) -> Vec<(u16, i64, UnitId)> {
    let mut out: Vec<(u16, i64, UnitId)> = Vec::new();
    for id in sel {
        let Some(u) = game.units.get(id.index as usize) else {
            continue;
        };
        if !u.alive || u.id != *id || u.squad.is_some() {
            continue;
        }
        match out.iter_mut().find(|(c, _, _)| *c == u.class) {
            Some((_, n, _)) => *n += 1,
            None => out.push((u.class, 1, *id)),
        }
    }
    out
}

/// Выделенный отряд глазами панели — строка `gSelectedSquads` /
/// `TSquad.fSelected` (`onselection.inc:88-90`, classes.script:844).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SelectedSquad {
    /// Номер отряда в списке ИГРОКА `gPlayer[plInd].squads` — тот самый `i`
    /// цикла `:937`, из которого тег `cBaseTagSelectSquad + i` (`:960`) и
    /// подпись `i+1` (`:967`). У оригинала распущенный отряд из списка
    /// УДАЛЯЕТСЯ (`TPlayer.RemoveSquad`, classes.script:3767
    /// `self.squads.Delete(sqInd)`), поэтому это ранг среди ЖИВЫХ отрядов
    /// владельца по порядку [`sim::World::squads`], а не индекс слота.
    pub(super) index: usize,
    /// Индекс в [`sim::World::squads`] — ключ клетки и команды.
    pub(super) squad: u16,
    /// `_unit_GetSquadUnit` (unit.script:9940-9946): ПОСЛЕДНИЙ юнит списка
    /// отряда. Список оригинала начинается офицером и барабанщиком
    /// (`_unit_GetSquadUnitCount` проверяет `Get(0)` и `Get(1)`,
    /// unit.script:10215-10222), значит последний — рядовой.
    pub(super) rep: UnitId,
    pub(super) class: u16,
    /// `_unit_GetSquadUnitCount` (unit.script:10215-10222): длина списка минус
    /// офицер и барабанщик, то есть живые РЯДОВЫЕ.
    pub(super) count: i64,
}

/// Выделенные отряды в порядке `gPlayer[plInd].squads` (`:937`).
///
/// «Выделен» — в `sel` есть хоть один его юнит: [`expand_squads`] кладёт в
/// выделение отряд целиком, так что это то же самое, что `fSelected`
/// (тем же правилом живёт [`client::logic::killcount::selection_kills`]).
/// Обходятся отряды ВЛАДЕЛЬЦА `side`: `plInd` оригинала — сторона игрока, а
/// чужие в выделение и не попадают.
///
/// Представитель — последний живой рядовой; без рядовых (`Get(GetCount-1)`
/// упирается в командиров) — барабанщик, затем офицер: список оригинала
/// `[officer, drummer, soldiers…]`, у нас те же три поля порознь.
///
/// [`expand_squads`]: client::logic::select::expand_squads
pub(super) fn selected_squads(w: &sim::World, sel: &[UnitId], side: u8) -> Vec<SelectedSquad> {
    let mut out = Vec::new();
    if sel.is_empty() || w.squads.is_empty() {
        return out;
    }
    // Индекс в панели зависит от ранга всех живых своих отрядов. Отмечаем
    // членов одним проходом, но выдаём отряды в прежнем порядке мира.
    let mut selected = vec![false; w.squads.len()];
    for id in sel {
        if let Some(slot) = w.unit(*id).and_then(|u| u.squad) {
            if let Some(mark) = selected.get_mut(usize::from(slot)) {
                *mark = true;
            }
        }
    }
    let mut index = 0usize;
    for (ind, sq) in w.squads.iter().enumerate() {
        if !sq.alive || sq.owner != side {
            continue;
        }
        let i = index;
        index += 1;
        let ind = ind as u16;
        if !selected[usize::from(ind)] {
            continue;
        }
        // `:316-317`: мёртвый представитель — отряд в панель не попадает.
        let Some(rep) = squad_rep(w, sq) else {
            continue;
        };
        let Some(u) = w.unit(rep) else {
            continue;
        };
        out.push(SelectedSquad {
            index: i,
            squad: ind,
            rep,
            class: u.class,
            count: i64::from(sq.base_units_alive(w)),
        });
    }
    out
}

/// `_unit_GetSquadUnit` (unit.script:9940-9946) — `TSquad.Get(GetCount-1)`,
/// последний ЖИВОЙ юнит списка отряда; см. [`SelectedSquad::rep`].
pub(super) fn squad_rep(w: &sim::World, sq: &sim::squad::Squad) -> Option<UnitId> {
    let alive = |id: &UnitId| w.unit(*id).is_some();
    sq.soldiers
        .iter()
        .rev()
        .copied()
        .find(alive)
        .or_else(|| sq.drummer.filter(alive))
        .or_else(|| sq.officer.filter(alive))
}

/// Клетки выделенных отрядов — НАЧАЛО списка типов (`showunitcontrol.inc:937-975`).
///
/// Раскладка та же, что у типов: `x = ind mod cMaxControlBtnCount`,
/// `y = ind div …` (`:948-949`), обрыв на третьем ряду (`:951`). Счётчик
/// `ind` (`:934`) ОДИН на оба цикла — клетки отрядов съедают его начало, и
/// типы (`:978+`) продолжают с [`Vec::len`] этого списка (см.
/// [`type_list_model`], параметр `first`).
///
/// В клетке: рамка и иконка ПРЕДСТАВИТЕЛЯ (`:952-956`), подсказка — его имя
/// (`:958-959`), число рядовых сверху слева (`:962`, тот же `_gui_CreateText`
/// белым `cFont`, что у типов на `:1001`) и номер `i+1` снизу справа с тенью
/// (`:967-968`, [`Slot::number`]).
pub(super) fn squad_slots(
    w: &sim::World,
    squads: &[SelectedSquad],
    atlas: &HudAtlasRes,
    max_columns: usize,
) -> Vec<Slot> {
    let mut slots = Vec::new();
    for (ind, sq) in squads.iter().enumerate() {
        let gy = ind / max_columns;
        if gy >= MAX_ROWS {
            break;
        }
        let sid = w
            .classes
            .get(sq.class as usize)
            .map(|c| c.sid.as_str())
            .unwrap_or("");
        slots.push(Slot {
            gx: (ind % max_columns) as i8,
            gy: gy as u8,
            icon: atlas.icon_material(sid, false),
            action: SlotAction::SelectSquad(sq.squad),
            blend: 1.0,
            dim: 1.0,
            level: 0,
            picked: false,
            queue: (None, 0, 0),
            count: sq.count,
            number: sq.index as i32 + 1,
            enabled: true,
        });
    }
    slots
}

/// Типы ВЫДЕЛЕННЫХ ЗДАНИЙ: ((cid, класс), сколько, представитель типа) в порядке
/// набора. Аналог `gSelection[cid][id].count` (`showunitcontrol.inc:379`) — по
/// нему считается `bmorethenonetype` (`:388-389`) и число в левом блоке
/// (`:718`).
pub(super) fn building_types(
    sel: &[BuildingId],
    w: &sim::World,
) -> Vec<((u8, u16), i64, BuildingId)> {
    let mut out = Vec::new();
    for id in sel {
        let Some(b) = w.building(*id) else {
            continue;
        };
        let key = (b.cid, b.class);
        match out.iter_mut().find(|(c, _, _)| *c == key) {
            Some((_, n, _)) => *n += 1,
            None => out.push((key, 1, *id)),
        }
    }
    out
}

/// Представитель выделенных построек — тот, чьи портрет, hp, сетка найма и
/// апгрейдов попадут в панель.
///
/// Приоритет ПЕРВЫЙ — `freeGoHnd` (`showunitcontrol.inc:476`): список
/// обходится С КОНЦА (`for i := gSelectedObjects.GetCount-1 downto 0`, `:364`),
/// и побеждает первый встреченный в этом обходе — то есть ПОСЛЕДНИЙ в списке
/// выделения, — который достроен и не занят апгрейдом.
///
/// Приоритет ВТОРОЙ — ПЕРВЫЙ ЖИВОЙ объект списка, а не `freeGoHndTemp`
/// (`:479`) и не `freeGoHndAny` (`:482`), как кажется по одному только
/// `:551-559`. Разбор: `:551` `if (freeGoHnd<>0) then goHnd := freeGoHnd`,
/// а ветка `else` стои́т под сторожем `:554 if (goHnd=0)` — и к этому моменту
/// `goHnd` уже НЕ ноль, потому что `:245-257` (обход `gSelectedObjects`
/// ВПЕРЁД с `break` по первому живому) заполнил его до всех этих расчётов.
/// Значит `freeGoHndTemp`/`freeGoHndAny` достижимы только когда живых в
/// выделении нет вовсе, а видимое поведение — «первый живой из списка».
/// Разница заметна на выделении из одних недостроев (или зданий под
/// апгрейдом): панель показывает hp и прогресс ПЕРВОГО, а не последнего.
pub(super) fn building_rep(w: &sim::World, sel: &[BuildingId]) -> Option<BuildingId> {
    let mut free = None;
    for id in sel.iter().rev() {
        let Some(b) = w.building(*id) else {
            continue;
        };
        if b.built && b.upgrade.is_none() && free.is_none() {
            free = Some(*id);
        }
    }
    // `:245-257` — первый живой в порядке списка; `World::building` сам
    // отсеивает мёртвых и переиспользованные слоты.
    free.or_else(|| sel.iter().copied().find(|id| w.building(*id).is_some()))
}

/// Индекс класса здания по sid ГЛАЗАМИ нации `cid`: национальный вариант,
/// если у этой нации свои числа, иначе общий (`classgen::building_index_for`).
///
/// Нацию учитывать обязательно: один и тот же sid живёт в справочнике дважды —
/// у украинского `ukrwwa` 2500 hp и 12 дерева (`unit.script:2289, 2292`)
/// против 1500 и 10 у остальных 22 наций (`:2287, 2290`). Поиск «первый по
/// sid» отдавал бы Украине чужой класс — чужие числа и чужой меш.
pub(super) fn building_class(w: &sim::World, sid: &str, cid: u8) -> Option<u16> {
    // Тело — в `logic::buildplace`: тем же поиском подменяется класс шахты по
    // типу залежи под курсором (`onmousedown.inc:229-231`).
    client::logic::buildplace::class_by_sid(w, sid, cid)
}

/// Хватает ли на постройку (цена с надбавкой по числу уже имеющихся).
pub(super) fn can_afford_building(w: &sim::World, owner: u8, class: u16) -> bool {
    let cost = sim::construction::building_cost(w, owner, class);
    let bank = w.resources(owner);
    bank.iter()
        .zip(cost.iter())
        .all(|(have, need)| have >= need)
}

/// Исход гейта «взять класс в режим постановки»: две проверки оригинала,
/// стоящие ПЕРЕД созданием призрака (`eventunitcontrol.inc:477` и `:483`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PickGate {
    /// `checkresult <> ok` — обработчик не делает НИЧЕГО: ни призрака, ни
    /// сообщения, ни отмены УЖЕ висящего призрака (`:477`, ветки `else` нет).
    Denied,
    /// Класс доступен, но на цену не хватает (`_unit_CanApplyCostByID`,
    /// `:483`): призрак не создаётся, а висевший к этому моменту уже погашен
    /// на `:479-480`. Взамен оригинал пишет в ленту «Недостаточно ресурсов: …»
    /// (`:501-507`) — это делает [`click`] через [`LogRes::not_enough_res`]
    /// (лента: `docs/spec/log-messages.md`, кирпич N-C10).
    NoCost,
    /// Можно брать: `checkresult = ok` и запаса хватает.
    Ok,
}

/// Вердикт для клетки постройки — ровно пара проверок оригинала и в том же
/// порядке: сперва доступность класса, потом цена.
pub(super) fn pick_gate(w: &sim::World, side: u8, class: u16) -> PickGate {
    if !sim::access::construct_access(w, side, class).is_ok() {
        return PickGate::Denied;
    }
    if !can_afford_building(w, side, class) {
        return PickGate::NoCost;
    }
    PickGate::Ok
}

/// Снять режим постановки — `_misc_GUICancelBuilding(True, False)` оригинала
/// (`bResetCID = False`: нация призрака сохраняется, у нас её и нет).
pub(super) fn cancel_placing(res: &mut PanelRes) {
    res.placing = None;
    res.wall = None;
}

/// Взять класс сетки в режим постановки. Один порядок обслуживает ОБА входа
/// оригинала — клик по клетке (`eventunitcontrol.inc:471-510`) и горячую
/// клавишу (`onshortcut.inc:270-298`), а `from_hotkey` кодирует единственную
/// наблюдаемую асимметрию между ними: хоткей гасит текущий призрак ДО
/// проверки доступности (`:272-273`), клик — только внутри ветки «доступно»
/// (`:479-480`). То есть с призраком казармы в руке хоткей недоступного здания
/// оставит курсор пустым, а клик по недоступной иконке — не изменит ничего.
///
/// `lmb` у хоткея всегда истинно: правой кнопки у него нет. У клика ложное
/// `lmb` — это ПКМ, и она заканчивает работу сразу после отмены (`:481`):
/// ПКМ по ДОСТУПНОЙ иконке снимает режим, ПКМ по недоступной не делает
/// ничего.
///
/// Тумблера «клик включил — клик выключил» в оригинале нет: повторный клик по
/// той же клетке уничтожает призрак (`:479-480`) и тут же создаёт новый
/// (`:490`), то есть режим продолжается. У нас тумблер был (клик по уже
/// выбранной клетке гасил режим) — снят решением владельца от 15.08 «повторить
/// оригинал»; выходы из режима те же три, что у него: ПКМ по иконке, ПКМ по
/// земле и Escape.
///
/// Клавиатурного входа в постройку у клиента пока НЕТ (хоткеи `build|<маска>`
/// не разобраны: три постройки делят клавишу `N`, а `P` спорит с палитрой
/// редактора), поэтому ветка `from_hotkey` сейчас живёт только под тестами —
/// это долг записи `client.build-panel`, а не мёртвый код.
pub(super) fn pick_building(
    res: &mut PanelRes,
    gate: PickGate,
    class: u16,
    wall: bool,
    lmb: bool,
    from_hotkey: bool,
) {
    if from_hotkey {
        cancel_placing(res); // onshortcut.inc:272-273 — ДО проверки
    }
    if gate == PickGate::Denied {
        return; // eventunitcontrol.inc:477 — молча ничего
    }
    cancel_placing(res); // :479-480
    if !lmb {
        return; // :481 — ПКМ дальше не идёт
    }
    if gate == PickGate::NoCost {
        return; // :483 → :501-507 — вместо призрака сообщение ленты
    }
    if wall {
        // Стена ведёт не одно здание, а ЛОМАНУЮ (`SetWallBuildMode`, :495-496).
        res.wall = Some(WallDraft::new(class));
    } else {
        res.placing = Some(class);
    }
}

/// Нажатие клавиши постройки: маска записи → призрак в руке.
///
/// Тело ветки `build` оригинала (`onshortcut.inc:248-298`) без Bevy — чтобы
/// «клавиша S даёт призрак конюшни» проверялось тестом, а не глазом. Возврат
/// — класс и вердикт гейта: отказ по цене системе нужно ещё написать в ленту
/// (`:293-297`), остальное уже сделано здесь.
///
/// `None` — ветка вышла молча: маска не разрешилась в класс ядра либо такой
/// клетки нет в сетке (нет сетки построек вовсе или выбранный объект этого не
/// строит, `:237`, `:270`).
pub(super) fn build_press(
    w: &sim::World,
    side: u8,
    cid: u8,
    mask: &str,
    res: &mut PanelRes,
) -> Option<(u16, PickGate)> {
    let sid = client::logic::hotkeys::build_sid(mask, sim::nation::COUNTRY_SIDS[cid as usize]);
    let class = building_class(w, &sid, cid)?;
    let wall = res.build_slot(class)?;
    let gate = pick_gate(w, side, class);
    // `lmb = true`, `from_hotkey = true`: правой кнопки у клавиши нет, а
    // призрак она гасит ДО проверки доступа (`:272-273`).
    pick_building(res, gate, class, wall, true, true);
    Some((class, gate))
}

/// Множитель яркости иконки под чёрными масками оригинала. Маска — спрайт
/// `gc_gui_material_black` поверх клетки с `UserBlend`, то есть результат
/// `icon·(1−blend)`; масок может быть ДВЕ (`:1971-1973` и `:1978-1980`), и
/// тогда они перемножаются, а маска требований слабеет до
/// [`ALPHA_BLACK_MASK_BUSY`].
pub(super) fn dim_of(reqs_not_ok: bool, busy: bool) -> f32 {
    let mut f = 1.0;
    if busy {
        f *= 1.0 - ALPHA_BLACK_MASK;
    }
    if reqs_not_ok {
        f *= 1.0
            - if busy {
                ALPHA_BLACK_MASK_BUSY
            } else {
                ALPHA_BLACK_MASK
            };
    }
    f
}

/// Затемнение слота ПРОИЗВОДСТВА по вердикту ядра (`:1309-1312, 1385-1395`):
/// (множитель альфы иконки, множитель яркости под маской).
pub(super) fn slot_shade(access: Access, afford: bool) -> (f32, f32) {
    if access.is_ok() {
        (if afford { 1.0 } else { ALPHA_NO_RES }, 1.0)
    } else {
        (1.0, dim_of(true, false))
    }
}

/// Нация, чью таблицу `fixedproduce` показывать для объекта `sid`. У оригинала
/// это `TObj(pobj).cid` — нация самого объекта; в ядре нации у юнита нет,
/// поэтому берём нацию игрока, а если она этот sid не производит (редактор
/// умеет ставить чужих крестьян) — первую из релизных, которая производит.
pub(super) fn producer_nation(res: &mut PanelRes, player_cid: u8, sid: &str) -> Option<u8> {
    if res.nation_of(player_cid).produce_of(sid).is_some() {
        return Some(player_cid);
    }
    (0..sim::nation::MAX_COUNTRY_COUNT_RELEASE)
        .find(|c| res.nation_of(*c).produce_of(sid).is_some())
}

/// Сетка построек крестьянина (`bshowproduce`, `:1206-1407`). Слоты — из
/// справочника нации (`country.script:2925-2952`), доступность — из ядра.
#[allow(clippy::too_many_arguments)] // сетке нужны мир, нация, атлас и режимы
pub(super) fn peasant_slots(
    w: &sim::World,
    side: u8,
    unit_sid: &str,
    res: &mut PanelRes,
    atlas: &HudAtlasRes,
    placing: Option<u16>,
    wall_class: Option<u16>,
) -> Vec<Slot> {
    let Some(cid) = producer_nation(res, w.player(side).nation, unit_sid) else {
        return Vec::new();
    };
    let nation = res.nation_of(cid);
    let build = match nation.produce_of(unit_sid) {
        Some(fp) => fp.build.clone(),
        None => return Vec::new(),
    };
    // `bEnabled` — членский флаг нации (player.script:349, ветка `notenabled`).
    // У ЗДАНИЙ ядро его не хранит (см. `access::construct_access`: в
    // country.script все постройки добавлены с `enabled = True`), но в сетке он
    // необходим: три стены `eurswa`/`turswa`/`russwa` сидят в одной клетке
    // (4,2) (country.script:2948-2950), и без фильтра они наложились бы друг на
    // друга. Членом нации из них является ровно одна (country.script:2874-2884).
    let enabled: Vec<bool> = build.iter().map(|ps| nation.is_enabled(&ps.sid)).collect();
    let mut out = Vec::new();
    for (ps, enabled) in build.iter().zip(enabled) {
        if !enabled {
            continue;
        }
        let Some(class) = building_class(w, &ps.sid, cid) else {
            continue; // класса ещё нет в ядре — слота нет
        };
        let access = sim::access::construct_access(w, side, class);
        // notenabled / lockcount / hide иконку не рисуют вовсе (`:1214`).
        if matches!(access, Access::NotEnabled | Access::LockCount) {
            continue;
        }
        let (blend, dim) = slot_shade(access, can_afford_building(w, side, class));
        // Стена ведёт себя иначе: она не ставится по одному зданию, а тянется
        // ломаной (`_misc_CanApplyCostByID` на входе в режим — единственная
        // проверка цены, eventunitcontrol.inc:483).
        let is_wall = w
            .building_classes
            .get(class as usize)
            .is_some_and(|bc| bc.is_wall() && !bc.bgate);
        let action = if is_wall {
            SlotAction::Wall(class)
        } else {
            SlotAction::Construct(class)
        };
        out.push(Slot {
            gx: ps.x as i8,
            gy: ps.y,
            icon: atlas.icon_material(&ps.sid, true),
            action,
            blend,
            dim,
            level: 0,
            picked: if is_wall {
                wall_class == Some(class)
            } else {
                placing == Some(class)
            },
            queue: (None, 0, 0),
            count: 0,
            number: 0,
            enabled: true,
        });
    }
    out
}

/// Ряд УПРАВЛЯЮЩИХ кнопок — ветка юнитов целиком
/// (`showunitcontrol.inc:1475-1525`, гейт `bshowcontrol` `:1411` и
/// `not bbuildingexists` `:1409`).
///
/// Каждая кнопка — `CreateControlButton(name, x, y, hint, icon, tag, bVisible,
/// bChecked)` (`:1190-1204`): картинка 46×46 в клетке `(x, y)` той же сетки,
/// что и найм, поверх — прозрачная кнопка и рамка `icons.control.frame.active.3`
/// при `bChecked`. У нас клетка сетки уже умеет и то и другое
/// ([`Slot::picked`]), поэтому ряд — это просто ещё несколько [`Slot`].
///
/// НЕВИДИМАЯ кнопка у оригинала остаётся в дереве (`SetGUIElementVisible(elmHnd,
/// bVisible)`, `:1200`), но не рисуется и события не даёт; у нас невидимая
/// клетка просто не попадает в список. Разница есть ровно одна и она в пользу
/// оригинала-же: `controlBtnMaxX` считает только ВИДИМЫЕ (`:1193`), то есть
/// ширину правого блока задают именно они — так же, как у нас.
///
/// Аргументы — состав выделения ([`hotkeys::selection_info`]), гейты кнопок
/// ([`hotkeys::buttons`] — построчный перенос `:1413-1421`), `artprepare` —
/// `bArtilleryPreparation` ПРЕДСТАВИТЕЛЯ (`:666`), `transport` — его же
/// `usage = gc_obj_usage_transport` (dmscript.global:336), `attack_mode` и
/// `guard_mode` — защёлки `gbool_gui_goinattackmode` / `gbool_gui_guardmode`
/// ([`crate::input::OrderModes`]).
pub(super) fn control_slots(
    info: &hotkeys::SelectionInfo,
    btns: &hotkeys::Buttons,
    artprepare: bool,
    transport: bool,
    attack_mode: bool,
    guard_mode: bool,
    atlas: &HudAtlasRes,
) -> Vec<Slot> {
    let more = info.more_than_one_type();
    // Видимость — построчно по скрипту. Девять кнопок берут её у
    // `gInterface.buttons` (`:1413-1421`, наш [`hotkeys::buttons`]), две
    // считаются на месте.
    let visible = |btn: ControlButton| match btn {
        ControlButton::StandGround => btns.standground,
        ControlButton::NoStandGround => btns.nostandground,
        ControlButton::Attack => btns.attack,
        ControlButton::EnableAttack => btns.enableattack,
        ControlButton::DisableAttack => btns.disableattack,
        ControlButton::Guard => btns.guard,
        ControlButton::CancelGuard => btns.cancelguard,
        ControlButton::SquadFill => btns.squadfill,
        ControlButton::SquadDisband => btns.squaddisband,
        // `:1524` — свой гейт, в `gInterface.buttons` эта кнопка не заходит.
        ControlButton::AttackPoint => artprepare && !more,
        // `:1525`, `bshowunloadall` (`:664`) — «один тип, кто-то впускает
        // внутрь, и это транспорт». Второе слагаемое поглощено третьим:
        // `objprop.transport` во всём `unit.script` присваивается РОВНО
        // одному объекту — парому (`:2043`), у которого тут же
        // `usage := gc_obj_usage_transport` (`:2045`).
        ControlButton::UnloadAll => transport && !more,
    };
    // Рамка «нажато» — последний аргумент `CreateControlButton`.
    let checked = |btn: ControlButton| match btn {
        ControlButton::StandGround => info.stand_ground,
        ControlButton::NoStandGround => info.no_stand_ground,
        ControlButton::Attack => attack_mode,
        ControlButton::EnableAttack => info.search_victim,
        ControlButton::DisableAttack => info.no_search_victim,
        ControlButton::Guard => guard_mode,
        // `:1498-1500`, `:1524-1525` — у остальных пяти передан `False`.
        _ => false,
    };
    ControlButton::ALL
        .into_iter()
        .filter(|btn| visible(*btn))
        .map(|btn| {
            let (gx, gy) = btn.cell();
            let icon = btn.icon();
            Slot {
                gx,
                gy,
                icon: atlas.has(icon).then(|| icon.to_string()),
                action: SlotAction::Control(btn),
                blend: if btn == ControlButton::UnloadAll && !info.can_unload {
                    0.3
                } else {
                    1.0
                },
                dim: 1.0,
                level: 0,
                picked: checked(btn),
                queue: (None, 0, 0),
                count: 0,
                number: 0,
                // Та же строка `SetGUIElementEnabled(btnHnd, False)` (`:1534`)
                // — и это не украшение: погашенная кнопка не щёлкает, а её
                // подсказку скрипт стирает соседней строкой (`:1533`). Мышь
                // при этом она ЗАБИРАЕТ — `squad|disband` под ней (та же
                // клетка `(0,2)`) нажатия не получит, см. [`Slot::enabled`].
                enabled: btn != ControlButton::UnloadAll || info.can_unload,
            }
        })
        .collect()
}

/// Кнопки строя офицера (`arrOfficerFormation`, showunitcontrol.inc:1548-1600).
///
/// Три слота — `rank`/`column`/`square` (`onshortcut.inc:409-433`); подписи и
/// маски у конницы другие, но слот тот же. Под маску нужно набрать рядовых —
/// пехоте 15, коннице 40 (`ya5-formations.md` §3.1), — иначе ядро команду
/// молча отбросит; ВИДА кнопка при этом не меняет (кирпич N-C96): недобор в
/// оригинале виден на полосе состава, а не на ней.
///
/// Раскладка — СТОЛБЕЦ 6, ряды 0/1/2 (`showunitcontrol.inc:1551-1553` в ветке
/// собранного отряда и `:1605-1607` в ветке офицера). До кирпича N-C46 тройка
/// стояла у нас РЯДОМ, столбцами 0/1/2 выбранного ряда, и это было
/// «сверять пока не с чем»: спека `hud.md` ветку не разбирала. Сверить
/// пришлось вместе с рядом управляющих кнопок — он занимает ровно те клетки
/// (`(0,2)` роспуск, `(1,2)`…`(5,2)` стойка и огонь), и две сетки налезали
/// друг на друга. Столбец 6 разводит их без единого исключения.
///
/// Род войск (`branch`, кирпич N-C47) правит только ВИД — см. [`form_look`]:
/// конница переставляет ряды, иконки и подписи (`:1558-1560`, `:1612-1614`),
/// артиллерии положена одна шеренга (`:1600`: `if (i=0) or (not bartillery)`;
/// в ветке отряда то же через `bsquadcolumn`/`bsquadsquare` с множителем
/// `not bartillery`, `:1548-1549`).
///
/// ЧИСЛА на кнопке строя НЕТ (кирпич N-C140): в ветке офицера
/// `CreateControlButton` (`:1605-1607`) кладёт в клетку только картинку,
/// прозрачную кнопку и невидимую рамку (`:1198-1202`), а единственный
/// `_gui_CreateText` этой ветки висит на клетке ПОЛОСЫ СОСТАВА
/// (`_txt_officersunits<i>_<j>`, `:1697`) — см. [`roster_slots`]. До N-C140
/// число стояло здесь по конвенции кирпичей N-C46/N-C96 («иначе счётчик
/// `decrease` невидим»); с появлением полосы конвенция отменена, и счётчик
/// виден там же, где у оригинала.
///
/// `decrease` нужен по-прежнему: он решает, какая кнопка пары «−/+»
/// приглушена ([`size_slots`]).
pub(super) fn formation_slots(
    panel: &orders::OfficerPanel,
    branch: Branch,
    atlas: &HudAtlasRes,
    decrease: usize,
    selected: Option<FormationKind>,
) -> Vec<Slot> {
    formation_buttons(branch, atlas, true)
        .into_iter()
        .chain(size_slots(panel, branch, atlas, decrease, selected))
        .collect()
}

/// Кнопки строя офицера БЕЗ барабанщика (кирпич N-C47,
/// `showunitcontrol.inc:1616-1623`).
///
/// Ветка офицера (`:1594-1614`) создаёт тройку и при `bdrummerexists =
/// false` — видимость `bsquadrank := (bsquadexists or bOfficer) and (not
/// bmorethenonetype)` (`:1597`) барабанщика не спрашивает, — а дальше
/// `if (not (bsquadexists or bdrummerexists))` (`:1616`): кнопка
/// выключается (`SetGUIElementEnabled(btnHnd, False)`, `:1619`) и получает
/// `SetGUIElementUserBlend(btnHnd, 0.5)` (`:1620`), а поверх неё ДОЧЕРНИМ
/// элементом ложится чёрная маска `_btn_controlblackmask0` во всю клетку
/// (`_gui_CreateImageActive(..., gc_gui_material_black, ..., cTextRequireDrummer)`,
/// `:1622`), видимая ровно в этом случае (`:1623`). Маска — активный
/// элемент (`btn.dummy`, gui.script:240, 255) со своей подсказкой, поэтому
/// наведение показывает «нужен барабанщик», а не подпись строя.
///
/// Считаем картинку: `UserBlend` ставится на КНОПКУ (`btnHnd`, материал
/// `gc_gui_material_blank`, `:1200`), а не на картинку иконки — та её
/// родитель (`:1198`) и остаётся яркой. Дочерняя чёрная маска наследует
/// блендинг родителя — так же, как бейдж уровня апгрейда наследует
/// `UserBlend` своей клетки (`:1917` против `:1978`, см. [`tree::spawn`]) —
/// и ложится чёрным с альфой 0.5: `icon · (1 − 0.5)`, то есть `dim = 0.5`.
///
/// Подсказка `cTextRequireDrummer` (`control.btn.createsquad.requiredrummer`)
/// — у выключенной кнопки строя, см. [`hints::cell_hint`]. Пары «−/+ строй»
/// тут нет: оба её условия несут `bShowAvailableSquads` (`:1424`:
/// `... and (bdrummerexists) ...`, `:1503`, `:1513`). Числа на кнопке тоже
/// нет: без барабанщика `bVisible` полосы состава ложно (`:1634`), а
/// `scount` считается только под ним.
pub(super) fn drummerless_slots(branch: Branch, atlas: &HudAtlasRes) -> Vec<Slot> {
    formation_buttons(branch, atlas, false)
}

/// Общая раскладка собранного отряда и офицера (`showunitcontrol.inc:1547-1560,1597-1623`).
/// Маска нужна лишь одиночному офицеру без барабанщика. Недобор рядовых
/// приглушает только кнопки набора в [`roster_slots`] (`:1671,1687-1688`).
fn formation_buttons(branch: Branch, atlas: &HudAtlasRes, enabled: bool) -> Vec<Slot> {
    form_kinds(branch)
        .iter()
        .copied()
        .map(|kind| {
            let (gy, icon) = form_look(kind, branch);
            Slot {
                gx: FORMATION_COLUMN,
                gy,
                icon: atlas.has(icon).then(|| icon.to_string()),
                action: SlotAction::Form(kind, branch),
                blend: 1.0,
                dim: if enabled { 1.0 } else { 1.0 - ALPHA_NO_DRUMMER },
                level: 0,
                picked: false,
                queue: (None, 0, 0),
                count: 0,
                number: 0,
                enabled,
            }
        })
        .collect()
}

/// `SetGUIElementUserBlend(btnHnd, 0.5)` гейта барабанщика
/// (`showunitcontrol.inc:1620`) — альфа чёрной маски над кнопкой строя.
pub(super) const ALPHA_NO_DRUMMER: f32 = 0.5;

/// Ряд в столбце 6 и иконка кнопки строя по роду войск: `(gy, материал)`.
///
/// Пехота и артиллерия — ряд = номер слота, иконки `lineformation` /
/// `columnformation` / `squareformation` (`showunitcontrol.inc:1551-1553`,
/// `:1605-1607`).
///
/// Конница (`bcavalry`, `:1596-1599`: usage `fasthorse`/`hardhorse`/
/// `horseshooter`) переписывает те же три кнопки заново (`:1612-1614`).
/// При полной пересборке (`bupdate = not gbool_gui_update_unitcontrol`,
/// `:563`, то есть `bGetUpdate=False`) `_gui_CreateImage` по имени не ищет и
/// конная ветка создаёт дубликат с тем же именем (gui.script:222-225). Но в
/// том же проходе `DoProgress` (doprogress.inc:116 полная сборка, `:118`
/// сброс флага, `:123` прогресс-проход уже с `bupdate=True`) оба прохода
/// находят по имени первый элемент и правят его (gui.script:222-229), и вся
/// шестёрка сходится к конной раскладке — состояние с двумя раскладками не
/// переживает одного прохода `DoProgress`:
///
/// ```text
/// squad|rank   → ряд 2, squareformation, cTextSquadFormSquare    (:1612)
/// squad|column → ряд 1, columnformation, cTextCavSquadFormWedge  (:1613)
/// squad|square → ряд 0, lineformation,   cTextCavSquadFormLine   (:1614)
/// ```
///
/// ДЕЙСТВИЕ при этом не меняется: клик уходит по ИМЕНИ кнопки в тот же
/// шорткат (`EmulateGUIShortcut(StrReplace(name, '_btn_', ''))`,
/// eventunitcontrol.inc:378-381), а `squad|rank` — по-прежнему слот 0
/// (`onshortcut.inc:429-432`), у конницы это `PRUS*`
/// ([`FormationKind::Line`]). Подменённые во второй ветке флаги и теги
/// (`bsquadsquare`/`cTagControlSquadFormSquare` у `squad|rank`, `:1612`, и
/// `bsquadrank`/`cTagControlSquadFormLine` у `squad|square`, `:1614`) тоже
/// ничего не меняют: в ветке офицера три флага равны (`:1597`, `:1602-1603`;
/// конница не артиллерия), а тег обработчику нужен только как попадание в
/// диапазон `cTagControlHoldPosition..cTagControlUnloadAll`
/// (eventunitcontrol.inc:374). Первая ветка (`:1558-1560`) держит свои
/// теги — расхождений в картинке между ветками нет.
pub(super) fn form_look(kind: FormationKind, branch: Branch) -> (u8, &'static str) {
    const LINE: &str = "icons.control.lineformation";
    const COLUMN: &str = "icons.control.columnformation";
    const SQUARE: &str = "icons.control.squareformation";
    match (branch, kind) {
        (Branch::Cavalry, FormationKind::Line) => (2, SQUARE),
        (Branch::Cavalry, FormationKind::Square) => (1, COLUMN),
        (Branch::Cavalry, FormationKind::Kare) => (0, LINE),
        (_, FormationKind::Line) => (0, LINE),
        (_, FormationKind::Square) => (1, COLUMN),
        (_, FormationKind::Kare) => (2, SQUARE),
    }
}

/// Род войск офицера для ВИДА кнопок строя — по классу показанного юнита,
/// как у оригинала (`showunitcontrol.inc:1596-1600`): конница —
/// `_unit_GetUsage(goHnd)` в `{fasthorse, hardhorse, horseshooter}`
/// (dmscript.global:315, 329, 331), артиллерия — `TObjProp.bartillery`
/// ([`sim::UnitClass::is_artillery`]). `Branch` записи офицера
/// (`data::formation`) совпал бы, но источник оригинала — свойства класса,
/// и берём их.
pub(super) fn form_branch(class: &sim::UnitClass) -> Branch {
    /// `gc_obj_usage_fasthorse` (dmscript.global:315).
    const USAGE_FASTHORSE: i64 = 8;
    /// `gc_obj_usage_hardhorse` (dmscript.global:329).
    const USAGE_HARDHORSE: i64 = 22;
    /// `gc_obj_usage_horseshooter` (dmscript.global:331).
    const USAGE_HORSESHOOTER: i64 = 24;
    if matches!(
        class.usage,
        USAGE_FASTHORSE | USAGE_HARDHORSE | USAGE_HORSESHOOTER
    ) {
        Branch::Cavalry
    } else if class.is_artillery() {
        Branch::Artillery
    } else {
        Branch::Infantry
    }
}

/// Пара «уменьшить/увеличить строй» — клетки `(4, 1)` и `(5, 1)`
/// (`showunitcontrol.inc:1503`, `:1513`), иконки
/// `icons.control.decreaseformationsize` и `increaseformationsize`.
///
/// Обе показываются ТОЛЬКО когда потолок больше нуля, то есть достижима хотя
/// бы вторая маска (`gint_gui_officer_formationsizedecreasemax > 0` в обоих
/// условиях создания), и только при ВЫБРАННОМ строе: второе слагаемое обоих
/// условий — `bShowAvailableSquads` (`:1424`), а в него входит
/// `gint_gui_officer_selectedformation <> -1` (кирпич N-C140, параметр
/// `selected`). Прочие слагаемые — `bOfficer`, «отряд ещё НЕ собран», «офицер
/// и барабанщик на месте», «один тип» — у нас выражены самим фактом, что
/// [`orders::officer_panel`] вернул панель с барабанщиком: панель считается
/// только у выделения ОДНОГО типа (`not bmorethenonetype`, `:504`), юнит в
/// отряде её не даёт вовсе (`bsquadunit`), а без `drummer` тройку строит
/// [`drummerless_slots`].
///
/// Клетка теперь ДОСЛОВНАЯ: `(4, 1)` и `(5, 1)` абсолютно, как в скрипте. До
/// кирпича N-C46 пара ездила вместе со своей тройкой, потому что тройка стояла
/// не на месте; тройка уехала в столбец 6 ([`formation_slots`]), и подпирать
/// её больше не нужно.
///
/// ПОДСКАЗКА пары — [`hints::size_hint`] (кирпич N-C97): текст локали у живой
/// кнопки (`:1503`, `:1513`) и пусто у исчерпанной, которой скрипт стирает её
/// вместе с гашением (`SetGUIElementHint(btnHnd, '')`, `:1508`, `:1518`).
/// `gint_gui_officer_formationsizedecreasemax` — потолок счётчика размера
/// (`showunitcontrol.inc:1701`).
///
/// В глобал уезжает `formmaskindmax` ПОСЛЕДНЕГО созданного ряда: переменная
/// объявлена внутри цикла по `i` (`:1629`), а присваивание стои́т в его же
/// теле (`:1701`), то есть переписывается на каждом `i`. Последний ряд —
/// `i = 2` у пехоты и конницы и `i = 0` у артиллерии, у которой рядов 1 и 2
/// нет вовсе (`:1600`): ровно последний элемент [`form_kinds`].
pub(super) fn size_decrease_max(panel: &orders::OfficerPanel, branch: Branch) -> usize {
    form_kinds(branch)
        .last()
        .map(|kind| orders::mask_index_max(panel.entry, *kind, &panel.counts))
        .unwrap_or(0)
}

fn size_slots(
    panel: &orders::OfficerPanel,
    branch: Branch,
    atlas: &HudAtlasRes,
    decrease: usize,
    selected: Option<FormationKind>,
) -> Vec<Slot> {
    // `bShowAvailableSquads` (`:1424`) несёт `gint_gui_officer_selectedformation
    // <> -1`, и оба условия создания пары его требуют (`:1503`, `:1513`): пока
    // строй не выбран, полосы состава нет и уменьшать нечего. Кирпич N-C140:
    // до него выбранного строя у нас не было вовсе и пара стояла всегда.
    if selected.is_none() {
        return Vec::new();
    }
    let max = size_decrease_max(panel, branch);
    // `gint_gui_officer_formationsizedecreasemax > 0` — третье слагаемое обоих
    // условий создания пары (`:1503`, `:1513`): пока достижима одна-единственная
    // маска, уменьшать нечего и кнопок нет вовсе.
    if max == 0 {
        return Vec::new();
    }
    [
        (4i8, "icons.control.decreaseformationsize", true),
        (5i8, "icons.control.increaseformationsize", false),
    ]
    .into_iter()
    .map(|(gx, icon, smaller)| Slot {
        gx,
        // Ряд 1 абсолютно (`:1503`, `:1513`).
        gy: 1,
        icon: atlas.has(icon).then(|| icon.to_string()),
        action: SlotAction::FormSize(smaller),
        // `UserBlend` 0.3 у исчерпанной кнопки и 1 у живой (`:1505-1512`,
        // `:1515-1522`).
        blend: if orders::size_button_enabled(decrease, max, smaller) {
            1.0
        } else {
            0.3
        },
        // Кирпич N-C105: ЧЁРНОЙ МАСКИ у пары нет. `dim` — множитель яркости
        // спрайта ([`HudAtlasRes::image_dimmed`]), и 0.0 обнулял RGB, то есть
        // рисовал иконку чёрным силуэтом. У оригинала пару создаёт тот же
        // `CreateControlButton` (`:1503`, `:1513`), а он кладёт в клетку ровно
        // три вещи — картинку иконки, прозрачную кнопку и невидимую рамку
        // `icons.control.frame.active.3` (`:1198-1203`); чёрного оверлея среди
        // них нет. Единственное гашение пары — `SetGUIElementUserBlend(elmHnd,
        // 0.3)` на РОДИТЕЛЯ (`:1507`, `:1517`), и оно выражено полем `blend`.
        dim: 1.0,
        level: 0,
        picked: false,
        queue: (None, 0, 0),
        count: 0,
        number: 0,
        // Гашение у оригинала идёт в паре с `SetGUIElementEnabled(btnHnd,
        // False)` (`:1509`, `:1519`): исчерпанная кнопка теряет и нажатие, и
        // подсказку (`SetGUIElementHint(btnHnd, '')`, `:1508`, `:1518`).
        enabled: orders::size_button_enabled(decrease, max, smaller),
    })
    .collect()
}

/// `UserBlend 0.25` подложки клетки полосы состава при недоборе
/// (`showunitcontrol.inc:1671`, `binsufficient` — `:1670`).
pub(super) const ALPHA_ROSTER_SHORT: f32 = 0.25;

/// ПОЛОСА СОСТАВА офицера — клетки `_img_fixedproduce_key<i>_<j>` в столбцах
/// `7+enum` (`showunitcontrol.inc:1626-1701`, кирпич N-C140).
///
/// По клетке на каждый тип рядовых записи офицера
/// ([`orders::officer_unit_types`]); внутри — иконка юнита, кнопка
/// `_btn_officersunits<i>` и число бойцов показанной маски
/// (`_txt_officersunits<i>_<j>`, `:1697`). Кликается ИМЕННО она: обработчик
/// тега 317 собирает отряд из юнитов этого sid
/// (`eventunitcontrol.inc:391-418`), а кнопка строя лишь выбирает строй.
///
/// **Видна одна строка.** `bVisible := (i = gint_gui_officer_selectedformation)
/// and (bdrummerexists)` (`:1634`): клетки создаются для всех трёх строёв, но
/// показывается ряд ВЫБРАННОГО. Мы создаём только видимые — невидимые
/// оригинала ни в кадр, ни в ширину панели не входят (`controlBtnMaxX`
/// правится под `bVisible`, `:1652`). Барабанщик здесь есть по построению:
/// без него панель уходит в [`drummerless_slots`] (`:1616-1623`), а полосы
/// не создаёт вовсе (`:1634`).
///
/// **Ряд** — тот же `y`, что у кнопки строя: `y := i`, а у конницы `y := 2-i`
/// (`:1644-1648`), то есть ровно [`form_look`]. **Столбец** — `x := 7+enum`
/// на широком экране и `x := 7-enum-2` при `GetViewerWidth < 1152`
/// (`:1636-1649`): узкому экрану всех иконок не хватает, и полоса уезжает в
/// свободный ряд 0 справа налево. Хвост за `cMaxControlBtnCount` обрывается
/// (`:1651`).
///
/// Клетки, на которые не набрано даже самой малой маски, приглушены
/// ([`ALPHA_ROSTER_SHORT`]) и не нажимаются (`:1671`, `:1687-1688`); числа у
/// них нет (`scount` остаётся пустой, `:1693-1695`). Чёрной маски недобора у
/// полосы НЕТ — она закомментирована целиком (`:1690-1692`).
#[allow(clippy::too_many_arguments)] // полосе нужны счётчики, кадр и ширина
pub(super) fn roster_slots(
    panel: &orders::OfficerPanel,
    branch: Branch,
    selected: Option<FormationKind>,
    decrease: usize,
    atlas: &HudAtlasRes,
    view_width: f32,
    max_columns: usize,
) -> Vec<Slot> {
    let Some(kind) = selected else {
        return Vec::new(); // `-1`: строй не выбран, полосы нет
    };
    // Артиллерии ветка офицера создаёт только `i = 0` (`:1600`), и полоса
    // лежит ВНУТРИ этого `if`: у строёв 1 и 2 её нет вовсе.
    if !form_kinds(branch).contains(&kind) {
        return Vec::new();
    }
    let (gy, _) = form_look(kind, branch);
    let mut out = Vec::new();
    for (enum_, sid) in panel.types.iter().enumerate() {
        // `GetViewerWidth < 1152` — вторая раскладка (`:1638-1642`).
        //
        // Отсечения снизу в оригинале НЕТ: обрыв только сверху
        // (`if (x>cMaxControlBtnCount) then break`, `:1651`), а `x := 7-enum-2`
        // спокойно уходит в минус и кладёт клетку левее сетки, поверх
        // блока параметров, а с седьмого-восьмого типа и за левый край
        // панели. Поэтому столбец знаковый.
        let x = if view_width < NARROW_VIEW_WIDTH {
            ROSTER_COLUMN - enum_ as i8 - 2
        } else {
            ROSTER_COLUMN + enum_ as i8
        };
        if isize::from(x) > max_columns as isize {
            break; // `if (x>cMaxControlBtnCount) then break` (`:1651`)
        }
        // `formmaskshowind` и `scount` (`:1655-1669`, `:1693-1695`) — по
        // счётчику ЭТОГО типа рядовых (`arrOfficerUnitsCount[j]`, `:1660`).
        let shown = orders::shown_mask(panel.entry, kind, panel.counts[enum_], decrease);
        let icon = atlas.icon_material(sid, false);
        out.push(Slot {
            gx: x,
            gy: if view_width < NARROW_VIEW_WIDTH {
                0
            } else {
                gy
            },
            icon,
            action: SlotAction::FormUnit(kind, sid),
            blend: if shown.is_some() {
                1.0
            } else {
                ALPHA_ROSTER_SHORT
            },
            // Чёрной маски у полосы нет (`:1690-1692` закомментированы).
            dim: 1.0,
            level: 0,
            picked: false,
            queue: (None, 0, 0),
            count: shown.map(|(_, units)| i64::from(units)).unwrap_or(0),
            number: 0,
            enabled: shown.is_some(),
        });
    }
    out
}

/// Сетка АПГРЕЙДОВ выделенной постройки (`bshowupgrade`, `:1809-1985`).
///
/// Панель перебирает `upgradeplace[place].upgrade[i]` (`:1826-1829`) — у нас
/// это записи [`sim::UpgradeDef`] с `place` = sid постройки и `cid` = нация
/// здания. Состояние и оплата принадлежат текущему владельцу (`:1846`).
/// Кнопка рисуется, если:
///
/// * вердикт ядра не `notenabled` и не `hide` (`:1842`);
/// * апгрейд индивидуальный, ИЛИ он идёт прямо здесь, ИЛИ он не в процессе
///   где-то ещё (`:1846`);
/// * у индивидуального дополнительно `level = individual.upglevel + 2`
///   (`:1850`) — так лестница шахты/башни показывает ровно одну ступень.
///
/// Клетка — `x`,`y` записи (`:1908`), та же сетка, что у производства.
/// Кнопка ВОРОТ живёт здесь же: это обычный апгрейд `<swa>.1`
/// (`gc_upg_type_single_buildgate`, country.script:3942-3973), у которого
/// оригинал добавляет одно условие видимости (`:1909-1910`).
pub(super) fn upgrade_slots(
    w: &sim::World,
    side: u8,
    id: BuildingId,
    selected: &[BuildingId],
    atlas: &HudAtlasRes,
) -> Vec<Slot> {
    let Some(b) = w.building(id) else {
        return Vec::new();
    };
    // Апгрейд заказывается в СВОЕЙ постройке: ядро списывает цену с владельца
    // здания (`upgrade::make`), а вердикт `access` считает по нашему игроку —
    // на чужой постройке эти двое разошлись бы.
    if b.owner != side {
        return Vec::new();
    }
    let Some(bc) = w.building_classes.get(b.class as usize) else {
        return Vec::new();
    };
    // У СТЕНЫ вся её сетка (одна клетка ворот) гаснет, пока ядро не разрешит
    // ворота: сегмент не крайний в кластере, три подряд клетки одного спрайта
    // достроены и рядом нет четвёртой стены (`_misc_GetGateBaseSprite`).
    if bc.is_wall() && sim::wall::gate_base_sprite(w, id).is_none() {
        return Vec::new();
    }
    let cid = b.cid;
    // showunitcontrol.inc:364–448. У нас один приказ исследования на здание.
    // Повторные SID занимают отдельные места, первым читается последний
    // подходящий объект выделения. Представитель определяет уровень и маски.
    let orders: Vec<_> = selected
        .iter()
        .rev()
        .filter_map(|id| w.building(*id))
        .filter(|building| {
            building.owner == side
                && building.built
                && building.cid == cid
                && building.class == b.class
        })
        .filter_map(|building| building.upgrade)
        .take(16)
        .collect();
    let current = b.upgrade.map(|o| o.def);
    // `upgstate.inprogress` (`:1846`): тот же апгрейд уже качается в другой
    // постройке. Список ядра лежит в `PlayerState` под `pub(crate)`, поэтому
    // собираем его обходом СВОИХ построек — источник тот же (`upgrade::make`
    // заводит запись ровно вместе с приказом постройки).
    let running: Vec<u16> = w
        .buildings
        .iter()
        .filter(|b| b.alive && b.owner == side)
        .filter_map(|b| b.upgrade.map(|o| o.def))
        .collect();
    let mut out = Vec::new();
    for (i, d) in w.upgrade_defs.iter().enumerate() {
        if d.cid != cid || d.place != bc.sid {
            continue;
        }
        let def = i as u16;
        let progress = orders
            .iter()
            .find(|o| o.def == def)
            .map(|o| (o.ticks as f32 / d.ticks().max(1) as f32).min(1.0));
        let is_current = progress.is_some();
        if !d.individual && !is_current && running.contains(&def) {
            continue; // `:1846`
        }
        if d.individual && d.level != i32::from(b.upg_level) + 2 {
            continue; // `:1850`
        }
        // `:1971-1973`: пока в постройке идёт ДРУГОЙ апгрейд, прочие клетки
        // под маской.
        let busy = current.is_some() && current != Some(def) && !is_current;
        out.extend(upgrade_slot(w, side, def, progress, busy, atlas));
    }
    out
}

/// Общая клетка улучшения (showunitcontrol.inc:1842–1850,1908–1941).
fn upgrade_slot(
    w: &sim::World,
    side: u8,
    def: u16,
    progress: Option<f32>,
    busy: bool,
    atlas: &HudAtlasRes,
) -> Option<Slot> {
    let d = &w.upgrade_defs[def as usize];
    let access = sim::upgrade::access(w, side, def);
    if matches!(access, Access::NotEnabled | Access::LockCount) {
        return None;
    }
    // Активная кнопка остаётся доступной для отмены даже после списания цены.
    let insufficient = progress.is_none() && !sim::upgrade::can_afford(w, side, def);
    Some(Slot {
        gx: d.x as i8,
        gy: d.y,
        icon: atlas.upgrade_icon_material(&d.sid),
        action: SlotAction::Upgrade(def),
        blend: if access.is_ok() && insufficient {
            ALPHA_NO_RES_UPGRADE
        } else {
            1.0
        },
        dim: dim_of(!access.is_ok(), busy),
        level: d.level,
        picked: false,
        queue: (progress, 0, 0),
        count: 0,
        number: 0,
        enabled: !insufficient,
    })
}

/// Уровень и трюм берутся у первого свободного парома с конца выделения.
/// Если все заняты, остаётся первый живой (showunitcontrol.inc:476–485,551–560).
fn ferry_rep(w: &sim::World, selected: &[UnitId], first: UnitId) -> UnitId {
    selected
        .iter()
        .rev()
        .copied()
        .find(|id| w.unit(*id).is_some_and(|u| u.upgrade().is_none()))
        .unwrap_or(first)
}

fn ferry_upgrade_slot(
    w: &sim::World,
    side: u8,
    rep: UnitId,
    selected: &[UnitId],
    atlas: &HudAtlasRes,
) -> Option<Slot> {
    let ferry = w.unit(rep)?;
    let def = sim::upgrade::def_index(&w.upgrade_defs, w.player(side).nation, "ferry.1")?;
    let d = &w.upgrade_defs[def as usize];
    if ferry.owner != side
        || d.place != w.classes[ferry.class as usize].sid
        || !d.individual
        || d.level != i32::from(ferry.upg_level) + 2
    {
        return None;
    }
    // showunitcontrol.inc:364–447,1828–1850. Шкала читает первые 16 приказов
    // выделения, а номер отложенного приказа — только очередь представителя.
    let progress = selected
        .iter()
        .rev()
        .filter_map(|id| w.unit(*id))
        .filter_map(|u| u.upgrade())
        .take(16)
        .find(|o| o.def == def)
        .map(|o| (o.ticks as f32 * 8.0 / (d.time_frames.max(1) as f32 * 5.0)).min(1.0));
    let mut slot = upgrade_slot(w, side, def, progress, false, atlas)?;
    slot.action = SlotAction::UpgradeUnit(def);
    if let Some(index) = ferry.upgrade_slot().filter(|&i| i > 0) {
        slot.queue.1 = index as i64 + 1;
    }
    Some(slot)
}

/// sid «продукта», который на самом деле является посевом поля
/// (`country.script:3116`: `b.produce(&mill, "field", 0, 0, &[])`).
pub(super) const FIELD_SID: &str = "field";

/// Что делает клетка сетки здания: посев или найм.
///
/// Кнопка `field` живёт в той же таблице FIXED PRODUCE, что и найм, но
/// продуктом там числится не юнит, а объект окружения: приказ `usage = field`
/// в оригинале не тикает вовсе — `doprogressorders.inc:129-136` в тот же кадр
/// зовёт `_unit_DoSeedWheat`, обнуляет `amount` и снимает приказ (спека
/// `field-growth.md` §3.1 п. 2).
///
/// Гейт по УКЛАДУ здания (`usage = gc_obj_usage_mill`), а не по одному sid:
/// кнопку заводит только мельница (`country.script:3113-3116`), и ветка
/// «исполнить и снять» выбирается тоже по укладу (`doprogressorders.inc:130`).
/// Ровно этот же уклад проверяет ядро в обработчике команды.
pub(super) fn slot_action(building_usage: i64, unit_sid: &str, class: u16) -> SlotAction {
    if unit_sid == FIELD_SID && building_usage == sim::field::USAGE_MILL {
        return SlotAction::SeedField;
    }
    SlotAction::Produce(class)
}

/// Клетка посева, которой в ядре нет и быть не может.
///
/// `BuildingClass::produces` ядро собирает по КЛАССАМ ЮНИТОВ
/// (`classgen::attach_production` ищет `class_index(units, sid)`), а `field` —
/// объект окружения: в `extracted/units.ron` у него `maxhp = 0` и `usage = 6`,
/// то есть класса юнита у него нет и не будет. Поэтому запись
/// `country.script:3116` до сетки не доезжала вовсе — кнопки посева в панели
/// мельницы просто НЕ БЫЛО (проверено зондом: у `eurmil` `produces` пуст).
///
/// Клетку добавляет панель — прямо из справочника нации, тем же путём, каким
/// сетка построек крестьянина читает `fixed_produce` ([`construct_slots`]).
/// Ядру для посева класс не нужен: [`Command::SeedField`] несёт только список
/// зданий.
///
/// Затенение по деньгам у клетки ЕСТЬ, хотя предоплаты нет: `binsufficient`
/// (`showunitcontrol.inc:1246-1268`) считается по цене КАЖДОЙ клетки
/// `fixedproduce`, поле исключением не является, и при нехватке иконка идёт
/// с альфой 0.4 (`:1309-1310`, константа `:46` = [`ALPHA_NO_RES`]). Цена
/// клетки поля — 5 золота (`field.prop`, [`sim::field::CELL_PRICE_GOLD`]);
/// само золото списывается поклеточно внутри `_unit_DoSeedWheat`
/// (`unit.script:6045` исключает `usage_field` из предоплаты), но на ЯРКОСТЬ
/// кнопки это не влияет.
pub(super) fn seed_slot(
    nation: &sim::nation::Nation,
    building_sid: &str,
    usage: i64,
    busy: bool,
    gold: i64,
    atlas: &HudAtlasRes,
) -> Option<Slot> {
    if usage != sim::field::USAGE_MILL || !nation.is_enabled(FIELD_SID) {
        return None;
    }
    let ps = nation
        .produce_of(building_sid)?
        .build
        .iter()
        .find(|ps| ps.sid == FIELD_SID)?;
    Some(Slot {
        gx: ps.x as i8,
        gy: ps.y,
        icon: atlas.icon_material(FIELD_SID, false),
        action: SlotAction::SeedField,
        blend: if gold >= sim::field::CELL_PRICE_GOLD {
            1.0
        } else {
            ALPHA_NO_RES
        },
        dim: dim_of(false, busy),
        level: 0,
        picked: false,
        queue: (None, 0, 0),
        count: 0,
        number: 0,
        enabled: true,
    })
}

/// Кнопки «открыть»/«закрыть» у ворот (`showunitcontrol.inc:1712-1718`).
///
/// Это ровно клетки той же сетки: `CreateControlButton` кладёт иконку в тот
/// же `elmControl` по формуле `cControlMarginLeft + x*cIconSize + x*cIconMarginX
/// + 3` (`:1198`), что и клетки найма, — отличается только источник координат
/// (здесь они зашиты: `(0,0)` и `(1,0)`). Обе кнопки видимы всегда, отмечена
/// рамкой `icons.control.frame.active.3` та, что описывает ТЕКУЩЕЕ состояние:
/// `bClosed = visual = none`, у «открыть» галка при `not bClosed`, у «закрыть»
/// — при `bClosed` (`:1714-1718`).
///
/// Показываются, пока `bshowcontrol and (not bmorethenonetype)` (`:1710`):
/// `bshowcontrol := (not bshowproduce) or (bgateexists and count = 1)`
/// (`:647`), а ворота ничего не нанимают, значит первый дизъюнкт истинен и
/// число выделенных ворот роли не играет — кнопки видны и когда их десять.
pub(super) fn gate_slots(w: &sim::World, id: BuildingId, atlas: &HudAtlasRes) -> Vec<Slot> {
    let Some(b) = w.building(id) else {
        return Vec::new();
    };
    let gate = w
        .building_classes
        .get(b.class as usize)
        .is_some_and(|bc| bc.bgate);
    if !gate || !b.built {
        return Vec::new();
    }
    [("gateopen", true), ("gateclose", false)]
        .iter()
        .enumerate()
        .map(|(i, (name, open))| {
            let icon = format!("icons.control.{name}");
            Slot {
                gx: i as i8,
                gy: 0,
                icon: atlas.has(&icon).then_some(icon),
                action: SlotAction::Gate(*open),
                blend: 1.0,
                dim: 1.0,
                level: 0,
                picked: b.gate_open == *open,
                queue: (None, 0, 0),
                count: 0,
                number: 0,
                enabled: true,
            }
        })
        .collect()
}

/// Ряд управления ЗДАНИЯ (`showunitcontrol.inc:1710-1727`, кирпич N-K112):
/// три кнопки внутри `bshowcontrol and (not bmorethenonetype)` (`:1710`),
/// после пары ворот (`:1712-1719`).
///
/// * `unit|attackpoint` (0,1) — виден при `bArtilleryPreparation`
///   представителя (`:1724`, наш [`sim::BuildingClass::bartprepare`]);
/// * `unit|enableattack` (4,2) и `unit|disableattack` (5,2) — видны при
///   `bcansearchvictim` (`:1721-1722`), то есть когда у класса включён хоть
///   один ствол (`weapon[0].enabled or weapon[1].enabled`, `:493`); рамкой
///   «нажато» отмечена та, что отвечает `TObj.bsearchenemy` (`bsearchvictim`
///   / `bnosearchvictim`, `:491-492`, `:1725-1726`).
///
/// Здание без оружия и без `bartprepare` (склад, дом) кнопок не получает —
/// как и у оригинала, где `bcansearchvictim` у него ложен.
pub(super) fn building_control_slots(
    w: &sim::World,
    ids: &[BuildingId],
    atlas: &HudAtlasRes,
) -> Vec<Slot> {
    let Some(rep) = ids.first().and_then(|id| w.building(*id)) else {
        return Vec::new();
    };
    let Some(bc) = w.building_classes.get(rep.class as usize) else {
        return Vec::new();
    };
    // `bcansearchvictim` — по КЛАССУ любого выделенного (`:493`), у одного
    // типа это класс представителя.
    let can_search = bc.weapon.is_some();
    // `bsearchvictim` / `bnosearchvictim` — по ФЛАГУ каждого выделенного
    // (`:491-492`): рамки могут гореть на обеих кнопках сразу.
    let (mut search, mut no_search) = (false, false);
    for id in ids {
        if let Some(b) = w.building(*id) {
            search |= b.search_enemy;
            no_search |= !b.search_enemy;
        }
    }
    let mut out = Vec::new();
    let mut push = |btn: ControlButton, picked: bool| {
        let (gx, gy) = btn.cell();
        let icon = btn.icon();
        out.push(Slot {
            gx,
            gy,
            icon: atlas.has(icon).then(|| icon.to_string()),
            action: SlotAction::Control(btn),
            blend: 1.0,
            dim: 1.0,
            level: 0,
            picked,
            queue: (None, 0, 0),
            count: 0,
            number: 0,
            enabled: true,
        });
    };
    if bc.bartprepare {
        push(ControlButton::AttackPoint, false);
    }
    if can_search {
        push(ControlButton::EnableAttack, search);
        push(ControlButton::DisableAttack, no_search);
    }
    out
}

/// Сколько сидящих класса `class` в постройке `id` ЕЩЁ можно выпустить:
/// список `gc_argunit_inside` без тех, кто уже уходит.
///
/// Оригинал считает уходящих дважды: пропускает первые `startInd` записей,
/// где `startInd` — `amount` приказа `exitunits` этой постройки
/// (`showunitcontrol.inc:454-461`), и отдельно отбрасывает юнита с поднятым
/// `bLeaveRequested` (`:466`, тот же признак в обработчике клика,
/// `eventunitcontrol.inc:274`). У нас обе роли играет одно поле:
/// `Building::exit_amount` — остаток приказа, а выпускает ядро с НАЧАЛА
/// списка (`sim/mine.rs`), поэтому уходящие — ровно первые `exit_amount`
/// записей.
///
/// Долг: в оригинале `startInd` читается из `orders[i]`, где `i` — индекс
/// ВЫДЕЛЕННОГО объекта, а не найденного приказа (`:459` против `:456`); при
/// одной выделенной постройке с единственным приказом это тот же слот, и
/// опечатка не видна. Разбор — `docs/port/bricks/N-C49.md`.
pub(super) fn inside_free(w: &sim::World, id: BuildingId, class: u16) -> i64 {
    let Some(b) = w.building(id) else {
        return 0;
    };
    // Ряд собирается только с того, кто кого-то ВПУСКАЕТ
    // (`peasantabsorber > 0 or transport > 0`, `:449`); транспорт у нас —
    // юнит, а не постройка, и в этой ветке панели его не бывает.
    if w.building_classes
        .get(b.class as usize)
        .is_none_or(|bc| bc.peasant_absorber == 0)
    {
        return 0;
    }
    b.inside
        .iter()
        .skip(b.exit_amount as usize)
        .filter(|u| w.unit(**u).map(|u| u.class) == Some(class))
        .count() as i64
}

/// Иконки сидящих ВНУТРИ: по одной на каждый РАЗНЫЙ класс, со счётчиком
/// (`showunitcontrol.inc:903-926`).
///
/// Список набирается со ВСЕХ выделенных построек, а не с показанной
/// (`:364` — заголовок цикла по `gSelectedObjects`, `:449-473` — сбор
/// списка), поэтому двум выделенным шахтам
/// с крестьянином в каждой оригинал рисует ОДНУ клетку со счётчиком 2.
/// Дубликаты схлопываются: `val + 1 000 000` первому вхождению, ноль
/// остальным, потом нули удаляются (`:534-549`), а перед этим список
/// сортируется (`_misc_SortList`, `:530`) — ключ `cid*100 + id`, у нас его
/// место занимает индекс класса. Ряд один: `x := i`, `y` не присваивается
/// вовсе (`:911-912`).
///
/// Предел ряда — `if (x>cMaxControlBtnCount) then break` (`:913`), и это
/// именно `break` в цикле `for i := count-1 downto 0` (`:903`): когда типов
/// больше `cMaxControlBtnCount + 1`, обрыв приходится на ПЕРВУЮ итерацию и
/// ряд не рисуется ВООБЩЕ. Переноса тут нет вовсе.
fn inside_slots(
    w: &sim::World,
    selected: &[BuildingId],
    atlas: &HudAtlasRes,
    max_columns: usize,
) -> Vec<Slot> {
    let mut classes: Vec<(u16, i64)> = Vec::new();
    for id in selected {
        let Some(b) = w.building(*id) else {
            continue;
        };
        if w.building_classes
            .get(b.class as usize)
            .is_none_or(|bc| bc.peasant_absorber == 0)
        {
            continue;
        }
        for u in b.inside.iter().skip(b.exit_amount as usize) {
            let Some(class) = w.unit(*u).map(|u| u.class) else {
                continue;
            };
            match classes.iter_mut().find(|(c, _)| *c == class) {
                Some((_, n)) => *n += 1,
                None => classes.push((class, 1)),
            }
        }
    }
    classes.sort_by_key(|(c, _)| *c);
    if classes.len() > max_columns + 1 {
        return Vec::new();
    }
    classes
        .into_iter()
        .enumerate()
        .filter_map(|(i, (class, count))| {
            let cl = w.classes.get(class as usize)?;
            Some(Slot {
                gx: i as i8,
                gy: 0,
                icon: atlas.icon_material(&cl.sid, false),
                action: SlotAction::GoOutside(class),
                blend: 1.0,
                dim: 1.0,
                level: 0,
                picked: false,
                queue: (None, 0, 0),
                count,
                number: 0,
                enabled: true,
            })
        })
        .collect()
}

/// Сетка найма выделенного здания. `nation` — справочник нации игрока: из
/// него берётся клетка посева ([`seed_slot`]), которой в ядре нет.
/// `selected` — ВСЁ выделение построек: ряд «внутри» собирается с него
/// целиком (`showunitcontrol.inc:364` — заголовок цикла, `:449-473` — сбор
/// списка), сетка найма — с показанной `id`.
/// `gc_obj_usage_center` (dmscript.global:310) — ратуша, и только она.
const USAGE_CENTER: i64 = 3;

/// Клетки простоя в панели РАТУШИ (`showunitcontrol.inc:1744-1786`) — дубль
/// двух кнопок ленты ресурсов, а не отдельный механизм: обработчик тегов
/// `cTagIdlePeasants = 60` / `cTagIdleMines = 61` (`:74-75`) состоит из
/// одного `EmulateGUIShortcut('select|idlepeasants')` и
/// `…'select|idlemines'` (`eventunitcontrol.inc:562-567`), то есть из тех же
/// шорткатов, что поднимают кнопки ленты (`eventresourcepanel.inc:31-42`).
///
/// Гейт свой — `usage = gc_obj_usage_center` И `not bmorethenonetype`
/// (`:1744`), снаружи ещё `not bshowunitslist` (`:1729`), а `bshowunitslist`
/// это тот же `bmorethenonetype` (`:644`). Но ВЕСЬ этот кусок лежит внутри
/// блока достроенности: `:727 if (TObj(pobj).bbuilt) or (bmorethenonetype)`,
/// `begin` на `:728`, парный `end` на `:1994` (тот же отступ). По отступам
/// `:1729` стои́т на уровень ГЛУБЖЕ `:731`, в ветке `else` (`:1188-1189`)
/// рыночной развилки `:1031 if (gInterface.control.bshowmarket)`, которая
/// сама сидит в блоке `:728`. Внутри блока простоя `not bmorethenonetype`
/// истинно (`:1744`), поэтому `:727` схлопывается ровно в `bbuilt` — а это
/// то же самое, что `bshowunitinfo` (`:650`: `bbuilt and not
/// bmorethenonetype`). Значит гейт кнопок простоя тождественно равен гейту
/// левого блока параметров, и у ФУНДАМЕНТА ратуши кнопок нет вовсе: сюда
/// приходит `built` — [`LeftBlock::info`] показанной постройки.
///
/// Числа: клетки `(2,0)` и `(3,0)` (`:1746-1749`), альфа `1` при ненуле и
/// `0.3` иначе (`_misc_SwitchFloat(0.3, 1, idlecount>0)`, `:1765-1766`,
/// `:1783-1784`), `Enabled = idlecount>0` (`:1767`, `:1785`), число видно
/// только при ненуле (`:1760-1763`, `:1778-1781`). Ширину правого блока
/// кнопки раздвигают ВСЕГДА: `controlBtnMaxX := cIdleMinesX` стои́т до всякой
/// проверки счётчика (`:1750`), поэтому у достроенной ратуши в панели четыре
/// столбца и при обоих нулях; у фундамента правый блок пуст и
/// `controlBtnMaxX` не трогается.
///
/// Гашение сделано АЛЬФОЙ ([`Slot::blend`]), а не предумноженным спрайтом
/// ([`Slot::dim`]): оригинал зовёт `SetGUIElementUserBlend` на самой ИКОНКЕ
/// (`:1766`, `:1784`), то есть сквозь неё видно фон панели, — чёрной маски,
/// как у кнопки строя без барабанщика (`:1622`), тут нет. Числом это тоже
/// подтверждено: на сцене `client.idle-townhall` клетка (3,0) при альфе даёт
/// дифф 39.5 % / mean 10.15, при предумножении — 59.2 % / 14.72 (замер
/// 2026-09-07, `diff.ps1 -Tolerance 10`). Остаток невязки — линейное
/// смешение UI Bevy против sRGB-смешения движка, общий долг всех погашенных
/// клеток панели.
///
/// Рамка `btn.56x56.frame` (`:1751`, `:1769`) не рисуется — материал битый
/// (hud.md §3.3), а иконка внутри неё стои́т на (3,3) (`:1752`, `:1770`), то
/// есть ровно там же, где иконка `CreateControlButton` (`:1198`): клетка
/// сетки у нас уже считает это смещение ([`cell_pos`]).
pub(super) fn idle_slots(
    built: bool,
    usage: i64,
    peasants: usize,
    mines: usize,
    atlas: &HudAtlasRes,
) -> Vec<Slot> {
    if !built || usage != USAGE_CENTER {
        return Vec::new();
    }
    [
        (
            IdleKind::Peasants,
            2i8,
            "icons.control.idlepeasants",
            peasants,
        ),
        (IdleKind::Mines, 3i8, "icons.control.idlemines", mines),
    ]
    .into_iter()
    .map(|(kind, gx, icon, count)| Slot {
        gx,
        gy: 0,
        icon: atlas.has(icon).then(|| icon.to_string()),
        action: SlotAction::Idle(kind),
        blend: if count > 0 { 1.0 } else { 0.3 },
        dim: 1.0,
        level: 0,
        picked: false,
        queue: (None, 0, 0),
        // Число берёт общий счётчик клетки ([`systems::slot_count_text`]):
        // при нуле он даёт пустую строку — ровно `text := ''` скрипта.
        count: count as i64,
        number: 0,
        enabled: count > 0,
    })
    .collect()
}

pub(super) fn building_slots(
    w: &sim::World,
    side: u8,
    id: BuildingId,
    selected: &[BuildingId],
    atlas: &HudAtlasRes,
    nation: Option<&sim::nation::Nation>,
    max_columns: usize,
) -> Vec<Slot> {
    let Some(b) = w.building(id) else {
        return Vec::new();
    };
    let Some(bc) = w.building_classes.get(b.class as usize) else {
        return Vec::new();
    };
    // `:1385-1388`: условие маски найма — `(curupgsid <> '') or (checkresult
    // <> ok)`, то есть сетка гаснет ЦЕЛИКОМ, пока в постройке идёт апгрейд.
    // Прямоугольник маски там ровно один (ослабление до 0.65 живёт только в
    // сетке апгрейдов, `:1979`), поэтому яркость клетки — 1 − 0.75 = 0.25 и
    // при совпадении обеих причин.
    let busy = b.upgrade.is_some();
    let mut out = Vec::new();
    // Ряд «внутри» ЗАКРЫВАЕТ сетку найма: у оригинала это отдельный родитель
    // `insiders` поверх области кнопок, видимый, когда внутри кто-то есть
    // (`showunitcontrol.inc:895-896`). Шахта никого не нанимает, так что
    // спорить им не о чем, но правило перекрытия перенесено как есть.
    let inside = inside_slots(w, selected, atlas, max_columns);
    if !inside.is_empty() {
        return inside;
    }
    // При захвате меняется владелец, а список найма остаётся за cid здания
    // (miscext.script:916–920, showunitcontrol.inc:1210–1213).
    for e in bc.production_for(b.cid) {
        let access = sim::access::produce_access(w, id, e.class);
        if matches!(access, Access::NotEnabled | Access::LockCount) {
            continue;
        }
        let Some(cl) = w.classes.get(e.class as usize) else {
            continue;
        };
        let (blend, _) = slot_shade(access, sim::production::can_afford_at(w, b, e.class));
        let dim = dim_of(!access.is_ok() || busy, false);
        // showunitcontrol.inc:364, 407-434: обход ВСЕХ достроенных зданий
        // выделения с конца. Суммируем очереди, прогресс только у приказа 0.
        let need = sim::production::hire_ticks_for(w, side, e.class) as f32;
        let (mut progress, mut count, mut infinite) = (0.0f32, 0i64, 0i64);
        for building in selected.iter().rev().filter_map(|id| w.building(*id)) {
            if !building.built || building.owner != side || building.class != b.class {
                continue;
            }
            if let Some(order) = building.orders.first().filter(|o| o.class == e.class) {
                let current = (order.progress as f32 / need).clamp(0.0, 1.0);
                progress = if current > progress {
                    current
                } else {
                    progress + 0.001
                };
            }
            for order in building.orders.iter().filter(|o| o.class == e.class) {
                if order.is_infinite() {
                    infinite += 1;
                } else {
                    count += i64::from(order.amount);
                }
            }
        }
        out.push(Slot {
            gx: e.x as i8,
            gy: e.y,
            icon: atlas.icon_material(&cl.sid, false),
            action: slot_action(bc.usage, &cl.sid, e.class),
            blend,
            dim,
            level: 0,
            picked: false,
            queue: ((progress > 0.0).then_some(progress), count, infinite),
            count: 0,
            number: 0,
            enabled: true,
        });
    }
    // Кнопка посева мельницы: клетка из справочника нации, а не из ядра.
    let gold = w
        .resources(side)
        .get(sim::economy::RES_GOLD as usize)
        .copied()
        .unwrap_or(0);
    if let Some(slot) = nation.and_then(|n| seed_slot(n, &bc.sid, bc.usage, busy, gold, atlas)) {
        // Клетку (0, 0) у мельницы больше никто не занимает, но если ядро
        // когда-нибудь заведёт там найм — побеждает найм, а не пририсованная
        // панелью кнопка.
        if !out.iter().any(|s| (s.gx, s.gy) == (slot.gx, slot.gy)) {
            out.push(slot);
        }
    }
    out
}

/// Размер иконки ряда параметров на экране — НЕ `cParamIconSize`.
///
/// Оригинал передаёт `_gui_CreateImageActive` нули ширины и высоты (`:759`,
/// `:788`, `:800`, `:826`), а нулевой размер `_gui_CheckMaterialWidthHeight`
/// (gui.script:127-136, зовётся из `:248`) заменяет
/// `GetGUITextureWidth/Height`, то есть `CoordW`/`CoordH` материала из
/// `hud.mat`. Тот же механизм, что у нулевого размера текста
/// (gui.script:290-297), и совпадают эти числа с константой 24 не всегда:
///
/// | материал | размер | ссылка |
/// |---|---|---|
/// | `icons.kills` | **25×24** | `hud.mat:5725-5732` |
/// | `icons.defence.0` (щит) | **23×24** | `hud.mat:5524-5531` |
/// | `icons.weapon.2` | 24×24 | `hud.mat:5645-5652` |
/// | `icons.defence.3` | 24×24 | `hud.mat:5554-5561` |
///
/// Ширина едет дальше в X числа (`halParentRight` + `cParamValueMarginLeft`):
/// счётчик убийств стоит на `147 + 25 + 7 = 179`, число щита — на
/// `81 + 23 + 7 = 111`. Шаг рядов по Y при этом считается КОНСТАНТОЙ
/// `cParamIconSize + cParamIconMargin` (`:787`, `:825`), а не высотой
/// материала, — её [`PARAM_ICON`] и держит.
pub(super) fn param_size(atlas: &HudAtlasRes, icon: &str) -> (f32, f32) {
    atlas.size_or(icon, (PARAM_ICON, PARAM_ICON))
}

/// X числа справа от иконки ряда: `gc_halParentRight` от ИКОНКИ плюс
/// `cParamValueMarginLeft = 7` (`:760`, `:791`, `:801`). Ширина иконки —
/// из материала ([`param_size`]), поэтому ряды с нестандартной шириной
/// съезжают на пиксель относительно наивного `+ cParamIconSize`.
pub(super) fn param_value_left(x: f32, icon_w: f32) -> f32 {
    x + icon_w + PARAM_VALUE_LEFT
}

/// Строки параметров: до двух оружий, щит, счётчик убийств, шесть защит
/// (`:731-835`). `kills` — уже посчитанный `sumkills` всего выделения.
/// `hide_protection` — поднят `bshowinside`: тогда ряды защиты гаснут целиком
/// (`SetGUIElementVisible(elmHnd, ... and (not bshowinside))`, `:828`), а на
/// их месте рисуется текст «шахта/транспорт». ТОЛЬКО ряды защиты: щит
/// (`:785-790`) и счётчик убийств (`:796-800`) этим флагом не гейтятся и
/// остаются на месте.
pub(super) fn params_of(
    weapon: Option<(u8, i32)>,
    protection: &[i32; sim::class::NUM_KINDS],
    is_building: bool,
    kills: u32,
    hide_protection: bool,
) -> Vec<Param> {
    let mut out = Vec::new();
    let mut y = PARAM_MARGIN_TOP;
    let can_damage = weapon.is_some();
    if let Some((kind, damage)) = weapon {
        let orig = KIND_TO_ORIGINAL.get(kind as usize).copied().unwrap_or(kind);
        out.push(Param {
            icon: format!("icons.weapon.{orig}"),
            // `weapInd*cParamProtectionRowOffset + cParamProtectionRowOffset +
            //  cParamProtectionRowBase + cParamDmgShieldXOff` (`:758`) при
            // единственном стволе (`weapInd = 0`).
            x: PARAM_ROW_OFF + PARAM_ROW_BASE + PARAM_DMG_SHIELD_X,
            y,
            value: damage,
            show_value: true,
            kind: ParamKind::Value,
        });
    }
    // Щит. Отдельного `shield` у ядра нет — строка всегда нулевая (иконка
    // гаснет до 0.125, число скрыто), ровно как у оригинала при shield = 0.
    // showunitcontrol.inc:786–787, misc.script:948. У транспорта
    // (единственного юнита с bshowinside) без оружия щит остаётся вверху.
    if (!is_building && !hide_protection) || can_damage {
        y += PARAM_ICON + PARAM_ICON_MARGIN;
    }
    out.push(Param {
        icon: "icons.defence.0".into(),
        // `cParamProtectionRowOffset + cParamProtectionRowBase +
        //  cParamDmgShieldXOff` (`:785`) = 66 + 15 + 0 = 81.
        x: PARAM_ROW_OFF + PARAM_ROW_BASE + PARAM_DMG_SHIELD_X,
        y,
        value: 0,
        show_value: false,
        kind: ParamKind::Value,
    });
    // Счётчик убийств — тот же ряд, что у щита (`yOff` после `:787` больше не
    // трогается), третья колонка: `cParamProtectionRowOffset*2 +
    // cParamProtectionRowBase + cParamDmgShieldXOff` (`:799`) = 132+15+0 = 147.
    // Гейт `sumkills > 0` (`:796`) прячет и иконку, и число: строки просто нет.
    if kills > 0 {
        out.push(Param {
            icon: "icons.kills".into(),
            x: PARAM_ROW_OFF * 2.0 + PARAM_ROW_BASE + PARAM_DMG_SHIELD_X,
            y,
            value: kills as i32,
            show_value: true,
            kind: ParamKind::Kills,
        });
    }
    if hide_protection {
        return out; // `:828` — ряды защиты не создаются вовсе
    }
    for (i, k) in PROTECTION_ORDER.iter().enumerate() {
        let orig = KIND_TO_ORIGINAL.get(*k as usize).copied().unwrap_or(*k);
        let value = protection[*k as usize];
        // У здания нулевая защита не показывается вовсе, число — никогда
        // (кроме стен, `:828-831`); у юнита показывается всегда.
        if is_building && value <= 0 {
            continue;
        }
        out.push(Param {
            icon: format!("icons.defence.{orig}"),
            x: (i % 3) as f32 * PARAM_ROW_OFF + PARAM_ROW_BASE,
            y: (ICON + PARAM_ICON + PARAM_ICON_MARGIN)
                + PARAM_PROT_MARGIN
                + (PARAM_ICON + PARAM_ICON_MARGIN) * (i / 3) as f32,
            value,
            show_value: !is_building && value > 0,
            kind: ParamKind::Value,
        });
    }
    out
}

/// Тип ресурса шахты по SID класса (`showunitcontrol.inc:874-878`).
///
/// Сравнение ДОСЛОВНОЕ, с тремя базовыми именами `gc_basename_minegold` =
/// `eurgol`, `mineiron` = `euriro`, `minecoal` = `eurcoa`
/// (`dmscript.global:955-957`), а не «по суффиксу». У оригинала это `case sid
/// of`, и национальная шахта (SID собирается как `commonsid+'gol'`,
/// `unit.script:2311`, где `commonsid` бывает `ukr` и `por`, `:2132`, `:2136`)
/// в него НЕ попадает — строки ресурса у неё просто нет. Воспроизводим как
/// есть: это поведение оригинала, а не наш пропуск.
///
/// Числа — `gc_resource_type_gold|iron|coal` = 4|5|6 (`dmscript.global:795-797`).
pub(super) fn mine_restype(sid: &str) -> Option<u8> {
    match sid {
        "eurgol" => Some(4),
        "euriro" => Some(5),
        "eurcoa" => Some(6),
        _ => None,
    }
}

/// Строки блока «шахта/транспорт» (`showunitcontrol.inc:886-893`).
///
/// Дословный порядок сборки: строка типа ресурса (пустая, если типа нет —
/// `restype = gc_resource_type_none`, `:887`), затем «внутри», затем
/// «вместимость», и к последней ПРИПИСЫВАЕТСЯ `+прибавка`, если она есть
/// (`:891-892`), а не складывается с базой. Пустая первая строка у транспорта
/// не опечатка порта: текст начинается с `gc_gui_breakline` (`:889`), и
/// оригинал оставляет её пустой.
///
/// `inside` — РОВНО `TIntegerList(gc_argunit_inside).GetCount` (`:866-868`),
/// то есть сидящие; идущие внутрь (`insidereserved`,
/// [`sim::mine::reserved`]) сюда НЕ входят, хотя место они уже занимают.
pub(super) fn inside_lines(
    atlas: &HudAtlasRes,
    restype: Option<u8>,
    inside: i64,
    maxinside: i64,
    add: i64,
) -> Vec<String> {
    let head = match restype {
        Some(t) => atlas.gui_text(&format!("restype.{t}"), ""),
        None => String::new(),
    };
    let inside_word = atlas.gui_text("unitpanel.info.inside", "Inside");
    let max_word = atlas.gui_text("unitpanel.info.maxinside", "Max inside");
    let mut cap = format!("{max_word}: {maxinside}");
    if add > 0 {
        cap.push_str(&format!("+{add}"));
    }
    vec![head, format!("{inside_word}: {inside}"), cap]
}

/// Строки лимитов артиллерийского депо (`showunitcontrol.inc:1789-1803`).
///
/// Строка появляется только у тех типов, которым ЭТО здание даёт слоты
/// (`TObjProp.artdepo[i] <> 0`, `:1792`), а числа берутся у ИГРОКА целиком:
/// `Max(artcount[i], 0)` и `artlimit[i]` (`:1802`) — то есть депо показывает
/// общий счёт нации, а не свой вклад. Порядок и индексы — `gc_obj_artind_*`
/// = 0 пушка, 1 гаубица, 2 мортира, 3 многостволка (`dmscript.global:450-453`),
/// всего `gc_MaxArtilleryType = 4` (`:127`).
pub(super) fn artlimit_lines(
    atlas: &HudAtlasRes,
    artdepo: &[u32; sim::access::NUM_ARTILLERY_TYPES],
    count: impl Fn(usize) -> i64,
    limit: impl Fn(usize) -> i64,
) -> Vec<String> {
    const KEYS: [&str; 4] = [
        "unitpanel.info.artlimit.cannon",
        "unitpanel.info.artlimit.howitzers",
        "unitpanel.info.artlimit.mortars",
        "unitpanel.info.artlimit.multicannon",
    ];
    let mut out = Vec::new();
    for (i, slots) in artdepo.iter().enumerate() {
        if *slots == 0 {
            continue;
        }
        let name = KEYS
            .get(i)
            .map(|k| atlas.gui_text(k, ""))
            .unwrap_or_default();
        out.push(format!("{name}: {}/{}", count(i).max(0), limit(i)));
    }
    out
}

/// Подпись плашки: «имя объекта - нация» (`:673-677`). Нация — строка
/// `units|<csid>` локали; неизвестный cid оставляет одно имя.
pub(super) fn titled(atlas: &HudAtlasRes, sid: &str, cid: Option<u8>) -> String {
    let name = atlas.unit_name(sid);
    match cid.and_then(sim::nation::sid_by_cid) {
        Some(csid) => format!("{name} - {}", atlas.unit_name(csid)),
        None => name,
    }
}

/// Левый блок для юнита одного типа.
#[allow(clippy::too_many_arguments)] // левому блоку нужны мир, класс и кадр
pub(super) fn unit_left(
    w: &sim::World,
    rep: UnitId,
    class: u16,
    count: i64,
    cid: Option<u8>,
    atlas: &HudAtlasRes,
    kills: u32,
    alpha: f32,
) -> Option<LeftBlock> {
    let cl = w.classes.get(class as usize)?;
    let hp = w.unit(rep).map(|u| u.hp).unwrap_or(cl.maxhp);
    // Столбик перезарядки: гейт `bshowdelay` (`:842`) и `attackmaxdelay > 0`
    // (`:844`). Первого в ядре нет — см. [`shows_delay`], — второе это пауза
    // оружия. `attackdelay` берётся у ПРЕДСТАВИТЕЛЯ выделения, как и hp:
    // оригинал тоже рисует по `TObj(pobj)`, то есть по первому в наборе.
    let reload = reload_of(
        cl.weapon.as_ref(),
        w.unit(rep).map(|u| u.cooldown).unwrap_or(0),
        alpha,
    );
    let weapon = cl
        .weapon
        .as_ref()
        .filter(|wp| wp.damage != 0)
        .map(|wp| (wp.kind, wp.damage));
    // showunitcontrol.inc:485,651,828. У транспорта bshowinside скрывает
    // шесть защит, оставляя щит и счётчик убийств.
    let show_inside = cl.is_transport();
    Some(LeftBlock {
        icon: atlas.icon_material(&cl.sid, false),
        name: titled(atlas, &cl.sid, cid),
        hp,
        maxhp: cl.maxhp.max(1),
        count,
        info: true,
        kills,
        params: params_of(weapon, &cl.protection, false, kills, show_inside),
        texts: w
            .unit(rep)
            .filter(|_| show_inside)
            .map(|u| {
                vec![InfoText {
                    transport: true,
                    x: MINE_TEXT_X,
                    y: MINE_TEXT_Y,
                    lines: inside_lines(
                        atlas,
                        None,
                        u.passengers.len() as i64,
                        i64::from(cl.transport),
                        i64::from(u.add_transport),
                    ),
                }]
            })
            .unwrap_or_default(),
        reload,
    })
}

/// `TObjProp.bshowdelay` — показывать ли столбик перезарядки (`:842`).
///
/// ФЛАГА В ЯДРЕ НЕТ: `sim::UnitClass` его не несёт, хотя экстрактор его
/// извлекает (`extracted/units.ron`, ключ `bshowdelay`). Пока поля нет,
/// признак берётся так: столбик показывает тот, кто стреляет СНАРЯДОМ —
/// `objprop.weapon[i].weaponid <> 0` ([`sim::weapon::WEAPON_NONE`] значит
/// «урона снаряда нет, бьёт мгновенно»: пика, сабля, штык).
///
/// Это не подгон под ответ, а смысл: «перезарядка» бывает у огнестрела, лука
/// и артиллерии, и ровно они несут снаряд. Совпадение с флагом ПОЛНОЕ на всей
/// поставке — сверяется тестом `reload_gate_matches_bshowdelay_on_shipped_data`
/// по каждому классу. Дальнобойность в гейт не годится: у польского и
/// турецкого пикинёра пика достаёт на 2.06 тайла, а у священника «дальность»
/// — радиус обращения (6.5…9.4), и `bshowdelay` у всех шестерых ложный.
///
/// Признак ОДИН на юнитов и на здания, потому что и флаг в оригинале один:
/// три из восемнадцати присваиваний `objprop.bshowdelay := True` — постройки,
/// и это не «миссионные», как решила разведка, а обычные стреляющие здания:
/// ПОРТ (`unit.script:2168`, `SetObjBuildingBaseSettings(..., gc_obj_usage_port)`
/// на `:2153`, пушка `:2158`), БАШНЯ (`:2237`, `usage_tower` на `:2224`, пушка
/// `:2227`) и блокгауз `misblg`/`misblg2` (`:2551`, `usage_tower` на `:2540`,
/// `weaponsid := 'SHOTBLOCKHOUSE'` на `:2544`). Выделенная башня, только что
/// выстрелившая, столбик РИСУЕТ.
///
/// ДОЛГ ЯДРА: `UnitClass::show_delay` и `BuildingClass::show_delay` из
/// `spec.extra["bshowdelay"]` — тогда признак станет точным по определению, а
/// не по совпадению.
pub(super) fn shows_delay(weapon: Option<&sim::class::WeaponClass>) -> bool {
    weapon.is_some_and(|wp| wp.weapon_type != sim::weapon::WEAPON_NONE)
}

/// Высота столбика по оружию и текущему `attackdelay` — общий хвост веток
/// юнита и здания (`showunitcontrol.inc:842-848`).
fn reload_of(weapon: Option<&sim::class::WeaponClass>, delay: u16, alpha: f32) -> Option<f32> {
    if !shows_delay(weapon) {
        return None;
    }
    let max = weapon.map(|wp| wp.pause_ticks).unwrap_or(0);
    (max > 0).then(|| reload_height(delay, max, alpha))
}

/// Левый блок для здания (`bshowunitinfo` выключен у недостроя, `:650, 727`).
#[allow(clippy::too_many_arguments)] // левому блоку нужны мир, класс и кадр
pub(super) fn building_left(
    w: &sim::World,
    id: BuildingId,
    cid: Option<u8>,
    atlas: &HudAtlasRes,
    kills: u32,
    alpha: f32,
) -> Option<LeftBlock> {
    let b = w.building(id)?;
    let bc = w.building_classes.get(b.class as usize)?;
    let mut texts = Vec::new();
    // Оба текстовых блока лежат у оригинала внутри
    // `if (TObj(pobj).bbuilt) or (bmorethenonetype)` (`:727`, закрывается на
    // `:1808`), а их собственные флаги требуют ОДНОГО типа (`:651`, `:665`) —
    // значит условие сводится к `bbuilt`. Фундамент шахты не показывает ни
    // «Внутри», ни лимитов.
    let show_inside = b.built && bc.peasant_absorber > 0;
    // `bshowinside = (not bmorethenonetype) and babsorberexists` (`:651`), где
    // `babsorberexists` — `peasantabsorber > 0 or transport > 0` (`:485`).
    // Транспортный вариант обрабатывает unit_left.
    if show_inside {
        texts.push(InfoText {
            transport: false,
            x: MINE_TEXT_X,
            y: MINE_TEXT_Y,
            lines: inside_lines(
                atlas,
                mine_restype(&bc.sid),
                b.inside.len() as i64,
                i64::from(bc.peasant_absorber),
                i64::from(b.add_peasant_absorber),
            ),
        });
    }
    // `bshowartlimits = (not bmorethenonetype) and bartdepo` (`:665`), где
    // `bartdepo` — `TObjProp.bartdepo` (`:496`), а он ставится там же, где
    // заполняется `artdepo[]` (`unit.script:2441-2445`): «депо, если даёт хоть
    // один слот». Поэтому гейт здесь — ненулевой массив, второго признака
    // ядру не нужно.
    if b.built && bc.artdepo.iter().any(|v| *v > 0) {
        texts.push(InfoText {
            transport: false,
            x: ART_TEXT_X,
            y: ART_TEXT_Y,
            lines: artlimit_lines(
                atlas,
                &bc.artdepo,
                // Оригинал берёт счёт у ИНТЕРФЕЙСНОГО игрока
                // (`plInd` из `GetPlayerHandleInterfaceIO`, `:196-197`), а не
                // у владельца здания. Совпадает: чужой объект в выделение не
                // попадает никогда (`onselection.inc:43`), поэтому
                // `b.owner` — тот же игрок.
                |i| sim::access::art_count(w, b.owner, i),
                |i| sim::access::art_limit(w, b.owner, i),
            ),
        });
    }
    Some(LeftBlock {
        icon: atlas.icon_material(&bc.sid, true),
        // У здания нация своя (`BuildingClass::cid`), общие постройки
        // (`eurmil`, `eursto`) её не имеют — тогда подписи нации нет.
        name: titled(atlas, &bc.sid, bc.cid.or(cid).filter(|_| bc.cid.is_some())),
        hp: b.hp,
        maxhp: bc.maxhp.max(1),
        count: 1,
        info: b.built,
        kills,
        params: params_of(None, &bc.protection, true, kills, show_inside),
        texts,
        // Ветка `:842` читает `bshowdelay` ВЫДЕЛЕННОГО объекта, а он бывает и
        // зданием: порт, башня и блокгауз этот флаг несут (см. [`shows_delay`]).
        // `attackdelay` здания — `Building::cooldown` (`sim/building.rs:885`,
        // тик снимает `building_combat.rs:46`, выстрел ставит `:211`).
        reload: reload_of(bc.weapon.as_ref(), b.cooldown, alpha),
    })
}

/// Кадр панели. Пустая модель — панель скрыта (`:565-574`: без выделения дети
/// корня удаляются целиком).
#[allow(clippy::too_many_arguments)] // кадр панели читает мир, выделение и режимы
pub(super) fn build_model(
    w: &sim::World,
    game: &Game,
    sel: &SelRes,
    res: &mut PanelRes,
    atlas: &HudAtlasRes,
    view_width: f32,
    // `gbool_gui_goinattackmode` и `gbool_gui_guardmode` — защёлки режимов
    // курсора: по ним стоя́т рамки «нажато» кнопок `unit|attack` (`:1493`) и
    // `unit|guard` (`:1497`).
    attack_mode: bool,
    guard_mode: bool,
    // `gPlayer[plInd].counter.idlepeasants` / `…idlemines` (`:1759`, `:1777`)
    // — тот же счётчик, что показывает лента ресурсов ([`crate::resbar`]).
    idle: &crate::resbar::IdleRes,
) -> PanelModel {
    // `cMaxControlBtnCount` пересчитывается по ширине области вывода
    // (`showunitcontrol.inc:53`), а не берётся числом: у оригинала это `var`
    // модуля, значение которого движок обновляет при смене режима.
    let max_columns = max_control_btn_count(view_width);
    let Some(side) = game.play_side() else {
        return PanelModel::default();
    };
    let placing = res.placing;
    let wall_class = res.wall.as_ref().map(|d| d.class);
    let cid = Some(w.player(side).nation);
    // `sumkills` считается ДО ветвления и одинаково для юнита и для здания:
    // оригинал набирает его теми же двумя проходами (`:309-386`) до того, как
    // решит, что показывать слева.
    let kills = client::logic::killcount::selection_kills(w, &sel.current, &sel.buildings);
    // Выделены здания: левый блок + сетка найма (юниты в этот момент сняты).
    let btypes = building_types(&sel.buildings, w);
    if let Some((_, _, id)) = btypes.first() {
        res.show_object((true, id.index, id.generation));
    }
    if btypes.len() > 1 {
        // `bmorethenonetype` (`showunitcontrol.inc:388-389`): типов больше
        // одного — сетка найма, апгрейды, портрет и параметры выключаются
        // (`:645-651`), вместо них список типов (`bshowunitslist`, `:644`).
        return type_list_model(
            w,
            &btypes,
            atlas,
            SlotAction::SelectBuildingType,
            max_columns,
            0,
        );
    }
    if let Some(id) = building_rep(w, &sel.buildings) {
        if let Some(mut left) = building_left(w, id, cid, atlas, kills, game.alpha) {
            // Число в левом блоке — `gSelection[cid][id].count` (`:718`), то
            // есть сколько ПОСТРОЕК этого типа выделено, а не всегда 1.
            left.count = btypes.first().map(|(_, n, _)| *n).unwrap_or(1);
            if super::market::selected_market(w, side, sel).is_some() {
                return PanelModel {
                    left: Some(left),
                    columns: super::market::columns(view_width),
                    ..PanelModel::default()
                };
            }
            let slots = if left.info {
                // Справочник нации нужен клетке посева: `field` — не класс
                // юнита, в `produces` ядра его нет (см. [`seed_slot`]).
                let nation = cid.map(|c| res.nation_of(c).clone());
                let mut slots = building_slots(
                    w,
                    side,
                    id,
                    &sel.buildings,
                    atlas,
                    nation.as_ref(),
                    max_columns,
                );
                // Апгрейды встают в ТУ ЖЕ сетку, что и найм: у оригинала это
                // два независимых флага панели (`bshowproduce`/`bshowupgrade`,
                // `:645-646`) с общим `elmControl`.
                // У стен даже подходящий средний сегмент не даёт кнопку
                // ворот при групповом выборе (showunitcontrol.inc:1909–1910).
                let wall_group = btypes.first().is_some_and(|&((_, class), count, _)| {
                    count > 1 && w.building_classes[class as usize].is_wall()
                });
                if !wall_group {
                    slots.extend(upgrade_slots(w, side, id, &sel.buildings, atlas));
                }
                // Ворота: кнопки «открыть»/«закрыть» — клетки той же сетки.
                slots.extend(gate_slots(w, id, atlas));
                // Ряд управления башни: обстрел точки и «атаковать / не
                // атаковать» (`:1721-1726`, кирпич N-K112).
                slots.extend(building_control_slots(w, &sel.buildings, atlas));
                slots
            } else {
                Vec::new() // недострой ничего не нанимает
            };
            // Простой крестьян и шахт — клетки той же сетки со своим гейтом
            // по `usage` (`:1744`), но ВНУТРИ блока достроенности
            // `:727-728…:1994`: `:1729` глубже `:731`, в `else`
            // (`:1188-1189`) рыночной развилки `:1031`. При `not
            // bmorethenonetype` (`:1744`) гейт `:727` равен `bbuilt`, то есть
            // ровно `bshowunitinfo` (`:650`) — отсюда `left.info`. Сюда
            // доходит только выделение ОДНОГО типа: ветка `bmorethenonetype`
            // вышла раньше.
            let usage = w
                .building(id)
                .and_then(|b| w.building_classes.get(b.class as usize))
                .map(|bc| bc.usage)
                .unwrap_or_default();
            let mut slots = slots;
            slots.extend(idle_slots(
                left.info,
                usage,
                idle.count(IdleKind::Peasants),
                idle.count(IdleKind::Mines),
                atlas,
            ));
            let columns = slots
                .iter()
                .map(|s| (s.gx as isize + 1).max(0) as usize)
                .max()
                .unwrap_or(0);
            return PanelModel {
                left: Some(left),
                slots,
                columns,
                // Полоска удержания — свойство ОТРЯДА, у здания её нет.
                hold: None,
            };
        }
    }
    // Выделение глазами оригинала — ДВА списка (кирпич N-C78): отряды
    // (`gSelectedSquads`, `:220-235`, `:309-352`) и одиночки
    // (`gSelectedObjects` → `gSelection[cid][id]`, `:364-386`). Бойцы отрядов
    // во второй не входят ([`selection_types`]).
    let squads = selected_squads(w, &sel.current, side);
    let mut types = selection_types(&sel.current, game);
    if let ([], [(class, _, rep)]) = (squads.as_slice(), types.as_mut_slice()) {
        if w.classes[*class as usize].is_transport() {
            *rep = ferry_rep(w, &sel.current, *rep);
        }
    }
    // Показан ДРУГОЙ объект — счётчик строя обнуляется (`:1425-1429`).
    // Представитель (`goHnd`) — юнит выделенного отряда (`:229-235`, у
    // нескольких побеждает последний, `psquad` переприсваивается в цикле)
    // либо первый тип одиночек; в ветке списка типов он тот же —
    // `gint_gui_prevshowunitcontrolunituid` запоминает любой показанный
    // объект, хоть юнита, хоть постройку (`:2024`).
    let shown = squads
        .last()
        .map(|sq| sq.rep)
        .or_else(|| types.first().map(|(_, _, rep)| *rep));
    if let Some(rep) = shown {
        res.show_object((false, rep.index, rep.generation));
    }
    // Состав выделения и гейты ряда управления — те же, что у клавиш
    // ([`hotkeys::buttons`] — построчный перенос `:1413-1421`): у оригинала
    // кнопка и хоткей физически ОДИН шорткат, значит и гейт обязан быть один.
    // `building` тут всегда `false` — до этой строки доходит только выделение
    // без построек (ветка зданий вышла выше), а `bbuildingexists` гасит ряд
    // целиком (`:1409`).
    let info = hotkeys::selection_info(&sel.current, &game.units, false, |c| {
        w.classes
            .get(c as usize)
            .is_some_and(|cl| !cl.weapons.is_empty() || cl.weapon.is_some())
    });
    // ПАНЕЛЬ ОФИЦЕРА в модели оригинала (кирпичи N-K88/N-C48): состав
    // набирается радиусом В МИРЕ, а выделен при этом ОДИН офицер, поэтому и
    // ищется он у представителя панели (`gint_gui_unitcontroluid`, `:578`),
    // и только при однородном выделении: весь поиск офицера и барабанщика
    // лежит под `if (not bmorethenonetype)` (`:504`). Справочник нации
    // берётся у `res` по ссылке `&mut`, а замыкание ниже держит его уже
    // неизменяемым, поэтому панель считается ДО замыкания.
    let selected = res.formation_selected;
    let decrease = res.formation_decrease;
    let officer = match (types.len(), types.first(), cid) {
        // `bmorethenonetype` (`:504`) — в том числе «одиночка при отряде»
        // (`or (bsquadexists)`, `:388`): офицер рядом с чужим отрядом полосы
        // не раскрывает.
        (1, Some((_, _, rep)), Some(c)) if !info.more_than_one_type() => {
            // Счётчики кандидатов считаются только при выбранном строе
            // (`:1432`): без него полосы нет и считать нечего.
            orders::officer_panel(w, *rep, c, res.nation_of(c), selected.is_some())
        }
        _ => None,
    };
    let btns = hotkeys::buttons(&info, officer.is_some());
    // Свойства показанного объекта goHnd (`:608-610,664-666`). У отряда
    // это класс представителя (`:229-235`), у офицера — его собственный.
    let rep_class = shown
        .and_then(|rep| w.unit(rep))
        .and_then(|u| w.classes.get(u.class as usize));
    // Ветка одного типа. Собранный отряд меняет строй без панели набора
    // и без проверки барабанщика (`showunitcontrol.inc:1537-1560`, N-C145).
    // Род войск в обоих случаях задаёт класс показанного объекта goHnd.
    let form_slots = || -> Vec<Slot> {
        let Some(class) = rep_class else {
            return Vec::new();
        };
        let branch = form_branch(class);
        if info.squad_exists() && btns.squadrank {
            return formation_buttons(branch, atlas, true);
        }
        let Some(panel) = officer.as_ref() else {
            return Vec::new();
        };
        // Барабанщика рядом нет — тройка создаётся, но выключена и накрыта
        // чёрной плашкой (`:1616-1623`); полосы состава нет (`bVisible`
        // требует `bdrummerexists`, `:1634`), пары «−/+» нет
        // (`bShowAvailableSquads`, `:1424`). Кирпич N-C47.
        if !panel.drummer {
            return drummerless_slots(branch, atlas);
        }
        let mut v = formation_slots(panel, branch, atlas, decrease, selected);
        v.extend(roster_slots(
            panel,
            branch,
            selected,
            decrease,
            atlas,
            view_width,
            max_columns,
        ));
        v
    };
    let artprepare = rep_class.is_some_and(|c| c.bartprepare);
    let transport = rep_class.is_some_and(|c| c.usage == USAGE_TRANSPORT);
    // Полоска удержания живёт на кнопке `unit|standground` и читает `psquad`
    // (`if (bsquadunit)`, `:1478-1490`) — ПОСЛЕДНИЙ выделенный отряд по
    // списку игрока (`:220-228`), и в ветке списка типов тоже.
    let hold = squads
        .last()
        .and_then(|sq| w.squads.get(sq.squad as usize))
        .and_then(hold_bar);
    // Один вид — либо ОДИН отряд без одиночек (`bsquadunit`, `:601-603`),
    // либо один тип одиночек без отрядов; всё остальное — `bmorethenonetype`
    // (`:325-326` два отряда, `:388` одиночка при отряде, `:388` два типа).
    let single = match (squads.as_slice(), types.as_slice()) {
        ([], []) => return PanelModel::default(),
        ([sq], []) => Some((sq.class, sq.count, sq.rep)),
        ([], [t]) => Some(*t),
        _ => None,
    };
    match single {
        Some((class, count, rep)) => {
            let sid = w
                .classes
                .get(class as usize)
                .map(|c| c.sid.clone())
                .unwrap_or_default();
            // Нация объекта — та, чью таблицу производства он использует.
            let cid = producer_nation(res, w.player(side).nation, &sid).or(cid);
            // Счётчик слева у отряда — `_unit_GetSquadUnitCount(psquad)`
            // (`:715-716`), у одиночек — `gSelection[cid][id].count` (`:718`).
            let left = unit_left(w, rep, class, count, cid, atlas, kills, game.alpha);
            let mut slots = peasant_slots(w, side, &sid, res, atlas, placing, wall_class);
            // `bshowcontrol := (not bshowproduce) or (bgateexists and ...)`
            // (`:647`): ворот у ЮНИТА не бывает, значит ряд управления и
            // кнопки строя показываются ровно тогда, когда пуста сетка
            // стройки. `bshowproduce` (`:645`) — это «у sid есть запись
            // fixedproduce», а она есть только у крестьянина, и раскрывает её
            // [`peasant_slots`].
            if slots.is_empty() {
                slots = control_slots(
                    &info,
                    &btns,
                    artprepare,
                    transport,
                    attack_mode,
                    guard_mode,
                    atlas,
                );
                // Тройка строя и полоса состава — ветка ОДНОГО типа: у
                // оригинала офицер выделен один, а `bmorethenonetype` гасит
                // и кнопки (`:1596`), и сам поиск офицера (`:504`). Сетка
                // построек при этом пуста (офицер не строит).
                slots.extend(form_slots());
            }
            if transport {
                slots.extend(ferry_upgrade_slot(w, side, rep, &sel.current, atlas));
            }
            let columns = slots
                .iter()
                .map(|s| (s.gx as isize + 1).max(0) as usize)
                .max()
                .unwrap_or(0);
            PanelModel {
                left,
                slots,
                columns,
                hold,
            }
        }
        None => {
            // Больше одного типа: левый блок сворачивается (`bshowuniticon =
            // false`), в сетке — список: сперва клетки выделенных ОТРЯДОВ
            // (`:937-975`), за ними по тому же счётчику `ind` (`:934`) типы
            // одиночек с количествами (`:978-1003`), не более двух рядов
            // (`:951, 985`).
            let lead = squad_slots(w, &squads, atlas, max_columns);
            let mut model = type_list_model(
                w,
                &types,
                atlas,
                SlotAction::SelectType,
                max_columns,
                squads.len(),
            );
            model.slots.splice(0..0, lead);
            // `bmorethenonetype` гасит `bshowproduce` (`:645`), а тот поднимает
            // `bshowcontrol` (`:647`): смешанное выделение показывает ряд
            // управления ПОВЕРХ списка типов — у оригинала так же, ряды 0 и 1
            // у списка и у клеток (0,1)/(1,1)/(4,1)/(5,1) общие.
            model.slots.extend(control_slots(
                &info,
                &btns,
                artprepare,
                transport,
                attack_mode,
                guard_mode,
                atlas,
            ));
            // Кнопок строя тут НЕТ: `bmorethenonetype` гасит всю тройку
            // (`(bsquadexists or bOfficer) and (not bmorethenonetype)`,
            // `:1596`, `:1602-1603`) и закрывает поиск офицера с барабанщиком
            // (`:504`). До кирпича N-C48 они здесь стояли — состав приходил
            // из выделения, и «офицер + барабанщик + рота» всегда попадали в
            // эту ветку (снятое отступление `squad-search-radius-24`).
            model.columns = model
                .slots
                .iter()
                .map(|s| (s.gx as isize + 1).max(0) as usize)
                .max()
                .unwrap_or(0);
            model.hold = hold;
            model
        }
    }
}

/// `gc_obj_usage_transport` (dmscript.global:336).
const USAGE_TRANSPORT: i64 = 29;

/// Ширина полоски удержания на кнопке `unit|standground` в ДОЛЯХ кнопки
/// (`showunitcontrol.inc:1478-1490`); `None` — полоски нет вовсе.
///
/// ```text
/// if (fHoldModeProgress > 0) { width := RoundUp(width*fHoldModeProgress); visible }
/// else if (fHoldMode)        { visible }          // ширина остаётся полной
/// ```
///
/// `fHoldModeProgress` — доля 0..1 (`readlansyncdata.inc:56`: `squadtime/255`),
/// у нас это счётчик тиков [`sim::squad::Squad::hold_progress`] к потолку
/// `sim::squad::HOLD_TICKS` (750 тиков = 37.5 с оригинала,
/// `dmscript.global:180`). Умножение на 46 px и округление ВВЕРХ
/// (`_misc_RoundUp`) — [`hold_bar_width`].
pub(super) fn hold_bar(sq: &sim::squad::Squad) -> Option<f32> {
    if sq.hold_progress > 0 {
        let p = f32::from(sq.hold_progress) / f32::from(sim::squad::HOLD_TICKS);
        return Some(p.clamp(0.0, 1.0));
    }
    // `fHoldMode` без прогресса — полоска во всю ширину кнопки.
    sq.hold.then_some(1.0)
}

/// Ширина полоски удержания в пикселях: `_misc_RoundUp(width·fHoldModeProgress)`
/// (`showunitcontrol.inc:1482`) при ширине кнопки
/// `width = GetGUIElementWidth(btnHnd)` = [`ICON`] (`:1476`). `None` —
/// полоски нет: `bvisible` остался ложным и узел прячется
/// (`SetGUIElementVisible(elmHnd, bvisible)`, `:1490`).
///
/// Отдельной функцией, а не строкой внутри [`super::systems::update`], чтобы
/// сторож полоски звал ЭТОТ код, а не повторял формулу у себя.
pub(super) fn hold_bar_width(hold: Option<f32>) -> Option<f32> {
    hold.map(|p| (ICON * p).ceil().clamp(0.0, ICON))
}

/// Список типов выделения вместо сетки — ветка `bmorethenonetype`
/// (`bshowunitslist`, `showunitcontrol.inc:644`; сама сетка иконок с
/// количествами — `:932-1004`).
///
/// Раскладка дословная: `x = ind mod cMaxControlBtnCount`,
/// `y = ind div cMaxControlBtnCount` (`:948-949`, `:982-983`), рядов не более
/// двух — клетка с `y > 1` не рисуется и обрывает обход (`:951`, `:985`).
/// Ширину ряда даёт [`max_control_btn_count`] от ширины окна (`:53`): при
/// 1920 это 31 клетка, при 1280 — 17.
///
/// `ind` в оригинале объявлен ОДИН на два цикла (`:934`): сначала по нему
/// раздаются клетки ВЫДЕЛЕННЫХ ОТРЯДОВ (`:937-969`, каждая двигает `ind` на
/// `:969`), и только потом по тому же счётчику идут типы (`:978-1003`).
/// Поэтому список типов начинается не с нуля, а с `first` — числа клеток
/// отрядов ([`squad_slots`], кирпич N-C78); у построек и у выделения без
/// отрядов это ноль.
///
/// Одна и та же для войск и для построек: у оригинала это один проход по
/// `gSelection[cid][id]`, а `bbuilding` решает лишь, из какого атласа брать
/// иконку.
///
/// ПОРЯДОК КЛЕТОК — КАТАЛОЖНЫЙ, а не порядок набора: `:978-985` обходит
/// `for i := 0 to gc_MaxCountryCount-1` × `for j := 0 to gc_country_maxmembers-1`,
/// то есть таблицу справочника, и клетка `ind` растёт по ней. Для зданий
/// сортируем по cid и индексу класса, для юнитов — по индексу класса.
pub(super) fn type_list_model<K: Copy + Ord, T: Copy>(
    w: &sim::World,
    types: &[(K, i64, T)],
    atlas: &HudAtlasRes,
    action: impl Fn(K) -> SlotAction,
    max_columns: usize,
    first: usize,
) -> PanelModel {
    let mut types = types.to_vec();
    types.sort_by_key(|(key, _, _)| *key);
    let mut slots = Vec::new();
    for (i, (key, count, _)) in types.iter().enumerate() {
        let i = first + i;
        let gy = i / max_columns;
        if gy >= MAX_ROWS {
            break;
        }
        let action = action(*key);
        let (sid, buildings) = match action {
            SlotAction::SelectBuildingType((_, class)) => (
                w.building_classes
                    .get(class as usize)
                    .map(|c| c.sid.as_str())
                    .unwrap_or(""),
                true,
            ),
            SlotAction::SelectType(class) => (
                w.classes
                    .get(class as usize)
                    .map(|c| c.sid.as_str())
                    .unwrap_or(""),
                false,
            ),
            _ => unreachable!("список типов содержит только действия выбора типа"),
        };
        slots.push(Slot {
            gx: (i % max_columns) as i8,
            gy: gy as u8,
            icon: atlas.icon_material(sid, buildings),
            action,
            blend: 1.0,
            dim: 1.0,
            level: 0,
            picked: false,
            queue: (None, 0, 0),
            count: *count,
            number: 0,
            enabled: true,
        });
    }
    let columns = slots
        .iter()
        .map(|s| (s.gx as isize + 1).max(0) as usize)
        .max()
        .unwrap_or(0);
    PanelModel {
        left: None,
        slots,
        columns,
        // Список типов сам полоски не несёт: её ставит вызывающий, если
        // представитель выделения стои́т в отряде.
        hold: None,
    }
}
