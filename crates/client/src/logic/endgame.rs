//! Окно итога партии (`ShowEndGame`, `showendgame.inc`, `eventendgame.inc`).
//!
//! Здесь — числа и правила; сущности — в [`crate::endgame`].
//!
//! Окно модальное: полноэкранная маска `gc_gui_material_black` с
//! `UserBlend = 0.65` (`showendgame.inc:43`, `:47`), поверх неё бумажное окно
//! ([`window_rect`]) и текст шрифтом `gc_font_serif_21` цветом
//! `#321900` (`:51-55`). Появляется, когда у игрока интерфейса есть итог, и
//! ПАУЗИТ оффлайновую партию (`SetProgressingPauseMode(True)`,
//! `doprogress.inc:555-556`).

/// Цвет текста `#321900` (`showendgame.inc:51`).
pub const TEXT_HEX: (u8, u8, u8) = (0x32, 0x19, 0x00);
/// Маска затемнения (`:47`).
pub const MASK_ALPHA: f32 = 0.65;
/// `cmargin = 6`; в ширину окна входит `cmargin8*2 = 96` (`:58-71`).
pub const MARGIN: f32 = 6.0;
pub const MIN_WIDTH: f32 = 200.0;
pub const MIN_HEIGHT: f32 = 140.0;
/// Крестик `btn.close` в правом верхнем углу окна (`:73`).
pub const CLOSE_OFFSET: (f32, f32) = (-5.0, 7.0);

/// Какой текст показать (`showendgame.inc:14-31`).
///
/// Ключи локали даны как есть, вместе с опечаткой оригинала: победа в
/// одиночной игре — `text.engame.win` (без первой `d`), поражение —
/// `text.endgame.lose`. Сетевые варианты берутся другой процедурой
/// (`_misc_GetNewTextLocale`), кампания — из таблицы `misc`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndText {
    /// `text.engame.win` / `text.endgame.lose` (`gui`).
    Single(&'static str),
    /// `text.engame.win.mp` / `text.engame.lose.mp` — сеть и карта-битва.
    Multiplayer(&'static str),
    /// `endgame.campaign.victory` (`misc`) — победа в сценарии.
    Campaign,
}

/// Итог глазами игрока интерфейса.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Win,
    Lose,
}

/// Ветвление текста.
///
/// `online_or_battle` — ОДНО условие оригинала `(_net_IsOnline) or
/// (gMap.bbattle)` (`:16`, `:27`): карта-битва даёт «сетевой» текст и в
/// оффлайне, поэтому имя аргумента названо целиком, а не `online`. У нас
/// карт-битв не бывает: сценарии `battle`/`formation` — это
/// `MatchStage::Sandbox`, где окно итога не показывается вовсе
/// (`crate::hud::decided_for_me`).
pub fn end_text(verdict: Verdict, online_or_battle: bool, campaign: bool) -> EndText {
    match verdict {
        Verdict::Win if online_or_battle => EndText::Multiplayer("text.engame.win.mp"),
        Verdict::Win if campaign => EndText::Campaign,
        Verdict::Win => EndText::Single("text.engame.win"),
        Verdict::Lose if online_or_battle => EndText::Multiplayer("text.engame.lose.mp"),
        Verdict::Lose => EndText::Single("text.endgame.lose"),
    }
}

/// Размер бумажного окна по размеру текста (`showendgame.inc:71`).
///
/// Дословно: `width = round((max(tw, 200) + 96) * dpi)`,
/// `height = round(max(th, 140) * dpi)`. Ширина берёт запас на поля с ОБЕИХ
/// сторон (`cmargin8*2`), высота — нет: окно ниже 140 не бывает, но и полей
/// по вертикали не добавляет.
pub fn window_rect(text_w: f32, text_h: f32, dpi: f32) -> (f32, f32) {
    let w = (text_w.max(MIN_WIDTH) + MARGIN * 8.0 * 2.0) * dpi;
    let h = text_h.max(MIN_HEIGHT) * dpi;
    (w.round(), h.round())
}

/// Что делает закрытие окна в ОФФЛАЙНОВОЙ партии без сценария
/// (`eventendgame.inc:21`, `:59-66` и `:70-116`).
///
/// Ключей два, и ведут они в РАЗНЫЕ места — это не синонимы:
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Close {
    /// BackSpace и отдельный тег Hide (ветка `:21`):
    /// `gamemode := spectator` (`:61`), окно скрыть (`:62`), миникарта
    /// обратно (`:63`), `SetProgressingPauseMode(False)` (`:64`) и
    /// `ExecuteState('ShowPause')` (`:65`). Гейт ветки — `not
    /// gScenario.bexists` (`:59`).
    ///
    /// # «Наблюдатель» здесь НЕ отбирает управление
    ///
    /// `gc_gamemode_spectator` — это РЕЖИМ ЭКРАНА, и все его читатели
    /// проверяют `gamemode = game OR spectator`, то есть ведут себя
    /// одинаково — все ДЕВЯТЬ: `doprogress.inc:241`, `onshortcut1.inc:5`,
    /// `miscext2.script:3662`, `:3709`, `eventconnectstatemessage.inc:26`,
    /// `onlaneventsession.inc:281`, `units/global.inc/progress.inc:54`,
    /// `units/unit.inc/nothing.inc:452` и `:489`. Приказы гасит ДРУГОЙ флаг —
    /// `gbool_gui_bspectator` в `bProcess` (`onmousedown.inc:80`,
    /// `onshortcut.inc:195`, `eventunitcontrol.inc:77`), а он ставится
    /// ЕДИНСТВЕННЫЙ раз, при генерации карты, по стране игрока
    /// (`gc_spectator_countryid`, `initmapgen.inc:192-212`), и закрытием окна
    /// не трогается.
    ///
    /// Что `:61` меняет на самом деле: под строгим `gamemode = game`
    /// (`doprogress.inc:539`) лежат ДВА действия — показ окна итога и
    /// `SetProgressingPauseMode(True)` (`:556`), поэтому смена режима гасит и
    /// перепоказ, и повторную паузу, а не отбирает контроль. У нас ту же
    /// работу делает [`crate::hud::BannerRes::dismissed`], поэтому отдельного
    /// «режима наблюдателя» в клиенте не нужно (кирпич N-C16c часть 5).
    Spectate,
    /// Escape и КРЕСТИК окна (крестик шлёт тот же тег,
    /// `showendgame.inc:73`): окно скрыть (`:115`) и открыть СТАТИСТИКУ —
    /// `gamemode := endgamestatistics`, страница `population`, игрок —
    /// интерфейсный, `ExecuteState('ShowEndGameStatistics')`, миникарта прочь
    /// (`:110-114`). Гейт ветки — `gScenario.bactive` ЛОЖЬ (`:79`, `else` на
    /// `:105`).
    ///
    /// Паузу эта ветка НЕ снимает: `SetProgressingPauseMode(False)` есть
    /// только у BackSpace (`:64`).
    Statistics,
}

/// `press = 'c'`; `backspace` — тег `btnBackSpace`/`tagHide` (`:21`), иначе
/// `btnEscape` (`:70`).
///
/// Флаги сценария у веток РАЗНЫЕ — `not gScenario.bexists` у BackSpace
/// (`:59`) против `gScenario.bactive` у Escape (`:79`). Для скирмиша это одно
/// и то же (сценария нет ни в каком смысле), поэтому здесь один аргумент; для
/// кампании ветки разойдутся, и тогда их придётся разделить.
/// В сети ветки меняются местами (eventendgame.inc:39-46,70-76).
pub fn close_action(backspace: bool, online: bool) -> Close {
    if backspace != online {
        Close::Spectate
    } else {
        Close::Statistics
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ветвление текста, включая опечатку `engame` в ключе победы
    /// (`showendgame.inc:9`, `:17`, `:22`, `:28`).
    #[test]
    fn end_text_branches_follow_the_script() {
        assert_eq!(
            end_text(Verdict::Win, false, false),
            EndText::Single("text.engame.win"),
            "опечатка оригинала переносится как есть"
        );
        assert_eq!(
            end_text(Verdict::Lose, false, false),
            EndText::Single("text.endgame.lose")
        );
        // Сеть (или карта-битва) старше кампании: условие `:16` проверяется
        // первым.
        assert_eq!(
            end_text(Verdict::Win, true, true),
            EndText::Multiplayer("text.engame.win.mp")
        );
        assert_eq!(end_text(Verdict::Win, false, true), EndText::Campaign);
        // У поражения ветки кампании нет вовсе (`:25-31`).
        assert_eq!(
            end_text(Verdict::Lose, true, true),
            EndText::Multiplayer("text.engame.lose.mp")
        );
        assert_eq!(
            end_text(Verdict::Lose, false, true),
            EndText::Single("text.endgame.lose")
        );
    }

    /// Размер окна: минимумы 200×140 и запас 96 по ширине (`:67-71`).
    #[test]
    fn window_rect_keeps_minimums_and_side_margins() {
        assert_eq!(
            window_rect(0.0, 0.0, 1.0),
            (296.0, 140.0),
            "минимальное окно"
        );
        assert_eq!(window_rect(300.0, 200.0, 1.0), (396.0, 200.0));
        assert_eq!(window_rect(350., 50., 1.), (446., 140.));
        assert_eq!(window_rect(350., 50., 2.), (892., 280.));
        // Высота минимума не добирает полей — в отличие от ширины.
        assert_eq!(window_rect(100.0, 139.0, 1.0), (296.0, 140.0));
        // DPI множит уже посчитанное и округляет (`round`).
        assert_eq!(window_rect(100.0, 140.0, 1.5), (444.0, 210.0));
        assert_eq!(
            MARGIN * 8.0 * 2.0,
            96.0,
            "cmargin8*2, showendgame.inc:58-66"
        );
        assert_eq!(MASK_ALPHA, 0.65, "showendgame.inc:47");
        assert_eq!(TEXT_HEX, (0x32, 0x19, 0x00), "showendgame.inc:51");
        assert_eq!(CLOSE_OFFSET, (-5.0, 7.0), "showendgame.inc:73");
    }

    /// «Наблюдатель» после закрытия — это защёлка показа, а не потеря
    /// управления: приказы гасит `gbool_gui_bspectator`, который ставится
    /// только при генерации карты (`initmapgen.inc:192-212`) и закрытием окна
    /// не трогается. Сторож держит решение НЕ заводить `SIDE_OBSERVER` на
    /// этом пути: иначе следующий агент «починит» то, чего в оригинале нет.
    #[test]
    fn closing_does_not_take_control_away() {
        let eg = include_str!("../endgame.rs");
        let hud = include_str!("../hud.rs");
        for (name, src) in [("endgame.rs", eg), ("hud.rs", hud)] {
            let code: String = src
                .lines()
                .filter(|l| !l.trim_start().starts_with("//"))
                .collect::<Vec<_>>()
                .join(" ");
            // Наблюдатель у нас УЖЕ есть — это сетевая роль подключения
            // (`net::SIDE_OBSERVER`, её показывает отладочная строка
            // `hud::side_str`). Второго способа сказать «я не играю» заводить
            // не надо; запрещено именно ПРИСВОЕНИЕ роли на закрытии окна.
            assert!(
                !code.contains("= Some(SIDE_OBSERVER)"),
                "{name}: закрытие окна итога НЕ назначает роль наблюдателя"
            );
        }
        assert!(
            !eg.contains("SIDE_OBSERVER"),
            "путь закрытия о наблюдателе не знает вовсе"
        );
        // Закрытие остаётся закрытием: обе клавиши ведут в разные места, но
        // обе гасят окно.
        assert_ne!(close_action(true, false), close_action(false, false));
    }

    /// Оба ключа закрывают окно, но ведут в РАЗНЫЕ места: BackSpace — в
    /// наблюдатели с экраном паузы (`eventendgame.inc:59-66`), Escape и
    /// крестик — в статистику (`:105-116`, `else` от `if (gScenario.bactive)`
    /// на `:79`).
    ///
    /// Круг 1 читал ветку Escape как ПУСТУЮ: разбор оборвался на
    /// `if (gScenario.bactive) then begin` и не дошёл до `else` на `:105`.
    /// Тест переписан по хвосту блока, а не подогнан под прежнее чтение.
    #[test]
    fn both_keys_close_the_window_but_lead_apart() {
        assert_eq!(
            close_action(true, false),
            Close::Spectate,
            "BackSpace — :61-65"
        );
        assert_eq!(
            close_action(false, false),
            Close::Statistics,
            "Escape — :110-115"
        );
        assert_eq!(
            close_action(true, true),
            Close::Statistics,
            "BackSpace — :39-46"
        );
        assert_eq!(
            close_action(false, true),
            Close::Spectate,
            "Escape — :70-76"
        );
    }
}
