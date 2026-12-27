//! Клетки ВЫДЕЛЕННЫХ ОТРЯДОВ в списке типов (кирпич N-C78):
//! `showunitcontrol.inc:934-975` — общий счётчик `ind`, иконка
//! представителя (`_unit_GetSquadUnit`, `:944`), число рядовых (`:962`),
//! номер `i+1` с тенью (`:967-968`), тег `cBaseTagSelectSquad+i` (`:960`);
//! модель выделения — `onselection.inc:64-137` (бойцы отрядов в
//! `gSelectedObjects` не попадают); ветвление `bmorethenonetype` —
//! `:325-326`, `:388-389`; клик — `eventunitcontrol.inc:84-113`.

use super::*;

use sim::squad::Squad;
use sim::{Fx, Map, V2};

#[test]
fn squad_mask_ignores_reused_slots_and_preserves_owner_rank() {
    let (mut w, _, [first, second], members, _) = stand();
    let a = members[0];
    let b = w.squads[usize::from(second)].soldiers[0];
    let stale = UnitId {
        generation: a.generation + 1,
        ..a
    };
    let one = selected_squads(&w, &[b, stale, b], 0);
    assert_eq!(one.len(), 1);
    assert_eq!((one[0].squad, one[0].index), (second, 1));
    let both = selected_squads(&w, &[b, a, b], 0);
    assert_eq!([both[0].squad, both[1].squad], [first, second]);
    w.squads[usize::from(first)].owner = 1;
    let one = selected_squads(&w, &[a, b], 0);
    assert_eq!(one.len(), 1);
    assert_eq!((one[0].squad, one[0].index), (second, 0));
}

#[test]
#[ignore = "N-P12: release, --test-threads=1 --nocapture"]
fn np12_panel_cost() {
    let mut w = sim::World::new(1, Map::open(256, 256), sim::scenario::m1_classes());
    let ids: Vec<_> = (0..20_000)
        .map(|i| w.spawn(0, 0, Map::tile_center(i % 200, i / 200)))
        .collect();
    for soldiers in ids.chunks_exact(40) {
        make_squad(&mut w, soldiers.to_vec(), None, None);
    }
    let sel = &ids[..10_000];
    let selected = selected_squads(&w, sel, 0);
    assert_eq!(selected.len(), 250);
    assert!(selected.iter().enumerate().all(|(i, sq)| {
        sq.index == i && sq.rep == ids[(i + 1) * 40 - 1] && sq.squad as usize == i
    }));
    crate::game::tests::np12_time("panel 500 squads", || {
        std::hint::black_box(selected_squads(&w, sel, 0));
    });
    let units = client::logic::view_units(&w);
    assert_eq!(client::logic::select::expand_squads(&units, sel), sel);
    crate::game::tests::np12_time("expand 250/500", || {
        std::hint::black_box(client::logic::select::expand_squads(&units, sel));
    });
}

/// Отряд-заготовка: рядовые в `soldiers`, командиры — отдельными полями,
/// как у ядра.
fn make_squad(
    w: &mut sim::World,
    soldiers: Vec<UnitId>,
    officer: Option<UnitId>,
    drummer: Option<UnitId>,
) -> u16 {
    w.squads.push(Squad {
        alive: true,
        owner: 0,
        kind: FormationKind::Line,
        formation: 0,
        base_count: soldiers.len() as u32,
        soldiers: soldiers.clone(),
        officer,
        drummer,
        dir: V2::new(Fx::from_num(0), Fx::from_num(1)),
        grid: Vec::new(),
        need_rebuild: false,
        stand_ground: false,
        aggressive: false,
        hold: false,
        hold_progress: 0,
        moving: false,
        bonus: [0; 4],
    });
    let ind = (w.squads.len() - 1) as u16;
    for id in soldiers.into_iter().chain(officer).chain(drummer) {
        if let Some(u) = w.units.get_mut(id.index as usize) {
            u.squad = Some(ind);
        }
    }
    ind
}

fn spawn(w: &mut sim::World, class: u16, x: i64) -> UnitId {
    w.spawn(0, class, V2::new(Fx::from_num(x), Fx::from_num(10)))
}

fn class_of(w: &sim::World, sid: &str) -> u16 {
    w.classes
        .iter()
        .position(|c| c.sid == sid)
        .unwrap_or_else(|| panic!("класса {sid} нет в m1_classes")) as u16
}

/// Стенд: два пехотных отряда (пикинёры с офицером и барабанщиком, мушкетёры
/// без командиров) и два вольных лучника. Возвращает мир, взгляд клиента и
/// (индексы отрядов, членов первого отряда, лучников).
#[allow(clippy::type_complexity)]
fn stand() -> (sim::World, Game, [u16; 2], Vec<UnitId>, Vec<UnitId>) {
    let mut w = sim::World::new(1, Map::open(64, 64), sim::scenario::m1_classes());
    let pike = class_of(&w, "pikeman");
    let musk = class_of(&w, "musketeer");
    let off = class_of(&w, "officer");
    let drum = class_of(&w, "drummer");
    let arch = class_of(&w, "archer");
    let p1 = spawn(&mut w, pike, 10);
    let p2 = spawn(&mut w, pike, 11);
    let p3 = spawn(&mut w, pike, 12);
    let o = spawn(&mut w, off, 13);
    let d = spawn(&mut w, drum, 14);
    let s1 = make_squad(&mut w, vec![p1, p2, p3], Some(o), Some(d));
    let m1 = spawn(&mut w, musk, 20);
    let m2 = spawn(&mut w, musk, 21);
    let s2 = make_squad(&mut w, vec![m1, m2], None, None);
    let a1 = spawn(&mut w, arch, 30);
    let a2 = spawn(&mut w, arch, 31);
    let mut game = Game::new();
    game.side = Some(0);
    game.units = client::logic::view_units(&w);
    (w, game, [s1, s2], vec![p1, p2, p3, o, d], vec![a1, a2])
}

fn model(w: &sim::World, game: &Game, current: Vec<UnitId>) -> PanelModel {
    let mut sel = SelRes::default();
    sel.current = current;
    let mut res = PanelRes::default();
    build_model(
        w,
        game,
        &sel,
        &mut res,
        &HudAtlasRes::default(),
        1920.0,
        false,
        false,
        &crate::resbar::IdleRes::default(),
    )
}

#[test]
fn soldier_panel_reuses_nations_across_frames() {
    let (w, game, _, _, archers) = stand();
    let mut sel = SelRes::default();
    sel.current = archers;
    let atlas = HudAtlasRes::default();
    let idle = crate::resbar::IdleRes::default();
    let mut res = PanelRes::default();
    let draw =
        |res: &mut PanelRes| build_model(&w, &game, &sel, res, &atlas, 1920.0, false, false, &idle);
    let first = draw(&mut res);
    assert!(!first.is_empty());
    let countries = 0..sim::nation::MAX_COUNTRY_COUNT_RELEASE;
    assert!(res.cache.keys().copied().eq(countries.clone()));
    let mut costs = Vec::new();
    for _ in 0..100 {
        let start = std::time::Instant::now();
        let panel = draw(&mut res);
        costs.push(start.elapsed().as_nanos());
        assert_eq!(panel, first);
    }
    assert!(res.cache.keys().copied().eq(countries));
    costs.sort_unstable();
    println!("panel median/p95 ns: {}/{}", costs[50], costs[95]);
}

/// Бойцы отряда в `gSelectedObjects` не попадают (`onselection.inc:64`,
/// `:121-137`): список типов их не считает, а выделенные отряды даёт
/// [`selected_squads`] — по одному на отряд, в порядке списка игрока.
#[test]
fn squad_members_leave_the_type_list_and_squads_are_listed_once() {
    let (w, game, [s1, s2], members, archers) = stand();
    let mut sel = members.clone();
    sel.extend(archers.iter().copied());
    let types = selection_types(&sel, &game);
    assert_eq!(
        types.len(),
        1,
        "из типов остались только лучники: {types:?}"
    );
    assert_eq!(types[0].1, 2);
    let squads = selected_squads(&w, &sel, 0);
    assert_eq!(squads.len(), 1, "выделен один отряд");
    assert_eq!(squads[0].squad, s1);
    assert_eq!(
        squads[0].index, 0,
        "первый отряд игрока — номер 0, подпись 1"
    );
    // `_unit_GetSquadUnitCount`: рядовые без офицера и барабанщика.
    assert_eq!(squads[0].count, 3);
    // Представитель — последний рядовой (`TSquad.Get(GetCount-1)`).
    assert_eq!(squads[0].rep, members[2]);
    assert_eq!(squads[0].class, class_of(&w, "pikeman"));
    // Второй отряд, выделенный один: номер 1 → подпись «2».
    let m = w.squads[s2 as usize].soldiers.clone();
    let only = selected_squads(&w, &m, 0);
    assert_eq!(only.len(), 1);
    assert_eq!(only[0].index, 1);
    assert_eq!(only[0].count, 2);
}

/// Одна клетка на отряд: иконка представителя, счётчик рядовых сверху
/// слева, номер `i+1`, тег отряда; за ней — типы по ТОМУ ЖЕ `ind`
/// (`:934`, `:969`, `:1003`).
#[test]
fn a_selected_squad_is_one_cell_ahead_of_the_types() {
    let (w, game, [s1, _], members, archers) = stand();
    let mut sel = members.clone();
    sel.extend(archers.iter().copied());
    let m = model(&w, &game, sel);
    assert!(m.left.is_none(), "смешанное выделение — левый блок свёрнут");
    assert!(!m
        .slots
        .iter()
        .any(|s| matches!(s.action, SlotAction::Form(..))));
    let cells: Vec<&Slot> = m
        .slots
        .iter()
        .filter(|s| {
            matches!(
                s.action,
                SlotAction::SelectSquad(_) | SlotAction::SelectType(_)
            )
        })
        .collect();
    assert_eq!(cells.len(), 2, "клетка отряда и клетка лучников: {cells:?}");
    let sq = cells[0];
    assert_eq!(sq.action, SlotAction::SelectSquad(s1));
    assert_eq!((sq.gx, sq.gy), (0, 0));
    assert_eq!(sq.count, 3, "число рядовых (`:962`)");
    assert_eq!(sq.number, 1, "номер `i+1` (`:967`)");
    let ty = cells[1];
    assert_eq!(ty.action, SlotAction::SelectType(class_of(&w, "archer")));
    assert_eq!(
        (ty.gx, ty.gy),
        (1, 0),
        "тип идёт по общему счётчику — на клетку правее"
    );
    assert_eq!(ty.count, 2);
    assert_eq!(ty.number, 0, "номер только у отрядов");
    // Ряд управления поверх списка есть (смешанное выделение).
    assert!(m
        .slots
        .iter()
        .any(|s| matches!(s.action, SlotAction::Control(_))));
}

/// Два отряда без одиночек — `bmorethenonetype` по `squad<>lastsquad`
/// (`:325-326`): две клетки отрядов с номерами 1 и 2, типов нет.
#[test]
fn two_squads_give_two_numbered_cells() {
    let (w, game, [s1, s2], members, _) = stand();
    let mut sel = members.clone();
    sel.extend(w.squads[s2 as usize].soldiers.iter().copied());
    let m = model(&w, &game, sel);
    assert!(m.left.is_none());
    assert!(!m
        .slots
        .iter()
        .any(|s| matches!(s.action, SlotAction::Form(..))));
    let sq: Vec<(SlotAction, i8, i32, i64)> = m
        .slots
        .iter()
        .filter(|s| matches!(s.action, SlotAction::SelectSquad(_)))
        .map(|s| (s.action, s.gx, s.number, s.count))
        .collect();
    assert_eq!(
        sq,
        vec![
            (SlotAction::SelectSquad(s1), 0, 1, 3),
            (SlotAction::SelectSquad(s2), 1, 2, 2),
        ]
    );
    assert!(
        !m.slots
            .iter()
            .any(|s| matches!(s.action, SlotAction::SelectType(_))),
        "типов одиночек нет"
    );
}

/// Один отряд без одиночек — НЕ `bmorethenonetype`: ветка `bsquadunit`
/// (`:601-603`) с портретом представителя и счётчиком
/// `_unit_GetSquadUnitCount` слева (`:715-716`); клеток списка нет.
#[test]
fn a_lone_squad_is_the_single_kind_panel() {
    let (w, game, _, members, _) = stand();
    let m = model(&w, &game, members.clone());
    let left = m.left.as_ref().expect("левый блок отряда");
    assert_eq!(left.count, 3, "рядовые без командиров");
    assert_eq!(
        left.name,
        titled(&HudAtlasRes::default(), "pikeman", Some(0)),
        "портрет и имя — у представителя-рядового, а не у офицера"
    );
    assert!(
        !m.slots.iter().any(|s| matches!(
            s.action,
            SlotAction::SelectSquad(_) | SlotAction::SelectType(_)
        )),
        "списка типов у одного отряда нет: {:?}",
        m.slots
    );
}

/// `showunitcontrol.inc:1537-1560`: у собранного отряда есть свои кнопки
/// смены строя, в том числе после потери командиров. Полоса набора не нужна.
#[test]
fn a_formed_squad_has_live_formation_buttons() {
    let (w, game, [_, second], members, _) = stand();
    for sel in [members, w.squads[second as usize].soldiers.clone()] {
        let m = model(&w, &game, sel.clone());
        let buttons: Vec<_> = m
            .slots
            .iter()
            .filter_map(|slot| match slot.action {
                SlotAction::Form(kind, branch) => {
                    assert!(slot.enabled);
                    assert_eq!(branch, Branch::Infantry);
                    assert_eq!(
                        orders::set_formation_command(&sel, &game.units, kind),
                        Some(sim::Command::SetSquadFormation {
                            units: sel.clone(),
                            kind
                        })
                    );
                    Some((slot.gx, slot.gy, kind))
                }
                SlotAction::FormUnit(..) | SlotAction::FormSize(_) => {
                    panic!("лишняя кнопка набора")
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            buttons,
            [
                (6, 0, FormationKind::Line),
                (6, 1, FormationKind::Square),
                (6, 2, FormationKind::Kare),
            ]
        );
    }
}

/// Ветка отряда выбирает род войск по представителю, а не офицеру.
#[test]
fn squad_buttons_follow_the_representative_class() {
    let (mut w, game, _, members, _) = stand();
    let pike = class_of(&w, "pikeman") as usize;
    let buttons = |w: &sim::World| {
        model(w, &game, members.clone())
            .slots
            .into_iter()
            .filter_map(|slot| match slot.action {
                SlotAction::Form(kind, branch) => Some((slot.gy, kind, branch)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    w.classes[pike].usage = 8;
    tests_control::assert_cavalry_shortcuts(&model(&w, &game, members.clone()).slots);
    assert_eq!(
        buttons(&w),
        [
            (2, FormationKind::Line, Branch::Cavalry),
            (1, FormationKind::Square, Branch::Cavalry),
            (0, FormationKind::Kare, Branch::Cavalry),
        ]
    );
    w.classes[pike].usage = 0;
    w.classes[pike].artind = 0;
    assert_eq!(buttons(&w), [(0, FormationKind::Line, Branch::Artillery)]);
}

#[test]
fn squad_formation_hotkeys_send_only_visible_commands() {
    use hotkeys::{Action, Key, Mods};
    let (mut w, game, _, mut members, _) = stand();
    // Первым выбран офицер. Род войск всё равно задаёт показанный рядовой.
    members.rotate_right(2);
    let pike = class_of(&w, "pikeman") as usize;
    let info = hotkeys::selection_info(&members, &game.units, false, |_| true);
    let btns = hotkeys::buttons(&info, false);
    let commands = |w: &sim::World| {
        let branch = squad_form_branch(w, &game, &members).unwrap();
        [Key::J, Key::K, Key::L].map(|key| {
            hotkeys::actions(key, Mods::default())
                .into_iter()
                .find_map(|action| match action {
                    Action::Form(kind) if btns.formation_visible(kind, branch) => {
                        orders::set_formation_command(&members, &game.units, kind)
                    }
                    _ => None,
                })
        })
    };
    let command = |kind| {
        Some(Command::SetSquadFormation {
            units: members.clone(),
            kind,
        })
    };
    let all = [
        command(FormationKind::Line),
        command(FormationKind::Square),
        command(FormationKind::Kare),
    ];
    assert_eq!(commands(&w), all);
    w.classes[pike].usage = 8;
    assert_eq!(commands(&w), all);
    w.classes[pike].usage = 0;
    w.classes[pike].artind = 0;
    assert_eq!(commands(&w), [command(FormationKind::Line), None, None]);
}

/// Клик по клетке отряда (`eventunitcontrol.inc:84-113`): без модификаторов
/// — только этот отряд (`_control_SelectOnlySquad`, `:110`), с Ctrl — без
/// него (`:96-106`), Shift — не перенесён и ничего не делает.
#[test]
fn the_squad_cell_click_selects_or_drops_the_squad() {
    let src = include_str!("systems.rs").replace("\r\n", "\n");
    let code = src.split("#[cfg(test)]").next().expect("код до тестов");
    let branch = code
        .split("SlotAction::SelectSquad(squad) => {")
        .nth(1)
        .expect("ветка клетки отряда")
        .split("\n        }\n")
        .next()
        .expect("ветка закрыта");
    assert!(
        branch.contains("if lmb && !shift {"),
        "только ЛКМ (`:80-81`), Shift — долг `bshiftsel`"
    );
    assert!(branch.contains("if ctrl {"), "Ctrl — выбросить отряд");
    assert!(
        branch.contains("filter_selection("),
        "остаток после Ctrl проходит `_misc_SetUnitsToSelection` → `OnSelection`"
    );
    assert!(
        !branch.contains("is_empty()"),
        "пустой остаток СНИМАЕТ выделение (misc.script: `ClearGameManagerPickedObjects` до `count>0`)"
    );
}

/// Подсказка клетки — имя представителя (`:957-960`), у типов — имя типа
/// (`:996-998`).
#[test]
fn the_hints_are_unit_names() {
    let (w, _, [s1, _], _, _) = stand();
    let a = HudAtlasRes::default();
    assert_eq!(
        hints::cell_hint(SlotAction::SelectSquad(s1), true, &w, 0, &a),
        Some(a.unit_name("pikeman"))
    );
    let arch = class_of(&w, "archer");
    assert_eq!(
        hints::cell_hint(SlotAction::SelectType(arch), true, &w, 0, &a),
        Some(a.unit_name("archer"))
    );
}

/// Ширина клеток отрядов подчиняется тому же потолку рядов (`:951`): при
/// двух столбцах пять отрядов дают четыре клетки, типы за ними не рисуются.
#[test]
fn squad_cells_stop_at_the_second_row() {
    let mut w = sim::World::new(1, Map::open(64, 64), sim::scenario::m1_classes());
    let musk = class_of(&w, "musketeer");
    let mut sel = Vec::new();
    for i in 0..5 {
        let u = spawn(&mut w, musk, 10 + i);
        make_squad(&mut w, vec![u], None, None);
        sel.push(u);
    }
    let squads = selected_squads(&w, &sel, 0);
    assert_eq!(squads.len(), 5);
    let cells = squad_slots(&w, &squads, &HudAtlasRes::default(), 2);
    assert_eq!(cells.len(), 4);
    assert_eq!(
        cells.iter().map(|s| (s.gx, s.gy)).collect::<Vec<_>>(),
        vec![(0, 0), (1, 0), (0, 1), (1, 1)]
    );
    assert_eq!(
        cells.iter().map(|s| s.number).collect::<Vec<_>>(),
        vec![1, 2, 3, 4]
    );
    let types = type_list_model(
        &w,
        &[(musk, 1i64, ())],
        &HudAtlasRes::default(),
        SlotAction::SelectType,
        2,
        squads.len(),
    );
    assert!(
        types.slots.is_empty(),
        "типы за пределами двух рядов не рисуются"
    );
}
