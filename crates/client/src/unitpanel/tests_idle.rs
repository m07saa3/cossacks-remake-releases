//! Дубль кнопок простоя в панели РАТУШИ (кирпич N-C50):
//! `showunitcontrol.inc:1729`, `:1744-1786` и клик
//! `eventunitcontrol.inc:562-567`. Блок целиком лежит внутри гейта
//! достроенности `:727-728…:1994` (`:1729` глубже `:731`, в `else`
//! `:1188-1189` рыночной развилки `:1031`), а при `not bmorethenonetype`
//! (`:1744`) этот гейт равен `bbuilt`, то есть `bshowunitinfo` (`:650`):
//! у фундамента ратуши кнопок нет.

use super::*;

fn atlas() -> HudAtlasRes {
    HudAtlasRes::default()
}

/// Клетки и порядок: `(2,0)` крестьяне, `(3,0)` шахты
/// (`showunitcontrol.inc:1746-1749`), иконки `icons.control.idlepeasants` и
/// `…idlemines` (`:1752`, `:1770`).
#[test]
fn cells_are_two_and_three_of_row_zero() {
    let got = build::idle_slots(true, 3, 0, 0, &atlas());
    assert_eq!(got.len(), 2, "кнопок ровно две");
    assert_eq!((got[0].gx, got[0].gy), (2, 0));
    assert_eq!((got[1].gx, got[1].gy), (3, 0));
    assert_eq!(got[0].action, SlotAction::Idle(IdleKind::Peasants));
    assert_eq!(got[1].action, SlotAction::Idle(IdleKind::Mines));
}

/// Гейт `usage = gc_obj_usage_center` (= 3, dmscript.global:310) — `:1744`.
/// Любое другое назначение постройки кнопок не даёт.
#[test]
fn only_the_town_hall_shows_them() {
    let a = atlas();
    for usage in [0i64, 1, 2, 4, 5, 7, 17, 29] {
        assert!(
            build::idle_slots(true, usage, 3, 3, &a).is_empty(),
            "usage {usage} — не ратуша"
        );
    }
    assert_eq!(build::idle_slots(true, 3, 3, 3, &a).len(), 2);
}

/// Альфа `1 / 0.3` и `Enabled = idlecount>0` — по КОЛИЧЕСТВУ, а не по номеру
/// кнопки (`_misc_SwitchFloat(0.3, 1, idlecount>0)`, `:1765-1767`,
/// `:1783-1785`). Число видно только при ненуле (`:1760-1763`, `:1778-1781`).
#[test]
fn alpha_and_enabled_follow_the_count_not_the_index() {
    let a = atlas();
    let none = build::idle_slots(true, 3, 0, 0, &a);
    for s in &none {
        assert_eq!(s.blend, 0.3, "оба нуля гасятся одинаково");
        assert!(!s.enabled);
        assert_eq!(systems::slot_count_text(s.count, 0, 0, false), "");
    }
    // Асимметрия ленты ресурсов (0.4 крестьяне / 0.5 шахты) в панель НЕ
    // переносится: тут у обеих кнопок 0.3.
    let some = build::idle_slots(true, 3, 7, 0, &a);
    assert_eq!(some[0].blend, 1.0);
    assert!(some[0].enabled);
    assert_eq!(systems::slot_count_text(some[0].count, 0, 0, false), "7");
    assert_eq!(some[1].blend, 0.3, "шахт нет — гаснет только шахтная");
    assert!(!some[1].enabled);
    let mines = build::idle_slots(true, 3, 0, 12, &a);
    assert_eq!(mines[0].blend, 0.3);
    assert_eq!(mines[1].blend, 1.0);
    assert!(mines[1].enabled);
    assert_eq!(systems::slot_count_text(mines[1].count, 0, 0, false), "12");
}

/// Кнопка эмулирует ТОТ ЖЕ шорткат, что кнопка ленты ресурсов и клавиша:
/// `EmulateGUIShortcut('select|idlepeasants')` / `…'select|idlemines'`
/// (`eventunitcontrol.inc:562-567` против `eventresourcepanel.inc:31-42`).
#[test]
fn the_button_fires_the_same_shortcut_as_the_resource_bar() {
    use client::logic::hotkeys::{Action, HOTKEYS_CFG};
    assert_eq!(
        IdleKind::Peasants.shortcut(),
        Action::SelectPeasants { idle: true }
    );
    assert_eq!(IdleKind::Mines.shortcut(), Action::SelectIdleMines);
    let by = |name: &str| {
        HOTKEYS_CFG
            .iter()
            .find(|e| e.action == name)
            .and_then(|e| e.ours)
    };
    assert_eq!(
        by("select|idlepeasants"),
        Some(IdleKind::Peasants.shortcut())
    );
    assert_eq!(by("select|idlemines"), Some(IdleKind::Mines.shortcut()));
}

/// Обработчик клика — одна строка `EmulateGUIShortcut`, без своей команды и
/// без модификаторов: сверка исходником, потому что наблюдать в тесте нечего
/// (ветка шортката живёт в `crate::input`).
#[test]
fn the_click_arm_only_emulates() {
    let src = include_str!("systems.rs");
    let arm = src
        .split("SlotAction::Idle(kind) =>")
        .nth(1)
        .expect("ветки клика по кнопке простоя нет");
    assert!(
        arm.starts_with(" fired.emulate(kind.shortcut()),"),
        "клик обязан только поднимать шорткат, а не слать команду: {}",
        &arm[..arm.len().min(80)]
    );
}

/// Ширину правого блока кнопки раздвигают ВСЕГДА: `controlBtnMaxX :=
/// cIdleMinesX` стои́т до всякой проверки счётчика (`:1750`), значит у
/// достроенной ратуши четыре столбца и при обоих нулях.
#[test]
fn the_town_hall_panel_is_four_columns_wide_even_at_zero() {
    let columns = |slots: &[Slot]| {
        slots
            .iter()
            .map(|s| (s.gx as isize + 1).max(0) as usize)
            .max()
            .unwrap_or(0)
    };
    assert_eq!(columns(&build::idle_slots(true, 3, 0, 0, &atlas())), 4);
}

/// Ратуша живых данных: `usage = 3` (unit.script:2371,
/// `SetObjBuildingExtProperties(..., gc_obj_usage_center, ...)`), а мельница
/// и шахта — нет. Гейт кнопок читается именно отсюда.
#[test]
fn live_town_hall_has_usage_center() {
    let Some(w) = super::tests_upgrades::live_world() else {
        return;
    };
    let usage = |sid: &str| {
        let c = sim::classgen::building_index_for(&w.building_classes, 0, sid)
            .unwrap_or_else(|| panic!("{sid}: класса нет"));
        w.building_classes[c as usize].usage
    };
    assert_eq!(usage("auscen"), 3, "ратуша — gc_obj_usage_center");
    assert_ne!(usage("eurmil"), 3);
    assert_ne!(usage("eurgol"), 3);
}

/// Фундамент ратуши кнопок простоя НЕ показывает: блок открыт гейтом
/// `:727 if (TObj(pobj).bbuilt) or (bmorethenonetype)` (`begin` `:728`,
/// парный `end` `:1994`), а внутри блока простоя `not bmorethenonetype`
/// истинно (`:1744`) — остаётся ровно `bbuilt`, тот же флаг, что у
/// `bshowunitinfo` (`:650`). Значит правый блок недостроя пуст и
/// `controlBtnMaxX` (`:1750`) не растёт: столбцов ноль.
#[test]
fn the_construction_site_shows_no_idle_buttons() {
    let a = atlas();
    let columns = |slots: &[Slot]| {
        slots
            .iter()
            .map(|s| (s.gx as isize + 1).max(0) as usize)
            .max()
            .unwrap_or(0)
    };
    for (peasants, mines) in [(0usize, 0usize), (18, 0), (0, 4), (18, 4)] {
        let got = build::idle_slots(false, 3, peasants, mines, &a);
        assert!(
            got.is_empty(),
            "фундамент ратуши: кнопок нет ни при каком счётчике ({peasants}/{mines})"
        );
        assert_eq!(
            columns(&got),
            0,
            "ширину правого блока недострой не трогает"
        );
    }
    // Достроенная — те же данные дают обе клетки и четыре столбца.
    let built = build::idle_slots(true, 3, 18, 4, &a);
    assert_eq!(built.len(), 2);
    assert_eq!(columns(&built), 4);
}
