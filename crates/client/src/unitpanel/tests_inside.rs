//! Тесты ряда «кто внутри» и поштучной выгрузки (кирпич N-C49):
//! `showunitcontrol.inc:364` и `:449-473`, `:530-549`, `:895-926` и клик
//! `eventunitcontrol.inc:248-320`.

use super::*;
use sim::Map;

fn atlas() -> HudAtlasRes {
    HudAtlasRes::default()
}

/// Стенд: `mines` золотых шахт нации 0, в `inside[i]` — столько крестьян.
/// Возвращает мир, список шахт и класс крестьянина.
fn stand(inside: &[usize]) -> Option<(sim::World, Vec<BuildingId>, u16)> {
    let mut w = super::tests_upgrades::live_world()?;
    let pea = sim::classgen::class_index(&w.classes, "peaaus")?;
    let mut ids = Vec::new();
    for (i, n) in inside.iter().enumerate() {
        let id = super::tests_upgrades::live_place(&mut w, "eurgol", 10 + 8 * i as i32, 10);
        for k in 0..*n {
            let u = w.spawn(0, pea, Map::tile_center(60 + k as i32, 60 + i as i32));
            w.buildings[id.index as usize].inside.push(u);
        }
        ids.push(id);
    }
    Some((w, ids, pea))
}

/// Ряд собирается со ВСЕГО выделения, а не с показанной постройки: цикл
/// набора идёт по `gSelectedObjects` (заголовок `showunitcontrol.inc:364`,
/// сбор списка `:449-473`), а
/// дубликаты схлопываются в одну клетку со счётчиком (`:534-549`,
/// `counter+1` на `:909`, `:925`).
#[test]
fn the_row_counts_the_whole_selection_in_one_cell() {
    let Some((w, ids, pea)) = stand(&[2, 1]) else {
        return;
    };
    let a = atlas();
    let one = building_slots(&w, 0, ids[0], std::slice::from_ref(&ids[0]), &a, None, 13);
    assert_eq!(one.len(), 1, "один тип внутри — одна клетка");
    assert_eq!(one[0].count, 2);
    let both = building_slots(&w, 0, ids[0], &ids, &a, None, 13);
    assert_eq!(
        both.len(),
        1,
        "две шахты, тот же тип — по-прежнему одна клетка"
    );
    assert_eq!(
        both[0].count, 3,
        "счётчик клетки — сумма по ВСЕМУ выделению (2 + 1)"
    );
    assert_eq!((both[0].gx, both[0].gy), (0, 0), "ряд один: x := i, y = 0");
    assert_eq!(both[0].action, SlotAction::GoOutside(pea));
    assert!(
        both[0].enabled,
        "клетка живая: `SetGUIElementEnabled` ей не зовут"
    );
}

/// Уже уходящие в ряд не попадают: оригинал пропускает первые `startInd`
/// записей (`:454-461`) и юнита с `bLeaveRequested` (`:466`). У нас обе роли
/// играет `Building::exit_amount`.
#[test]
fn the_leaving_ones_are_dropped_from_the_row() {
    let Some((mut w, ids, _)) = stand(&[3]) else {
        return;
    };
    let a = atlas();
    w.buildings[ids[0].index as usize].exit_amount = 1;
    let row = building_slots(&w, 0, ids[0], &ids, &a, None, 13);
    assert_eq!(row[0].count, 2, "один уже уходит — в ряду двое");
    w.buildings[ids[0].index as usize].exit_amount = 3;
    assert!(
        building_slots(&w, 0, ids[0], &ids, &a, None, 13).is_empty(),
        "уходят все — ряда нет вовсе (`SetGUIElementVisible(elmInsiders, count>0)`, `:896`)"
    );
}

/// `if (x>cMaxControlBtnCount) then break` (`:913`) стои́т в цикле
/// `for i := count-1 downto 0` (`:903`), то есть обрыв приходится на ПЕРВУЮ
/// же итерацию: типов больше `cMaxControlBtnCount + 1` — ряда нет ВООБЩЕ.
#[test]
fn the_row_breaks_off_entirely_past_the_column_limit() {
    let Some((mut w, ids, _)) = stand(&[0]) else {
        return;
    };
    let a = atlas();
    let mut kinds: Vec<u16> = Vec::new();
    for c in 0..3u16 {
        let u = w.spawn(0, c, Map::tile_center(60, 60 + i32::from(c)));
        w.buildings[ids[0].index as usize].inside.push(u);
        kinds.push(c);
    }
    let fits = building_slots(&w, 0, ids[0], &ids, &a, None, 2);
    assert_eq!(
        fits.len(),
        3,
        "три типа при пределе 2 — влезают все три (x = 2 не больше 2)"
    );
    // Порядок — по ключу сортировки (`_misc_SortList`, `:530`); у оригинала
    // это `cid*100+id`, у нас индекс класса.
    assert_eq!(
        fits.iter().map(|s| s.action).collect::<Vec<_>>(),
        kinds
            .iter()
            .map(|c| SlotAction::GoOutside(*c))
            .collect::<Vec<_>>()
    );
    assert!(
        building_slots(&w, 0, ids[0], &ids, &a, None, 1).is_empty(),
        "три типа при пределе 1: break на первой итерации — ряда нет"
    );
}

/// Модификаторы клика (`eventunitcontrol.inc:256-262`): Ctrl — 100,
/// Shift — 5, иначе 1, и порядок проверок делает Ctrl старшим.
#[test]
fn the_modifiers_are_the_originals_hundred_five_one() {
    assert_eq!(exit_click_amount(false, false), 1);
    assert_eq!(exit_click_amount(false, true), 5);
    assert_eq!(exit_click_amount(true, false), 100);
    assert_eq!(
        exit_click_amount(true, true),
        100,
        "Ctrl проверяется первым — Shift ему не мешает"
    );
}

/// Число клика — ОБЩЕЕ на выделение (`break(MAIN)` по исчерпании `amount`,
/// `:280-282`), а обход идёт от ПОСЛЕДНЕЙ выделенной постройки к первой
/// (`downto 0`, `:266`).
#[test]
fn a_click_spends_its_amount_across_the_selection_from_the_end() {
    let Some((w, ids, pea)) = stand(&[2, 2]) else {
        return;
    };
    assert_eq!(
        exit_plan(&w, &ids, pea, 1),
        vec![(ids[1], 1)],
        "одиночный клик берёт одного, и из ПОСЛЕДНЕЙ выделенной шахты"
    );
    assert_eq!(
        exit_plan(&w, &ids, pea, 3),
        vec![(ids[1], 2), (ids[0], 1)],
        "тройка: вторая шахта отдаёт двоих, первая добирает одного"
    );
    assert_eq!(
        exit_plan(&w, &ids, pea, 100),
        vec![(ids[1], 2), (ids[0], 2)],
        "Ctrl просит сотню — выходят все четверо, лишнего приказа нет"
    );
}

/// Клик берёт ТОЛЬКО свой тип (`(TObj.cid=cid) and (TObj.id=id)`, `:277`) и
/// только не уходящих; пустой разнарядке команда не уходит.
#[test]
fn a_click_takes_only_its_own_type_and_only_the_staying_ones() {
    let Some((mut w, ids, pea)) = stand(&[2]) else {
        return;
    };
    let other = (0..w.classes.len() as u16)
        .find(|c| *c != pea)
        .expect("в живых данных класс не один");
    assert!(
        exit_plan(&w, &ids, other, 5).is_empty(),
        "чужого типа внутри нет — выпускать нечего"
    );
    w.buildings[ids[0].index as usize].exit_amount = 2;
    assert!(
        exit_plan(&w, &ids, pea, 5).is_empty(),
        "оба уже уходят — второй клик ничего не добавляет"
    );
}

/// Клетка ряда «внутри» стои́т на пиксель выше клетки ряда управления:
/// рамка на `cControlMarginTop + … − 1` (`:915`) плюс иконка (3,3) (`:920`)
/// против иконки прямо на `cControlMarginTop + … + 3` (`:1198`).
#[test]
fn the_inside_cell_sits_one_pixel_higher() {
    assert_eq!(cell_pos(0, 0), (220.0, 10.0));
    assert_eq!(cell_pos_for(SlotAction::GoOutside(0), 0, 0), (220.0, 9.0));
    assert_eq!(
        cell_pos_for(SlotAction::Produce(0), 0, 0),
        cell_pos(0, 0),
        "поправка касается ТОЛЬКО ряда «внутри»"
    );
    assert_eq!(
        cell_pos_for(SlotAction::GoOutside(0), 2, 0).0,
        cell_pos(2, 0).0,
        "по горизонтали ряд идёт как все: x = cControlMarginLeft + x·cIconSize"
    );
}

/// Счётчик клетки набран `cFont = gc_font_serif_13` белым и БЕЗ тени
/// (`_gui_CreateText(…, 2, 0, …, cFont, colorWhite)`, `:926`) — не зелёным
/// `gc_font_sans_14` с тенью, как очередь найма (`:1326-1350`), и со своим
/// сдвигом: перевод «y оригинала -> наш y» зависит от шрифта.
#[test]
fn the_counter_is_white_serif_thirteen_without_a_shadow() {
    let tree = include_str!("tree.rs");
    let body = tree
        // С кирпича N-C78 та же ветка обслуживает и список типов
        // (`:1001`, `:962` — тот же `_gui_CreateText` белым `cFont`).
        .split("let insider = matches!(")
        .nth(1)
        .expect("ветка счётчика «внутри» на месте");
    let head = &body[..body.find("// Полоска удержания").unwrap_or(body.len())];
    assert!(
        head.contains("(_, true) => -1.0,"),
        "сдвиг снят с кадра: цифра оригинала в строках 880..890, наша при y = 3 — в 884..894"
    );
    assert!(head.contains("serif13.clone()"), "шрифт — cFont = serif13");
    assert!(
        head.contains("if !roster && !insider {"),
        "тени у счётчика «внутри» нет"
    );
}

/// Подсказка клетки — имя юнита (`_misc_GetUnitNameBySID` уходит параметром
/// hint в `_gui_CreateButton`, `:921-924`).
#[test]
fn the_hint_is_the_unit_name() {
    let Some((w, _, pea)) = stand(&[1]) else {
        return;
    };
    let a = atlas();
    let got = hints::cell_hint(SlotAction::GoOutside(pea), true, &w, 0, &a);
    assert_eq!(got, Some(a.unit_name(&w.classes[pea as usize].sid)));
    assert!(
        got.is_some_and(|s| !s.is_empty()),
        "имя обязано быть непустым"
    );
}
