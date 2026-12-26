//! Экран загрузки (`_gui_ProcessProgressBar`, `lib/gui.script:2445-2498`):
//! числа, раскладка и правило подписи.
//!
//! Экран собирается НЕ из `data/hud/progressbar/bar.load.game.<H>.<N>.cfg`,
//! хотя те файлы и лежат в поставке: конфиг задаёт только стартовый вид, а
//! каждый показ пересобирает детей заново (`RemoveGUIChildren(barHnd)`,
//! `:2450`) тем же кодом. Конфиги при этом полезны как сверка — их числа
//! совпадают с тем, что строит процедура.
//!
//! Три элемента:
//!
//! 1. `background` — картинка `progressbar<N>`, где `N` выбран ОДИН раз за
//!    запуск (`Floor(1 + 8*random)`, `docreate.inc:151`), по центру экрана,
//!    размером по ведру высоты окна ([`bar_size`]);
//! 2. `paper_background` — `header.paper.large`, увеличенная в 1.25 раза
//!    ([`PAPER_SCALE`]), прижата к НИЗУ фона со смещением `-120`
//!    ([`PAPER_Y`], `:2465`);
//! 3. `txt` — подпись [`caption`] шрифтом `serif15` цветом [`TEXT_COLOR`] по
//!    центру бумаги со смещением `-7` ([`TEXT_Y`], `:2490`).
//!
//! Курсор на время показа — `crWait` (`:2493`).

/// Размер картинки-фона по высоте окна (`_gui_GetProgressBarWidthHeight`,
/// `gui.script:2422-2441`).
///
/// Вёдра ровно три. Файлы `bar.load.game.2160.*` в поставке есть, но этой
/// функцией не выбираются никогда — крупные экраны обслуживает не четвёртое
/// ведро, а `_gui_AbsScaleByDPI` (`:2464`), которое масштабирует уже
/// собранный элемент.
pub fn bar_size(viewer_h: f32) -> (f32, f32) {
    if viewer_h < 850.0 {
        (1440.0, 768.0)
    } else if viewer_h < 950.0 {
        (1687.0, 900.0)
    } else {
        (1920.0, 1024.0)
    }
}

/// `round(GetGUITextureWidth('header.paper.large') * 1.25)` (`:2465`).
pub const PAPER_SCALE: f32 = 1.25;
/// Смещение бумаги от НИЖНЕЙ кромки фона (`valBottomHeight`, `:2465`).
pub const PAPER_Y: f32 = -120.0;
/// Смещение подписи от центра бумаги (`:2490`).
pub const TEXT_Y: f32 = -7.0;
/// Цвет подписи (`:2467-2471`) — тёмно-бурый по светлой бумаге.
pub const TEXT_COLOR: (f32, f32, f32, f32) = (0.2, 0.1, 0.1, 1.0);
/// Сколько картинок фона в поставке (`progressbar1..8`; первый — `hud.mat:6402`).
pub const PICTURES: u64 = 8;

/// Номер картинки фона: `Floor(1 + 8*random)` (`docreate.inc:151`).
///
/// Выбирается ОДИН раз за запуск (условие `not gbool_gui_firstdocreate`,
/// `:145-152`), а не на каждую партию: две партии подряд показывают один и
/// тот же рисунок.
pub fn pic_number(seed: u64) -> u8 {
    (1 + seed % PICTURES) as u8
}

/// Подпись экрана (`gui.script:2473-2482`).
///
/// Порядок веток дословный: без своего текста и без максимума — строка
/// локали `gui|progress.pleasewait`; `cur > max` — «100%»; `max > 0` —
/// `floor(100*cur/max)` с процентом; и если свой текст есть, он встаёт
/// ПЕРВОЙ строкой, а проценты уходят на вторую.
///
/// `please_wait` — уже прочитанная строка локали: чистой логике незачем знать
/// про таблицы.
pub fn caption(please_wait: &str, custom: &str, cur: i64, max: i64) -> String {
    let mut text = if custom.is_empty() && max <= 0 {
        please_wait.to_string()
    } else if cur > max {
        "100%".to_string()
    } else if max > 0 {
        format!("{}%", (100 * cur).div_euclid(max))
    } else {
        String::new()
    };
    if !custom.is_empty() {
        text = format!("{custom}\n{text}");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Три ведра высоты и их числа (`gui.script:2422-2441`); четвёртого
    /// (2160) эта функция не знает, хотя конфиги под него в поставке есть.
    #[test]
    fn bar_size_has_exactly_three_buckets() {
        assert_eq!(bar_size(720.0), (1440.0, 768.0));
        assert_eq!(bar_size(849.0), (1440.0, 768.0), "порог 850 — строгий");
        assert_eq!(bar_size(850.0), (1687.0, 900.0));
        assert_eq!(bar_size(949.0), (1687.0, 900.0));
        assert_eq!(bar_size(950.0), (1920.0, 1024.0));
        assert_eq!(bar_size(2160.0), (1920.0, 1024.0), "четвёртого ведра нет");
        // Числа — из скрипта, а не из вкуса.
        assert_eq!(PAPER_SCALE, 1.25, "gui.script:2465");
        assert_eq!(PAPER_Y, -120.0, "gui.script:2465");
        assert_eq!(TEXT_Y, -7.0, "gui.script:2490");
        assert_eq!(TEXT_COLOR, (0.2, 0.1, 0.1, 1.0), "gui.script:2467-2471");
    }

    /// Номер картинки — 1..8 включительно (`docreate.inc:151`).
    #[test]
    fn picture_number_stays_in_range() {
        assert_eq!(PICTURES, 8, "progressbar1..8, hud.mat:6402");
        for seed in [0u64, 1, 7, 8, 9, u64::MAX] {
            let n = pic_number(seed);
            assert!((1..=8).contains(&n), "seed {seed} дал {n}");
        }
        assert_eq!(pic_number(0), 1);
        assert_eq!(pic_number(7), 8);
        assert_eq!(pic_number(8), 1, "по кругу");
    }

    /// Четыре ветки подписи в дословном порядке (`gui.script:2473-2482`).
    #[test]
    fn caption_follows_the_original_branches() {
        let wait = "Пожалуйста, подождите";
        // Ни текста, ни максимума — строка локали.
        assert_eq!(caption(wait, "", 0, 0), wait);
        // Проценты.
        assert_eq!(caption(wait, "", 0, 10), "0%");
        assert_eq!(caption(wait, "", 5, 10), "50%");
        assert_eq!(caption(wait, "", 10, 10), "100%");
        // Перебор — тоже 100%, а не 110% (`:2476-2477`).
        assert_eq!(caption(wait, "", 11, 10), "100%");
        // Свой текст встаёт ПЕРВОЙ строкой, проценты — второй.
        assert_eq!(caption(wait, "Генерация", 1, 4), "Генерация\n25%");
        // Свой текст без максимума: вторая строка пуста, но перевод строки
        // оригинал ставит всё равно (`:2482` не смотрит на пустоту).
        assert_eq!(caption(wait, "Генерация", 0, 0), "Генерация\n");
        // Округление ВНИЗ (`floor`, `:2480`).
        assert_eq!(caption(wait, "", 1, 3), "33%");
        assert_eq!(caption(wait, "", 2, 3), "66%");
    }
}
