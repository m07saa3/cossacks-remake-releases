//! Вид меню матча (`ShowMenu`, `showmenu.inc`, 138 строк, прочитан целиком).
//!
//! Функционально меню у нас было и раньше ([`crate::pause`]); здесь —
//! ЧИСЛА оригинала: заголовок, ритм кнопок и размер бумажного окна.
//!
//! Окно строит тот же виджет, что у окна итога, —
//! `_gui_CreatePaperWindow(..., bgalpha = 1, bShowBlick = False)` (`:124`),
//! то есть блика у меню нет. Крестика тоже нет: строка его создания
//! ЗАКОММЕНТИРОВАНА (`:128`) — в отличие от окна итога, где крестик живой
//! (`showendgame.inc:73`).
//!
//! Маска у меню светлее, чем у итога: `UserBlend = 0.325` (`:57`) против
//! `0.65` (`showendgame.inc:47`).

/// Заголовок `gui|menu.gamemenu` (`:11`), шрифт `gc_font_serif_21` (`:97`).
pub const HEADER_KEY: &str = "menu.gamemenu";
/// Отступ заголовка от верха окна: `cmargin4` (`:97`, `cmargin = 6`).
pub const HEADER_Y: f32 = 24.0;
/// Заголовок: `_gui_SetupTColorInteger(48, 32, 32, 255, 1, color)` (`:34`) —
/// четыре канала 0..255 и множитель, то есть sRGB `#302020` с альфой 1.
/// Считается через [`crate::logic::guicolor::setup_tcolor_integer`].
pub const HEADER_COLOR: (u8, u8, u8, u8) = (48, 32, 32, 255);
pub const HEADER_BRIGHT: f32 = 1.0;
/// Тень заголовка: `_gui_SetupTColorInteger(255, 238, 223, 168, 1, shcolor)`
/// (`:33`) — тёплая почти-белая при альфе `168/255 ≈ 0.66`, а НЕ непрозрачная
/// жёлто-кремовая: четвёртое число здесь альфа, а не третий канал. Смещение
/// `(1, 2)` (`_gui_CreateTextShadowed(..., 1, 2, shcolor, ...)`, `:97`).
pub const HEADER_SHADOW: (u8, u8, u8, u8) = (255, 238, 223, 168);
pub const HEADER_SHADOW_BRIGHT: f32 = 1.0;
pub const HEADER_SHADOW_OFFSET: (f32, f32) = (1.0, 2.0);

/// Подпись кнопки: `gc_font_serif_15` и
/// `_gui_SetupTColorInteger(255, 220, 170, 255, 0.9, btncolor)` (`:35`, `:48`).
///
/// Множитель `0.9` гасит ВСЕ каналы, включая альфу (`gui.script:87-92`), то
/// есть цвет получается `(229, 198, 153)` при альфе `0.9`, а не исходный
/// `(255, 220, 170)`. «Отдельного бленда» в этой подписи нет.
pub const BTN_TEXT: (u8, u8, u8, u8) = (255, 220, 170, 255);
pub const BTN_TEXT_BRIGHT: f32 = 0.9;
/// Материал кнопки (`:98`); состояния берутся как `btn.large.<state>`.
pub const BTN_MATERIAL: &str = "btn.large";
/// Размер `btn.large.normal` (`hud.mat:640-641`).
pub const BTN_SIZE: (f32, f32) = (235.0, 51.0);

/// `cmargin` и производные (`:13-21`), `cSmallOffset` (`:87`).
pub const MARGIN: f32 = 6.0;
pub const SMALL_OFFSET: f32 = 10.0;
/// `cMinWidth` / `cMinHeight` (`:23-24`) — те же, что у окна итога.
pub const MIN_WIDTH: f32 = 200.0;
pub const MIN_HEIGHT: f32 = 140.0;

/// Пункт меню в терминах ОРИГИНАЛА: по нему берётся отступ сверху.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    /// `bcontinue` (`:99`).
    Continue,
    /// `btraderesources` (`:102`).
    TradeResources,
    /// `bsettings` (`:111`) — единственный с прибавкой 25.
    Settings,
    /// `bsavereplay` (`:112`).
    SaveReplay,
    /// `bsavegame` (`:113`), `bloadgame` (`:114`).
    SaveGame,
    LoadGame,
    /// `bsurrender` (`:116`) и `bstatistics` (`:118`) — одна и та же строка
    /// раскладки: показывается либо та, либо другая.
    SurrenderOrStatistics,
    /// `bexittomainmenu` (`:120`).
    ExitToMainMenu,
}

/// Отступ кнопки от НИЖНЕЙ кромки предыдущего элемента (`:99-120`).
///
/// Три значения: `cmargin2 = 12` у большинства, `cmargin2 + cSmallOffset = 22`
/// у тех, что отделяют смысловые группы, и `cmargin2 + 25 = 37` у настроек —
/// единственная кнопка с голым числом вместо константы.
pub fn gap(item: Item) -> f32 {
    let base = MARGIN * 2.0;
    match item {
        Item::Continue | Item::SaveGame | Item::LoadGame | Item::ExitToMainMenu => base,
        Item::TradeResources | Item::SaveReplay | Item::SurrenderOrStatistics => {
            base + SMALL_OFFSET
        }
        Item::Settings => base + 25.0,
    }
}

/// Размер бумажного окна (`:123-124`).
///
/// Ширина — `max(cMinWidth, самый широкий текст) + cmargin8*2`, то есть тот же
/// запас 96, что у окна итога. Высота — `max(cMinHeight, низ последней кнопки
/// + cmargin7)`, где `cmargin7 = 42`; заметь несимметричность: снизу поле есть,
/// сверху его нет — заголовок сам отступает на `cmargin4`.
pub fn window_rect(widest: f32, bottom: f32) -> (f32, f32) {
    // Поле `cmargin7` уже внутри `bottom` (см. [`content_bottom`]), поэтому
    // здесь только минимум — как в `Max(maxheight, ...)` оригинала (`:123`).
    (
        widest.max(MIN_WIDTH) + MARGIN * 8.0 * 2.0,
        bottom.max(MIN_HEIGHT),
    )
}

/// Высота содержимого: заголовок сверху плюс кнопки со своими отступами.
/// Возвращает низ последней кнопки — вход для [`window_rect`].
pub fn content_bottom(header_h: f32, items: &[Item]) -> f32 {
    let mut y = HEADER_Y + header_h;
    for it in items {
        y += gap(*it) + BTN_SIZE.1;
    }
    y + MARGIN * 7.0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Три отступа и их источники (`showmenu.inc:99-120`).
    #[test]
    fn gaps_have_exactly_three_values() {
        assert_eq!(gap(Item::Continue), 12.0, "cmargin2");
        assert_eq!(gap(Item::SaveGame), 12.0);
        assert_eq!(gap(Item::LoadGame), 12.0, "showmenu.inc:114");
        assert_eq!(gap(Item::ExitToMainMenu), 12.0);
        assert_eq!(gap(Item::TradeResources), 22.0, "cmargin2 + cSmallOffset");
        assert_eq!(gap(Item::SaveReplay), 22.0);
        assert_eq!(gap(Item::SurrenderOrStatistics), 22.0);
        assert_eq!(gap(Item::Settings), 37.0, "cmargin2 + 25, голое число :111");
        assert_eq!(MARGIN, 6.0, "showmenu.inc:13");
        assert_eq!(SMALL_OFFSET, 10.0, "showmenu.inc:87");
    }

    /// Ширина окна — как у окна итога (`+96`), высота — с полем `cmargin7`
    /// СНИЗУ и без поля сверху (`:123-124`).
    #[test]
    fn window_width_matches_the_endgame_rule() {
        assert_eq!(window_rect(0.0, 0.0), (296.0, 140.0), "минимумы 200 и 140");
        assert_eq!(window_rect(300.0, 0.0).0, 396.0);
        assert_eq!(MIN_WIDTH, 200.0, "showmenu.inc:23");
        assert_eq!(MIN_HEIGHT, 140.0, "showmenu.inc:24");
        // Те же минимумы, что у окна итога — экраны делят константы.
        assert_eq!(
            (MIN_WIDTH, MIN_HEIGHT),
            (client_endgame_min_width(), client_endgame_min_height()),
            "минимумы обоих окон обязаны совпадать"
        );
    }

    fn client_endgame_min_width() -> f32 {
        crate::logic::endgame::MIN_WIDTH
    }
    fn client_endgame_min_height() -> f32 {
        crate::logic::endgame::MIN_HEIGHT
    }

    /// Цвета меню считаются общей [`crate::logic::guicolor`] и по ЧЕТЫРЁМ
    /// числам подписи (`showmenu.inc:33-35`). Круг 1 читал тень как
    /// `(238, 223, 168)` — сдвиг на аргумент, потерянная ведущая 255 и
    /// потерянная альфа; тестов на цвет не было, потому промах и прошёл.
    #[test]
    fn colors_come_from_four_channels_and_a_multiplier() {
        use crate::logic::guicolor::setup_tcolor_integer;
        let (r, g, b, a) = HEADER_SHADOW;
        let sh = setup_tcolor_integer(r, g, b, a, HEADER_SHADOW_BRIGHT);
        assert_eq!(sh.0, 1.0, "тень почти белая: красный 255");
        assert!((sh.3 - 168.0 / 255.0).abs() < 1e-6, "и полупрозрачная");
        assert_ne!(
            (r, g, b),
            (238, 223, 168),
            "четвёртое число — альфа, а не синий"
        );
        let (r, g, b, a) = BTN_TEXT;
        let btn = setup_tcolor_integer(r, g, b, a, BTN_TEXT_BRIGHT);
        assert!((btn.0 - 0.9).abs() < 1e-6, "множитель гасит и красный");
        assert!((btn.3 - 0.9).abs() < 1e-6, "и альфу тоже");
        let (r, g, b, a) = HEADER_COLOR;
        let head = setup_tcolor_integer(r, g, b, a, HEADER_BRIGHT);
        assert_eq!(head.3, 1.0, "заголовок непрозрачный");
        assert!((head.0 - 48.0 / 255.0).abs() < 1e-6, "#302020");
    }

    /// Низ содержимого: заголовок на `cmargin4`, кнопки со своими отступами,
    /// снизу поле `cmargin7 = 42` (`:123`).
    #[test]
    fn content_bottom_stacks_header_and_buttons() {
        let h = 26.0;
        // Одна кнопка «Продолжить»: 24 + 26 + 12 + 51 + 42.
        assert_eq!(
            content_bottom(h, &[Item::Continue]),
            24.0 + 26.0 + 12.0 + 51.0 + 42.0
        );
        // Пустое меню — только заголовок и поле снизу.
        assert_eq!(content_bottom(h, &[]), 24.0 + 26.0 + 42.0);
        assert_eq!(BTN_SIZE, (235.0, 51.0), "hud.mat:640-641");
        assert_eq!(HEADER_Y, 24.0, "cmargin4, showmenu.inc:97");
    }
}
