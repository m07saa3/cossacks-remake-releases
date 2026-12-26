//! Тон кнопок главного меню (`showmainmenu.inc`, 227 строк, прочитан целиком).
//!
//! У оригинала цвет кнопки складывается из ЧЕТЫРЁХ независимых механизмов, и
//! путать их нельзя:
//!
//! 1. `_gui_SetupTColorInteger` — цвет ПОДПИСИ, четыре канала и множитель
//!    ([`crate::logic::guicolor`], `:15`);
//! 2. `SetGUIElementUserColor` + `UseUserColor` — RGBA-множитель САМОГО
//!    материала кнопки (`:22-23`): в главном меню это тёплый тон, а в лобби
//!    тот же вызов с `(1, 1, 1, alpha)` работает как приглушение
//!    (`showcustomgame.inc:593-703`);
//! 3. `SetGUIElementUserBlend` — множитель альфы элемента (в лобби им гасят
//!    кнопки нижнего ряда, `showcustomgame.inc:425`, `:431`, `:439`);
//! 4. `SetGUIElementColor` — ПРЯМАЯ подмена цвета элемента; в главном меню ею
//!    перекрашивают подпись двух кнопок (`:129`, `:133`), и там альфа 1, а не
//!    0.9 от множителя.
//!
//! Меню матча и экран настроек `UserColor` не используют вовсе (`grep` по
//! `showmenu.inc` и `showsettings.inc` — ноль), поэтому тон НЕ умолчание
//! виджета, а свойство экрана.

/// Тон по умолчанию, который `ShowButton` ставит КАЖДОЙ кнопке (`:22-23`).
pub const TINT_BASE: (f32, f32, f32, f32) = (1.0, 0.85, 0.75, 1.0);
/// Кампания и мультиплеер — темнее и теплее (`:128`, `:132`).
pub const TINT_ACCENT: (f32, f32, f32, f32) = (1.0, 0.7, 0.5, 1.0);
/// «Выход» — между ними (`:146`).
pub const TINT_EXIT: (f32, f32, f32, f32) = (1.0, 0.8, 0.7, 1.0);
/// Подпись кампании и мультиплеера перекрашивается ПРЯМО, минуя множитель
/// (`SetGUIElementColor`, `:129`, `:133`): альфа здесь 1, а не 0.9.
pub const LABEL_ACCENT: (f32, f32, f32, f32) = (1.0, 0.9, 0.7, 1.0);

/// Кнопки главного меню в порядке создания (`:126-144`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Btn {
    Campaign,
    Multiplayer,
    RandomMap,
    Tutorial,
    LoadGame,
    LoadReplay,
    Encyclopedia,
    Settings,
    ModManager,
    Editor,
    Exit,
}

/// Материал кнопки: `btn.large` у трёх «крупных», `btn.medium` у остальных
/// (`:124-125`, `:126`, `:130`, `:144`).
pub fn material(b: Btn) -> &'static str {
    match b {
        Btn::Campaign | Btn::Multiplayer | Btn::Exit => "btn.large",
        _ => "btn.medium",
    }
}

/// Тон материала кнопки (`:22-23` для всех, переопределения `:128`, `:132`,
/// `:146`).
pub fn tint(b: Btn) -> (f32, f32, f32, f32) {
    match b {
        Btn::Campaign | Btn::Multiplayer => TINT_ACCENT,
        Btn::Exit => TINT_EXIT,
        _ => TINT_BASE,
    }
}

/// Прямая подмена цвета подписи, если она есть (`:129`, `:133`).
/// `None` — подпись остаётся общей `btncolor` из `:15`.
pub fn label_override(b: Btn) -> Option<(f32, f32, f32, f32)> {
    matches!(b, Btn::Campaign | Btn::Multiplayer).then_some(LABEL_ACCENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Базовый тон стоит на КАЖДОЙ кнопке (`ShowButton`, `:22-23`), а три
    /// переопределяют его сразу после создания (`:128`, `:132`, `:146`).
    #[test]
    fn every_button_is_warm_and_three_are_warmer() {
        assert_eq!(tint(Btn::RandomMap), TINT_BASE);
        assert_eq!(tint(Btn::Encyclopedia), TINT_BASE);
        assert_eq!(tint(Btn::Editor), TINT_BASE);
        assert_eq!(tint(Btn::Campaign), TINT_ACCENT, "showmainmenu.inc:128");
        assert_eq!(tint(Btn::Multiplayer), TINT_ACCENT, "showmainmenu.inc:132");
        assert_eq!(tint(Btn::Exit), TINT_EXIT, "showmainmenu.inc:146");
        // Красный канал не трогают нигде — тон только гасит зелёный и синий.
        for b in [Btn::RandomMap, Btn::Campaign, Btn::Exit] {
            assert_eq!(tint(b).0, 1.0, "красный остаётся единицей");
            assert_eq!(tint(b).3, 1.0, "альфа тона — единица");
            assert!(tint(b).1 > tint(b).2, "зелёный выше синего: тон ТЁПЛЫЙ");
        }
    }

    /// Материал: три крупные кнопки и восемь обычных (`:124-125`).
    #[test]
    fn only_three_buttons_are_large() {
        assert_eq!(material(Btn::Campaign), "btn.large");
        assert_eq!(material(Btn::Multiplayer), "btn.large");
        assert_eq!(material(Btn::Exit), "btn.large");
        for b in [
            Btn::RandomMap,
            Btn::Tutorial,
            Btn::LoadGame,
            Btn::LoadReplay,
            Btn::Encyclopedia,
            Btn::Settings,
            Btn::ModManager,
            Btn::Editor,
        ] {
            assert_eq!(material(b), "btn.medium", "{b:?}");
        }
    }

    /// Подпись двух кнопок перекрашивается ПРЯМО (`SetGUIElementColor`), и её
    /// альфа единица — множитель 0.9 из `:15` сюда не попадает.
    #[test]
    fn label_override_bypasses_the_multiplier() {
        assert_eq!(label_override(Btn::Campaign), Some(LABEL_ACCENT));
        assert_eq!(label_override(Btn::Multiplayer), Some(LABEL_ACCENT));
        assert_eq!(label_override(Btn::Exit), None, "у «Выхода» подпись общая");
        assert_eq!(label_override(Btn::RandomMap), None);
        assert_eq!(LABEL_ACCENT.3, 1.0, "прямая подмена — альфа 1, не 0.9");
        // Общая подпись меню — та же пара чисел, что в меню матча.
        let common = crate::logic::pausemenu::BTN_TEXT;
        assert_eq!(common, (255, 220, 170, 255), "showmainmenu.inc:15");
    }
}
