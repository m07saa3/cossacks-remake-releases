//! Тесты РЯДА УПРАВЛЯЮЩИХ КНОПОК панели (кирпич N-C46).
//!
//! Источник — `showunitcontrol.inc`: `:1190-1204` (`CreateControlButton`),
//! `:1409-1421` (гейт ряда и видимость девяти кнопок), `:1475-1525` (сами
//! одиннадцать), `:1478-1490` (полоска удержания), `:664-666`
//! (`bshowunloadall` и `bArtilleryPreparation`), `:1551-1553` и `:1605-1607`
//! (столбец строя); клик — `eventunitcontrol.inc:245-246, 372-381`.

use super::*;

fn all_visible() -> hotkeys::Buttons {
    hotkeys::Buttons {
        standground: true,
        nostandground: true,
        attack: true,
        enableattack: true,
        disableattack: true,
        guard: true,
        cancelguard: true,
        squadfill: true,
        squaddisband: true,
        squadrank: true,
    }
}

/// Одиннадцать кнопок: клетка, иконка и имя действия — построчно по
/// `:1475-1525`. Числа в таблице — из скрипта, не по аналогии.
#[test]
fn eleven_buttons_sit_in_the_cells_of_the_script() {
    // (кнопка, x, y, материал, имя шортката)
    const TABLE: [(ControlButton, i8, u8, &str, &str); 11] = [
        (
            ControlButton::StandGround,
            1,
            2,
            "icons.control.holdposition",
            "unit|standground",
        ),
        (
            ControlButton::NoStandGround,
            2,
            2,
            "icons.control.freeposition",
            "unit|nostandground",
        ),
        (
            ControlButton::Attack,
            3,
            2,
            "icons.control.gowithattack",
            "unit|attack",
        ),
        (
            ControlButton::EnableAttack,
            4,
            2,
            "icons.control.enableattack",
            "unit|enableattack",
        ),
        (
            ControlButton::DisableAttack,
            5,
            2,
            "icons.control.disableattack",
            "unit|disableattack",
        ),
        (
            ControlButton::Guard,
            1,
            1,
            "icons.control.guard",
            "unit|guard",
        ),
        // Своей картинки у «снять охрану» нет — она берёт чужую (`:1498`).
        (
            ControlButton::CancelGuard,
            1,
            1,
            "icons.control.disableattack",
            "unit|cancelguard",
        ),
        (
            ControlButton::SquadFill,
            0,
            1,
            "icons.control.fillformation",
            "squad|fill",
        ),
        (
            ControlButton::SquadDisband,
            0,
            2,
            "icons.control.dismissformation",
            "squad|disband",
        ),
        (
            ControlButton::AttackPoint,
            0,
            1,
            "icons.control.artillerypreparation",
            "unit|attackpoint",
        ),
        (
            ControlButton::UnloadAll,
            0,
            2,
            "icons.control.ferryunloadall",
            "unit|unloadall",
        ),
    ];
    assert_eq!(TABLE.len(), ControlButton::ALL.len());
    for (i, (btn, x, y, icon, name)) in TABLE.iter().enumerate() {
        assert_eq!(ControlButton::ALL[i], *btn, "порядок создания");
        assert_eq!(btn.cell(), (*x, *y), "{name}: клетка");
        assert_eq!(btn.icon(), *icon, "{name}: иконка");
        assert_eq!(btn.action_name(), *name, "{name}: имя действия");
    }
    // Порядок в кадре — порядок скрипта, целиком и без пропусков.
    let atlas = HudAtlasRes::default();
    let got = control_slots(
        &hotkeys::SelectionInfo::default(),
        &all_visible(),
        true,
        true,
        false,
        false,
        &atlas,
    );
    let want: Vec<SlotAction> = ControlButton::ALL.map(SlotAction::Control).to_vec();
    assert_eq!(
        got.iter().map(|s| s.action).collect::<Vec<_>>(),
        want,
        "ряд собран не в порядке скрипта"
    );
    for (s, btn) in got.iter().zip(ControlButton::ALL) {
        assert_eq!((s.gx, s.gy), btn.cell());
    }
}

/// Рамка `icons.control.frame.active.3` («нажато») — последний аргумент
/// `CreateControlButton`: `bstandground` (`:1475`), `bnostandground` (`:1492`),
/// `gbool_gui_goinattackmode` (`:1493`), `bsearchvictim` (`:1494`),
/// `bnosearchvictim` (`:1495`), `gbool_gui_guardmode` (`:1497`), у остальных
/// `False`.
#[test]
fn the_pressed_frame_repeats_the_last_argument_of_the_script() {
    let atlas = HudAtlasRes::default();
    let info = hotkeys::SelectionInfo {
        stand_ground: true,
        no_stand_ground: false,
        search_victim: false,
        no_search_victim: true,
        ..Default::default()
    };
    let got = control_slots(&info, &all_visible(), true, true, true, true, &atlas);
    let picked = |btn: ControlButton| {
        got.iter()
            .find(|s| s.action == SlotAction::Control(btn))
            .map(|s| s.picked)
            .expect("кнопка есть")
    };
    assert!(picked(ControlButton::StandGround), "bstandground");
    assert!(!picked(ControlButton::NoStandGround), "bnostandground");
    assert!(picked(ControlButton::Attack), "gbool_gui_goinattackmode");
    assert!(!picked(ControlButton::EnableAttack), "bsearchvictim");
    assert!(picked(ControlButton::DisableAttack), "bnosearchvictim");
    assert!(picked(ControlButton::Guard), "gbool_gui_guardmode");
    // `:1498` — у «снять охрану» рамки нет НИКОГДА.
    assert!(!picked(ControlButton::CancelGuard));
    assert!(!picked(ControlButton::SquadFill));
    assert!(!picked(ControlButton::SquadDisband));
    assert!(!picked(ControlButton::AttackPoint));
    assert!(!picked(ControlButton::UnloadAll));

    // Обратный набор состояний переворачивает ровно те же четыре рамки.
    let info = hotkeys::SelectionInfo {
        no_stand_ground: true,
        search_victim: true,
        ..Default::default()
    };
    let got = control_slots(&info, &all_visible(), true, true, false, false, &atlas);
    let picked = |btn: ControlButton| {
        got.iter()
            .find(|s| s.action == SlotAction::Control(btn))
            .map(|s| s.picked)
            .expect("кнопка есть")
    };
    assert!(!picked(ControlButton::StandGround));
    assert!(picked(ControlButton::NoStandGround));
    assert!(!picked(ControlButton::Attack));
    assert!(picked(ControlButton::EnableAttack));
    assert!(!picked(ControlButton::DisableAttack));
    assert!(!picked(ControlButton::Guard));
}

/// Две кнопки живут вне `gInterface.buttons` и гейтятся на месте:
/// `unit|attackpoint` — `bArtilleryPreparation and (not bmorethenonetype)`
/// (`:1524`, флаг — `:666`), `unit|unloadall` — `bshowunloadall` (`:1525`,
/// `:664`). Смешанное выделение (`bmorethenonetype`) убирает обе.
#[test]
fn artillery_and_ferry_buttons_gate_on_the_representative() {
    let atlas = HudAtlasRes::default();
    let has = |slots: &[Slot], btn: ControlButton| {
        slots.iter().any(|s| s.action == SlotAction::Control(btn))
    };
    // Однородное выделение: `more_than_one_type` ложно при одном типе и без
    // отрядов.
    let one = hotkeys::SelectionInfo {
        total: 1,
        singles: 1,
        types: 1,
        ..Default::default()
    };
    assert!(!one.more_than_one_type());
    let got = control_slots(
        &one,
        &hotkeys::Buttons::default(),
        true,
        false,
        false,
        false,
        &atlas,
    );
    assert!(has(&got, ControlButton::AttackPoint), "артподготовка");
    assert!(!has(&got, ControlButton::UnloadAll), "не транспорт");
    let got = control_slots(
        &one,
        &hotkeys::Buttons::default(),
        false,
        true,
        false,
        false,
        &atlas,
    );
    assert!(!has(&got, ControlButton::AttackPoint));
    assert!(has(&got, ControlButton::UnloadAll), "выгрузка у транспорта");
    // Смешанное выделение гасит обе.
    let more = hotkeys::SelectionInfo {
        total: 2,
        singles: 2,
        types: 2,
        ..Default::default()
    };
    assert!(more.more_than_one_type());
    let got = control_slots(
        &more,
        &hotkeys::Buttons::default(),
        true,
        true,
        false,
        false,
        &atlas,
    );
    assert!(
        !has(&got, ControlButton::AttackPoint),
        "not bmorethenonetype"
    );
    assert!(!has(&got, ControlButton::UnloadAll), "not bmorethenonetype");
}

/// Невидимая кнопка в кадр не попадает: `bVisible` — аргумент создания
/// (`SetGUIElementVisible(elmHnd, bVisible)`, `:1200`), и только видимые
/// двигают `controlBtnMaxX` (`:1193`), то есть ширину правого блока.
#[test]
fn hidden_buttons_do_not_reach_the_frame() {
    let atlas = HudAtlasRes::default();
    let got = control_slots(
        &hotkeys::SelectionInfo::default(),
        &hotkeys::Buttons::default(),
        false,
        false,
        false,
        false,
        &atlas,
    );
    assert!(got.is_empty(), "закрытые гейты дали клетки: {got:?}");
}

/// Гейт ряда — тот же, что у клавиш (`hotkeys::buttons`, `:1413-1421`): у
/// оригинала кнопка и хоткей физически один шорткат. Проверяется на составах,
/// где кнопки расходятся: безоружный, отряд, охраняющий.
#[test]
fn the_row_asks_the_same_gate_as_the_keys() {
    let atlas = HudAtlasRes::default();
    let has = |slots: &[Slot], btn: ControlButton| {
        slots.iter().any(|s| s.action == SlotAction::Control(btn))
    };
    // Безоружный одиночка: `bcansearchvictim` ложно — пяти кнопок нет.
    let unarmed = hotkeys::SelectionInfo {
        total: 1,
        singles: 1,
        types: 1,
        armed: false,
        ..Default::default()
    };
    let btns = hotkeys::buttons(&unarmed, false);
    let got = control_slots(&unarmed, &btns, false, false, false, false, &atlas);
    for btn in [
        ControlButton::StandGround,
        ControlButton::NoStandGround,
        ControlButton::Attack,
        ControlButton::EnableAttack,
        ControlButton::DisableAttack,
    ] {
        assert!(!has(&got, btn), "{btn:?} у безоружного");
    }
    // Охрана: `unit|guard` (`:1418`) и `unit|cancelguard` (`:1419`)
    // взаимоисключающи по `bguard`.
    assert!(has(&got, ControlButton::Guard), "охрана у одиночки");
    assert!(!has(&got, ControlButton::CancelGuard));
    let guarding = hotkeys::SelectionInfo {
        guard: true,
        ..unarmed
    };
    let btns = hotkeys::buttons(&guarding, false);
    let got = control_slots(&guarding, &btns, false, false, false, false, &atlas);
    assert!(!has(&got, ControlButton::Guard));
    assert!(has(&got, ControlButton::CancelGuard), "снять охрану");
    // Отряд: пополнение и роспуск (`:1420-1421`), охраны нет.
    let squad = hotkeys::SelectionInfo {
        total: 5,
        squads: 1,
        armed: true,
        ..Default::default()
    };
    let btns = hotkeys::buttons(&squad, false);
    let got = control_slots(&squad, &btns, false, false, false, false, &atlas);
    assert!(has(&got, ControlButton::SquadFill));
    assert!(has(&got, ControlButton::SquadDisband));
    assert!(!has(&got, ControlButton::Guard), "у отряда охраны нет");
    assert!(!has(&got, ControlButton::CancelGuard));
    // Здание в выделении гасит ряд целиком (`if (not bbuildingexists)`, `:1409`).
    let with_building = hotkeys::SelectionInfo {
        building: true,
        ..squad
    };
    let btns = hotkeys::buttons(&with_building, false);
    let got = control_slots(&with_building, &btns, false, false, false, false, &atlas);
    assert!(got.is_empty(), "ряд пережил bbuildingexists: {got:?}");
}

/// Столбец 6 у строя (`:1551-1553`, `:1605-1607`) и пара размера в `(4,1)` и
/// `(5,1)` (`:1503`, `:1513`) не налезают на ряд управления. Ради этого
/// столбец и переехал: до N-C46 тройка стояла в `(0..2, 2)` — ровно поверх
/// роспуска, стойки и отмены стойки.
#[test]
fn the_formation_column_never_collides_with_the_control_row() {
    let control: Vec<(i8, u8)> = ControlButton::ALL.iter().map(|b| b.cell()).collect();
    for i in 0..3u8 {
        assert!(
            !control.contains(&(FORMATION_COLUMN, i)),
            "строй в столбце {FORMATION_COLUMN} ряд {i} сел на кнопку управления"
        );
    }
    for cell in [(4i8, 1u8), (5, 1)] {
        assert!(
            !control.contains(&cell),
            "пара размера строя сел на кнопку управления: {cell:?}"
        );
    }
    // Внутри самого ряда клетку делят ровно две пары, и обе — из скрипта.
    let mut seen: Vec<(i8, u8)> = Vec::new();
    let mut shared = 0;
    for cell in &control {
        if seen.contains(cell) {
            shared += 1;
        } else {
            seen.push(*cell);
        }
    }
    assert_eq!(shared, 3, "клетку делят guard/cancelguard, (0,1) и (0,2)");
}

/// Отряд-пустышка: полоску удержания читают ровно два его поля
/// (`fHoldMode` и `fHoldModeProgress`), остальное — обязательные поля
/// снапшота.
fn squad(hold: bool, hold_progress: u16) -> sim::squad::Squad {
    sim::squad::Squad {
        alive: true,
        owner: 0,
        kind: FormationKind::Line,
        formation: 0,
        base_count: 0,
        soldiers: Vec::new(),
        officer: None,
        drummer: None,
        dir: sim::V2::ZERO,
        grid: Vec::new(),
        need_rebuild: false,
        stand_ground: false,
        aggressive: false,
        hold,
        hold_progress,
        moving: false,
        bonus: [0; 4],
    }
}

/// Полоска удержания (`:1478-1490`): ширина `RoundUp(46·fHoldModeProgress)`,
/// видима, пока прогресс больше нуля ИЛИ отряд уже в hold-режиме.
///
/// Сторож идёт ЧЕРЕЗ рабочий код — [`hold_bar`] (доля из отряда) и
/// [`hold_bar_width`] (та самая строка, которой [`super::systems::update`]
/// правит узел), — а не повторяет формулу у себя: повторённая формула
/// сходится сама с собой и при поломке рабочей молчит.
#[test]
fn the_hold_bar_follows_the_squad_timer() {
    let width = |sq: &sim::squad::Squad| hold_bar_width(hold_bar(sq));
    assert_eq!(
        width(&squad(false, 0)),
        None,
        "не в удержании — нет полоски"
    );
    // `fHoldMode` без прогресса — полоска во всю ширину кнопки (`:1486-1487`).
    assert_eq!(width(&squad(true, 0)), Some(ICON));
    // Половина таймера: 46·0.5 = 23.
    assert_eq!(width(&squad(false, sim::squad::HOLD_TICKS / 2)), Some(23.0));
    assert_eq!(width(&squad(false, sim::squad::HOLD_TICKS)), Some(ICON));
    // Первый же тик даёт видимую нитку: 1/750 от 46 px — это 0.061 px,
    // а `_misc_RoundUp` поднимает её до пикселя (округление ВВЕРХ, а не к
    // ближайшему).
    assert_eq!(width(&squad(false, 1)), Some(1.0));
    // Прогресс ПЕРЕВЕШИВАЕТ флаг: пока таймер тикает, полоска растёт с нуля,
    // а не стои́т полной (`:1480-1484` — ветка `if`, `else` только на `:1485`).
    assert_eq!(width(&squad(true, 1)), Some(1.0));
}

/// Клик по кнопке ряда — `EmulateGUIShortcut(action)` и больше ничего
/// (`eventunitcontrol.inc:377-381`), причём ветка лежит ВНЕ `if (bLeftButton)`
/// (`:245-246` объявляют обе кнопки мыши, `:372-374` — развилка), то есть
/// срабатывает и от ПКМ.
#[test]
fn the_button_click_is_exactly_an_emulated_shortcut() {
    let src = include_str!("systems.rs").replace("\r\n", "\n");
    let code = src.split("#[cfg(test)]").next().expect("код до тестов");
    let branch = code
        .split("SlotAction::Control(_) | SlotAction::Form(..) => {")
        .nth(1)
        .expect("ветка ряда управления")
        .split("\n        }\n")
        .next()
        .expect("ветка закрыта");
    assert_eq!(
        branch
            .matches("emulate_control(slot.action, &mut fired)")
            .count(),
        1,
        "кнопка обязана поднимать одноимённый шорткат"
    );
    assert!(
        !branch.contains("send_commands"),
        "у кнопки ряда своей команды нет: она эмулирует шорткат"
    );
    // Ни `lmb`, ни `rmb`: ветка тегов 300…322 не смотрит на кнопку мыши.
    assert!(
        !branch.contains("if lmb") && !branch.contains("if rmb"),
        "ветка ряда не имеет права гейтить кнопку мыши (eventunitcontrol.inc:372-374)"
    );
}

fn click_actions(slot: SlotAction) -> Vec<hotkeys::Action> {
    let mut fired = crate::input::FiredShortcuts::default();
    emulate_control(slot, &mut fired);
    fired.iter().collect()
}

#[test]
fn control_names_dispatch_the_corresponding_actions() {
    use hotkeys::Action;
    use ControlButton::*;
    for (button, action) in [
        (StandGround, Action::StandGround(true)),
        (NoStandGround, Action::StandGround(false)),
        (Attack, Action::Attack),
        (EnableAttack, Action::SearchEnemy(true)),
        (DisableAttack, Action::SearchEnemy(false)),
        (Guard, Action::Guard),
        (CancelGuard, Action::Guard),
        (SquadFill, Action::Fill),
        (SquadDisband, Action::Disband),
        (AttackPoint, Action::AttackPoint),
        (UnloadAll, Action::UnloadAll),
    ] {
        assert_eq!(
            click_actions(SlotAction::Control(button)),
            [action],
            "{}",
            button.action_name()
        );
    }
    // Своя ветка обработки по тегу (`eventunitcontrol.inc:423-453,459-465`).
    for value in [false, true] {
        assert!(click_actions(SlotAction::FormSize(value)).is_empty());
        assert!(click_actions(SlotAction::Gate(value)).is_empty());
    }
}

/// У отряда крайние теги 312/314, у офицера 314/312
/// (`showunitcontrol.inc:1558-1560,1612-1614`). Проверяем обе модели панели
/// по видимому ряду, без предположений о порядке создания кнопок.
pub(super) fn assert_cavalry_shortcuts(slots: &[Slot]) {
    use hotkeys::{Action, Key, Mods};
    for (row, name, key, kind) in [
        (2, "squad|rank", Key::J, FormationKind::Line),
        (1, "squad|column", Key::K, FormationKind::Square),
        (0, "squad|square", Key::L, FormationKind::Kare),
    ] {
        let cell = slots
            .iter()
            .find(|s| s.gx == FORMATION_COLUMN && s.gy == row)
            .unwrap();
        assert!(cell.enabled);
        assert_eq!(cell.action, SlotAction::Form(kind, Branch::Cavalry));
        assert_eq!(form_action_name(kind), name);
        let click = click_actions(cell.action);
        assert_eq!(click, [Action::Form(kind)]);
        let keys: Vec<_> = hotkeys::actions(key, Mods::default())
            .into_iter()
            .filter(|a| matches!(a, Action::Form(_)))
            .collect();
        assert_eq!(keys, click, "{name}: клик и клавиша");
    }
}

#[test]
fn every_button_maps_onto_a_row_of_the_layout() {
    for btn in ControlButton::ALL {
        let name = btn.action_name();
        let entry = hotkeys::HOTKEYS_CFG
            .iter()
            .find(|e| e.action == name)
            .unwrap_or_else(|| panic!("{name}: записи нет в hotkeys.cfg"));
        if entry.ours.is_some() {
            assert!(
                !click_actions(SlotAction::Control(btn)).is_empty(),
                "{name}: действие потерялось"
            );
        } else {
            assert!(click_actions(SlotAction::Control(btn)).is_empty());
            assert!(
                hotkeys::MISSING.iter().any(|m| m.action == name),
                "{name}: долг не назван"
            );
        }
    }
    let debt: Vec<&str> = ControlButton::ALL
        .into_iter()
        .filter(|b| click_actions(SlotAction::Control(*b)).is_empty())
        .map(|b| b.action_name())
        .collect();
    assert!(debt.is_empty(), "долг ряда управления: {debt:?}");
}

/// Подсказка — `текст + ' (' + клавиша + ')'` (`:1194-1197`); у записи без
/// клавиши (`nohotkey<i>`, registershortcuts.inc:214-215) скобок нет.
///
/// Кирпич N-C111: клавиша берётся из ФАЙЛА игрока, а не из зашитой копии
/// раскладки — `GetRegisterGUIShortcut` (`:1195`) отдаёт то, что зарегистрировал
/// разбор `hotkeys.cfg` (цикл `registershortcuts.inc:194-221` по строкам
/// `Action`; сам файл читается из папки сохранений игрока, `:188-192`).
/// Поэтому переназначение обязано доезжать до скобки.
#[test]
fn the_hint_carries_the_key_of_its_entry() {
    let mut atlas = HudAtlasRes::test_with_gui_locale(&[
        ("control.btn.holdposition", "Держать позицию"),
        ("control.btn.squaddisband", "Распустить отряд"),
    ]);
    // Поставочный файл: `unit|standground` → `S` (hotkeys.cfg:88-91), у
    // `squad|disband` поле `Key` пусто (`:100-103`).
    atlas
        .hotkeys
        .insert("unit|standground".to_string(), "S".to_string());
    atlas
        .hotkeys
        .insert("squad|disband".to_string(), String::new());
    assert_eq!(
        control_hint(ControlButton::StandGround, &atlas),
        "Держать позицию (S)",
        "клавиша `S` — hotkeys.cfg:88-91"
    );
    assert_eq!(
        control_hint(ControlButton::SquadDisband, &atlas),
        "Распустить отряд",
        "у роспуска клавиши нет (hotkeys.cfg:101)"
    );
    // Нет строки локали — нет и подсказки: пустой хвост «( )» не рисуется.
    assert_eq!(control_hint(ControlButton::Guard, &atlas), "");

    // Игрок переназначил «держать позицию» — в скобке новая клавиша. Зашитая
    // таблица [`hotkeys::HOTKEYS_CFG`] этот тест не проходит: в ней навсегда
    // `S`.
    atlas
        .hotkeys
        .insert("unit|standground".to_string(), "Ctrl+Alt+2".to_string());
    assert_eq!(
        control_hint(ControlButton::StandGround, &atlas),
        "Держать позицию (Ctrl+Alt+2)",
        "клавиша обязана приезжать из hotkeys.cfg игрока, а не быть зашитой"
    );
    // Запись без клавиши регистрируется под именем `nohotkey<i>`
    // (registershortcuts.inc:214-215) — шорткат есть, показывать нечего
    // (`:1196`).
    atlas
        .hotkeys
        .insert("unit|standground".to_string(), "nohotkey4".to_string());
    assert_eq!(
        control_hint(ControlButton::StandGround, &atlas),
        "Держать позицию",
        "`nohotkey<i>` — тоже «клавиши нет»"
    );
    // Записи в файле нет вовсе — тоже голый текст (так у пары «−/+ строй»).
    atlas.hotkeys.remove("unit|standground");
    assert_eq!(
        control_hint(ControlButton::StandGround, &atlas),
        "Держать позицию"
    );

    // Проводка до окна: наведение на ЖИВУЮ клетку ряда отдаёт ровно эту
    // строку — с клавишей игрока.
    atlas
        .hotkeys
        .insert("unit|standground".to_string(), "Ctrl+Alt+2".to_string());
    let world = hint_world();
    assert_eq!(
        cell_hint(
            SlotAction::Control(ControlButton::StandGround),
            true,
            &world,
            0,
            &atlas
        )
        .as_deref(),
        Some("Держать позицию (Ctrl+Alt+2)")
    );
}

// ---- кирпич N-C90: общая клетка и погашенная кнопка --------------------

/// Кусочек запроса «клетки панели» для [`slot_under_cursor`]: те же четыре
/// компонента, что читает система, только собранные руками.
struct Cell {
    slot: GridSlot,
    node: ComputedNode,
    tf: UiGlobalTransform,
    vis: InheritedVisibility,
}

/// Клетка `(gx, gy)` на своём месте сетки — координаты берутся у той же
/// [`cell_pos`], что и в дереве узлов.
fn cell(index: usize, btn: ControlButton, enabled: bool) -> Cell {
    let (gx, gy) = btn.cell();
    let (x, y) = cell_pos(gx, gy);
    Cell {
        slot: GridSlot {
            index,
            action: SlotAction::Control(btn),
            gx,
            gy,
            enabled,
            blend: 1.0,
        },
        node: ComputedNode {
            size: Vec2::splat(ICON),
            ..default()
        },
        // `contains_point` меряет от ЦЕНТРА узла.
        tf: UiGlobalTransform::from(bevy::math::Affine2::from_translation(Vec2::new(
            x + ICON / 2.0,
            y + ICON / 2.0,
        ))),
        vis: InheritedVisibility::VISIBLE,
    }
}

fn center_of(btn: ControlButton) -> Vec2 {
    let (gx, gy) = btn.cell();
    let (x, y) = cell_pos(gx, gy);
    Vec2::new(x + ICON / 2.0, y + ICON / 2.0)
}

fn pick(cells: &[Cell], cursor: Vec2) -> Option<SlotAction> {
    slot_under_cursor(
        cells.iter().map(|c| (&c.slot, &c.node, &c.tf, &c.vis)),
        cursor,
    )
    .map(|s| s.action)
}

/// Общую клетку берёт кнопка, созданная ПОЗЖЕ, — та, что видна сверху.
///
/// Оригинал обходит детей от последнего к первому и берёт первого, кто взял
/// событие (`for i := Count-1 downto 0` в `FUN_0086a67c`, cossacks.c:580008 —
/// нажатие, и в `FUN_0086a5fc`, :579969 — элемент под курсором). У нас это
/// [`slot_under_cursor`]: максимум `index`, а не первое попадание запроса.
#[test]
fn a_shared_cell_goes_to_the_button_created_later() {
    // `unit|guard` (`:1497`) и `unit|cancelguard` (`:1498`) — клетка (1,1).
    let cursor = center_of(ControlButton::Guard);
    let cells = [
        cell(0, ControlButton::Guard, true),
        cell(1, ControlButton::CancelGuard, true),
    ];
    assert_eq!(
        pick(&cells, cursor),
        Some(SlotAction::Control(ControlButton::CancelGuard)),
        "верхняя — созданная позже"
    );
    // Порядок обхода ECS не решает ничего: тот же ответ на перевёрнутом
    // списке.
    let flipped = [
        cell(1, ControlButton::CancelGuard, true),
        cell(0, ControlButton::Guard, true),
    ];
    assert_eq!(
        pick(&flipped, cursor),
        Some(SlotAction::Control(ControlButton::CancelGuard)),
        "решает index, а не порядок запроса"
    );
    // Мимо сетки — никто.
    assert_eq!(pick(&cells, cursor + Vec2::splat(ICON)), None);
}

/// Порядок клеток в модели — это порядок создания скриптом, иначе «верхняя»
/// была бы не той. Три общие клетки: `(1,1)`, `(0,1)`, `(0,2)`.
#[test]
fn the_model_keeps_the_creation_order_of_the_row() {
    let atlas = HudAtlasRes::default();
    let got = control_slots(
        &hotkeys::SelectionInfo::default(),
        &all_visible(),
        true,
        true,
        false,
        false,
        &atlas,
    );
    let ind = |btn: ControlButton| {
        got.iter()
            .position(|s| s.action == SlotAction::Control(btn))
            .unwrap_or_else(|| panic!("{btn:?} нет в кадре"))
    };
    // `:1497` < `:1498`, `:1499` < `:1524`, `:1500` < `:1525`.
    assert!(ind(ControlButton::Guard) < ind(ControlButton::CancelGuard));
    assert!(ind(ControlButton::SquadFill) < ind(ControlButton::AttackPoint));
    assert!(ind(ControlButton::SquadDisband) < ind(ControlButton::UnloadAll));
}

/// Погашенная кнопка мышь ЗАБИРАЕТ, но не делает ничего и не показывает
/// подсказку.
///
/// Событие в оригинале берёт базовый элемент — по прямоугольнику и набору
/// `Events` (`FUN_0086a67c`, cossacks.c:580008), — а `Enabled` (байт `0x284`,
/// сеттер `FUN_0057e218`, :241768) стои́т условием ПЕРЕД вызовом скриптового
/// обработчика (`FUN_0057ea68`, :242291). Значит провалиться нажатию некуда:
/// сверху всё равно лежит погашенная кнопка. Подсказку `Enabled` не трогает
/// вовсе — её скрипт стирает отдельной строкой (`SetGUIElementHint(btnHnd,
/// '')`, `:1533`).
#[test]
fn a_disabled_button_swallows_the_click_and_drops_the_hint() {
    // Клетка (0,2): роспуск отряда снизу, погашенная выгрузка сверху.
    let cursor = center_of(ControlButton::SquadDisband);
    let cells = [
        cell(0, ControlButton::SquadDisband, true),
        cell(1, ControlButton::UnloadAll, false),
    ];
    let hit = slot_under_cursor(
        cells.iter().map(|c| (&c.slot, &c.node, &c.tf, &c.vis)),
        cursor,
    )
    .expect("клетка под курсором есть");
    assert_eq!(
        hit.action,
        SlotAction::Control(ControlButton::UnloadAll),
        "погашенная сверху не пускает нажатие вниз"
    );
    assert!(!hit.enabled, "и сама ничего не делает");
    // Проводка: обработчик выходит на погашенной клетке ДО звука нажатия
    // (`eventunitcontrol.inc:228` — звук внутри обработчика события).
    let sys = include_str!("systems.rs");
    let head = sys.split("uisnd.click()").next().expect("звук нажатия");
    assert!(
        head.contains("if !slot.enabled {"),
        "погашенная клетка обязана выходить до звука"
    );
    // Подсказка ряда управления у погашенной кнопки пуста — проверяем ТЕКСТОМ,
    // который получит окно (`cell_hint`), а не сверкой исходника.
    let world = hint_world();
    // `cTextUnloadAll` — строка таблицы MISC (`showunitcontrol.inc:167`).
    let mut atlas = HudAtlasRes::test_with_gui_locale(&[]);
    atlas.loc_misc.insert(
        "control.btn.unloadall".to_string(),
        "Высадить всех".to_string(),
    );
    let live = SlotAction::Control(ControlButton::UnloadAll);
    assert_eq!(
        cell_hint(live, false, &world, 0, &atlas).as_deref(),
        Some(""),
        "стёртая подсказка (`:1533`) обязана быть пустой строкой"
    );
    assert!(
        cell_hint(live, true, &world, 0, &atlas)
            .expect("подсказка живой кнопки")
            .starts_with("Высадить всех"),
        "у живой кнопки текст на месте"
    );
}

/// Пустой мир для подсказок, которым мир не нужен: `cell_hint` берёт его
/// только у клеток построек и апгрейдов.
fn hint_world() -> sim::World {
    sim::World::new(1, sim::map::Map::open(64, 64), Vec::new())
}

/// Гашение есть ровно у одной кнопки ряда — `unit|unloadall`
/// (`:1526-1535`): её условие «живой» требует `TObj.brally` и `inside > 0`, а
/// при закрытых сходнях кнопка гаснет. Гашение у оригинала —
/// ПАРА действий: `UserBlend 0.3` и `SetGUIElementEnabled(btnHnd, False)`
/// (`:1532-1535`), поэтому сторож смотрит на оба поля клетки.
#[test]
fn only_the_closed_ferry_button_is_dimmed_and_dead() {
    let atlas = HudAtlasRes::default();
    let got = control_slots(
        &hotkeys::SelectionInfo::default(),
        &all_visible(),
        true,
        true,
        false,
        false,
        &atlas,
    );
    for s in &got {
        let ferry = s.action == SlotAction::Control(ControlButton::UnloadAll);
        assert_eq!(s.enabled, !ferry, "{:?}: SetGUIElementEnabled", s.action);
        assert_eq!(s.blend, if ferry { 0.3 } else { 1.0 }, "{:?}", s.action);
    }
}

/// Кирпич N-C97: у пары «−/+ строй» есть подсказка, и у исчерпанной она
/// пуста.
///
/// Пару создаёт тот же `CreateControlButton` (`showunitcontrol.inc:1503`,
/// `:1513`), третий аргумент — `cTextOfficerDecreaseSize` /
/// `cTextOfficerIncreaseSize`, то есть строки таблицы `gui` с ключами
/// `control.btn.officerdecreasesize` и `control.btn.officerincreasesize`
/// (`:154-155`). Скобок с клавишей у пары нет: имён `OfficerDecreaseSize` и
/// `OfficerIncreaseSize` в `game/var/hotkeys.cfg` нет, а хвост дописывается
/// только по непустому `GetRegisterGUIShortcut` (`:1195-1197`).
#[test]
fn the_size_pair_has_its_own_hint() {
    let atlas = HudAtlasRes::test_with_gui_locale(&[
        ("control.btn.officerdecreasesize", "Сжать построение"),
        ("control.btn.officerincreasesize", "Расширить построение"),
    ]);
    assert_eq!(
        size_hint(true, &atlas),
        "Сжать построение",
        "«−» — cTextOfficerDecreaseSize (`:1503`)"
    );
    assert_eq!(
        size_hint(false, &atlas),
        "Расширить построение",
        "«+» — cTextOfficerIncreaseSize (`:1513`)"
    );
    // Клавиши в скобках нет — в отличие от ряда управления.
    assert!(!size_hint(true, &atlas).contains('('));
    // Нет строки локали — нет подсказки (пустого окна не бывает).
    assert_eq!(size_hint(false, &HudAtlasRes::default()), "");
    // Подсказку получает только ЖИВАЯ кнопка, у исчерпанной скрипт стирает её
    // соседней строкой (`SetGUIElementHint(btnHnd, '')`, `:1508`, `:1518`) — то
    // же правило, что у ряда управления. Проверяем ТЕКСТОМ окна.
    let world = hint_world();
    assert_eq!(
        cell_hint(SlotAction::FormSize(true), true, &world, 0, &atlas).as_deref(),
        Some("Сжать построение")
    );
    assert_eq!(
        cell_hint(SlotAction::FormSize(true), false, &world, 0, &atlas).as_deref(),
        Some(""),
        "исчерпанная кнопка пары обязана терять подсказку"
    );
}

/// Кирпич N-C106: у трёх кнопок строя есть подсказка, И она с клавишей.
///
/// Текст — третий аргумент `CreateControlButton` (`showunitcontrol.inc:1605`
/// `cTextSquadFormLine`, `:1606` `cTextSquadFormColumn`, `:1607`
/// `cTextSquadFormSquare`; объявления `:157-159` — таблица `gui`, ключи
/// `control.btn.squadform{line,column,square}`). Хвост дописывается по
/// непустому `GetRegisterGUIShortcut(name)` (`:1195-1197`), а имена кнопок
/// `squad|rank`/`squad|column`/`squad|square` зарегистрированы
/// (`registershortcuts.inc:200-217` регистрирует ровно строки `Action` файла;
/// `game/var/hotkeys.cfg:124-127` → `J`, `:128-131` → `K`, `:132-135` → `L`).
#[test]
fn the_formation_buttons_carry_text_and_key() {
    let mut atlas = HudAtlasRes::test_with_gui_locale(&[
        ("control.btn.squadformline", "Построиться шеренгой"),
        ("control.btn.squadformcolumn", "Построиться колонной"),
        ("control.btn.squadformsquare", "Построиться в каре"),
    ]);
    for (action, key) in [
        ("squad|rank", "J"),
        ("squad|column", "K"),
        ("squad|square", "L"),
    ] {
        atlas.hotkeys.insert(action.to_string(), key.to_string());
    }
    assert_eq!(
        form_hint(FormationKind::Line, Branch::Infantry, &atlas),
        "Построиться шеренгой (J)",
        "слот 0 — `squad|rank` (`:1605`), клавиша hotkeys.cfg:124-127"
    );
    assert_eq!(
        form_hint(FormationKind::Square, Branch::Infantry, &atlas),
        "Построиться колонной (K)",
        "слот 1 — `squad|column` (`:1606`), клавиша hotkeys.cfg:128-131"
    );
    assert_eq!(
        form_hint(FormationKind::Kare, Branch::Infantry, &atlas),
        "Построиться в каре (L)",
        "слот 2 — `squad|square` (`:1607`), клавиша hotkeys.cfg:132-135"
    );
    // Клавиша — из ФАЙЛА игрока, а не из зашитой копии раскладки: переназначил
    // — в скобке новая (`GetRegisterGUIShortcut` отдаёт то, что зарегистрировал
    // разбор `hotkeys.cfg`, registershortcuts.inc:214-217).
    atlas
        .hotkeys
        .insert("squad|rank".to_string(), "Ctrl+Alt+1".to_string());
    assert_eq!(
        form_hint(FormationKind::Line, Branch::Infantry, &atlas),
        "Построиться шеренгой (Ctrl+Alt+1)",
        "клавиша обязана приезжать из hotkeys.cfg, а не быть зашитой"
    );
    // Запись без клавиши регистрируется как `nohotkey<i>` — показывать нечего,
    // скобок нет (`:1196`, registershortcuts.inc:214-215).
    atlas
        .hotkeys
        .insert("squad|column".to_string(), String::new());
    assert_eq!(
        form_hint(FormationKind::Square, Branch::Infantry, &atlas),
        "Построиться колонной",
        "пустой `Key` — хвоста нет"
    );
    atlas
        .hotkeys
        .insert("squad|square".to_string(), "nohotkey7".to_string());
    assert_eq!(
        form_hint(FormationKind::Kare, Branch::Infantry, &atlas),
        "Построиться в каре",
        "`nohotkey<i>` — тоже «клавиши нет»"
    );
    // Нет строки локали — нет и подсказки: пустого окна не бывает.
    assert_eq!(
        form_hint(
            FormationKind::Line,
            Branch::Infantry,
            &HudAtlasRes::default()
        ),
        ""
    );
    // Проводка до окна: наведение на клетку строя отдаёт ровно этот текст (до
    // кирпича N-C106 клетка падала в «подсказки нет вовсе» и окно не
    // открывалось). Стирания подсказки при гашении у тройки нет —
    // единственное `SetGUIElementEnabled` (`:1616-1619`) идёт без
    // `SetGUIElementHint(btnHnd, '')`, соседняя строка `:1618`
    // закомментирована, — но выключена она только без барабанщика, и тогда
    // мышь берёт чёрная маска со своей подсказкой (`:1622-1623`), см.
    // `the_drummerless_button_hints_the_drummer`.
    let world = hint_world();
    assert_eq!(
        cell_hint(
            SlotAction::Form(FormationKind::Square, Branch::Infantry),
            true,
            &world,
            0,
            &atlas
        )
        .as_deref(),
        Some("Построиться колонной"),
        "клетка строя обязана открывать окно подсказки"
    );
}

/// Кирпич N-C140: подсказка клетки ПОЛОСЫ СОСТАВА — имя юнита этого типа.
///
/// `_gui_CreateButton('_btn_officersunits'+i, ..., txtName,
/// cTagControlSquadFormationUnit, ...)` (`showunitcontrol.inc:1680`), где
/// `txtName` пришёл из `_misc_GetUnitNameBySID` (`:1677-1678`). Клавиши в
/// скобках у клетки нет: `_btn_officersunits<i>` в `hotkeys.cfg` не значится,
/// а хвост добавляет только `CreateControlButton` (`:1195-1197`). Гашение
/// недобора (`:1687-1688`) идёт БЕЗ `SetGUIElementHint(btnHnd, '')` — в
/// отличие от пары «−/+ строй» (`:1508`, `:1518`), — значит подсказка живёт и
/// у выключенной клетки.
#[test]
fn roster_cell_hints_the_unit_name() {
    let mut atlas = HudAtlasRes::default();
    atlas
        .loc_units
        .insert("pikeman".to_string(), "Пикинёр".to_string());
    let world = hint_world();
    for enabled in [true, false] {
        assert_eq!(
            cell_hint(
                SlotAction::FormUnit(FormationKind::Line, "pikeman"),
                enabled,
                &world,
                0,
                &atlas
            )
            .as_deref(),
            Some("Пикинёр"),
            "клетка полосы состава подписана именем юнита (enabled={enabled})"
        );
    }
}

/// Кирпич N-C47: у КОННИЦЫ подписи кнопок строя подменены вместе с клетками
/// (`showunitcontrol.inc:1612-1614`): `squad|rank` → `cTextSquadFormSquare`
/// (`control.btn.squadformsquare`, `:159`), `squad|column` →
/// `cTextCavSquadFormWedge` (`control.btn.cavsquadformwedge`, `:161`),
/// `squad|square` → `cTextCavSquadFormLine` (`control.btn.cavsquadformline`,
/// `:160`). Подмена по ИМЕНИ кнопки, а хвост-клавиша — тоже по имени
/// (`GetRegisterGUIShortcut(name)`, `:1195`): под иконкой каре у конницы
/// стоит `J` (`squad|rank`, hotkeys.cfg:124-127). Артиллерия текстов не
/// меняет (`:1605`).
#[test]
fn cavalry_formation_hints_are_swapped_with_the_cells() {
    let mut atlas = HudAtlasRes::test_with_gui_locale(&[
        ("control.btn.squadformline", "Построиться шеренгой"),
        ("control.btn.squadformcolumn", "Построиться колонной"),
        ("control.btn.squadformsquare", "Построиться в каре"),
        ("control.btn.cavsquadformline", "Построиться линией"),
        ("control.btn.cavsquadformwedge", "Построиться клином"),
        (
            "control.btn.cavsquadformcolumn",
            "Построиться колонной (кав.)",
        ),
    ]);
    for (action, key) in [
        ("squad|rank", "J"),
        ("squad|column", "K"),
        ("squad|square", "L"),
    ] {
        atlas.hotkeys.insert(action.to_string(), key.to_string());
    }
    assert_eq!(
        form_hint(FormationKind::Line, Branch::Cavalry, &atlas),
        "Построиться в каре (J)",
        "`squad|rank` конницы — `cTextSquadFormSquare` (`:1612`), клавиша своя"
    );
    assert_eq!(
        form_hint(FormationKind::Square, Branch::Cavalry, &atlas),
        "Построиться клином (K)",
        "`squad|column` конницы — `cTextCavSquadFormWedge` (`:1613`)"
    );
    assert_eq!(
        form_hint(FormationKind::Kare, Branch::Cavalry, &atlas),
        "Построиться линией (L)",
        "`squad|square` конницы — `cTextCavSquadFormLine` (`:1614`)"
    );
    // `cTextCavSquadFormColumn` (`:162`) объявлен, но нигде не используется.
    for kind in [
        FormationKind::Line,
        FormationKind::Square,
        FormationKind::Kare,
    ] {
        assert!(
            !form_hint(kind, Branch::Cavalry, &atlas).contains("(кав.)"),
            "`cavsquadformcolumn` в кнопках не живёт"
        );
        assert_eq!(
            form_hint(kind, Branch::Artillery, &atlas),
            form_hint(kind, Branch::Infantry, &atlas),
            "артиллерия подписей не меняет (`:1605-1607`)"
        );
    }
}

/// Кирпич N-C47: у офицера БЕЗ барабанщика мышь над кнопкой строя берёт
/// чёрная маска `_btn_controlblackmask0` со своей подсказкой
/// `cTextRequireDrummer` (`showunitcontrol.inc:1622-1623`,
/// `control.btn.createsquad.requiredrummer`, `:133`). Хвоста с клавишей у
/// неё нет — строка идёт в `hint` напрямую, минуя `CreateControlButton`.
#[test]
fn the_drummerless_button_hints_the_drummer() {
    let mut atlas = HudAtlasRes::test_with_gui_locale(&[
        ("control.btn.squadformcolumn", "Построиться колонной"),
        (
            "control.btn.createsquad.requiredrummer",
            "Офицеру нужен поблизости барабанщик, чтобы собрать отряд",
        ),
    ]);
    atlas
        .hotkeys
        .insert("squad|column".to_string(), "K".to_string());
    let world = hint_world();
    assert_eq!(
        cell_hint(
            SlotAction::Form(FormationKind::Square, Branch::Infantry),
            false,
            &world,
            0,
            &atlas
        )
        .as_deref(),
        Some("Офицеру нужен поблизости барабанщик, чтобы собрать отряд"),
        "выключенная кнопка строя накрыта маской с подсказкой барабанщика"
    );
    assert_eq!(
        cell_hint(
            SlotAction::Form(FormationKind::Square, Branch::Infantry),
            true,
            &world,
            0,
            &atlas
        )
        .as_deref(),
        Some("Построиться колонной (K)"),
        "с барабанщиком — подпись строя с клавишей"
    );
}
