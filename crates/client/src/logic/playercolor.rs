//! Цвет игрока: палитра МОДЕЛЕЙ `gKeyColor` и назначение цвета стороне.
//! Спека — `docs/spec/player-color.md`.
//!
//! Палитр в оригинале ДВЕ, и они не совпадают (§4.3):
//!
//! * `gKeyColor` (здесь) — таблица из скрипта, значения `ir*koef/255`. Идёт в
//!   шейдер uniform'ом `custColor` и ДОМНОЖАЕТ диффузный тексель там, где у
//!   текстуры поднята альфа: мундир, попона, вымпел на крыше, флаг на корме.
//! * палитра ИНТЕРФЕЙСА — пиксели атласа `primitives.bmp`: точки миникарты,
//!   кант миникарты, квадратики блока счёта. Она живёт в [`crate::minimap`] и
//!   к моделям отношения не имеет — путать их нельзя.
//!
//! Цвет — свойство МАТЧА, а не стороны сима: назначается в лобби и по игре не
//! меняется (§9 п. 6). Меняется только принадлежность объектов — при захвате
//! здания или бунте наёмника объект перекрашивается в цвет нового владельца.

/// `gc_MaxPlayerCount` (`dmscript.global:97`).
pub const MAX_PLAYERS: u8 = 12;
/// `gc_MaxColorCount` (`dmscript.global:121`): цветов 13 — индексы `0..=12`.
pub const MAX_COLOR_COUNT: u8 = 13;
/// `gc_player_mercenaryind` (`dmscript.global:776`) — псевдоигрок «наёмники».
pub const MERCENARY_SIDE: u8 = 11;
/// Кольцо выбора в лобби: `mod (gc_MaxColorCount-1)` (`eventcustomgame.inc:205`)
/// — цвета `0..=11`, коричневый 12 и «чёрный» 13 игроку недоступны.
pub const SELECTABLE_COLORS: u8 = MAX_COLOR_COUNT - 1;
/// Множитель яркости флажка цвета в лобби (`showcustomgame.inc:704`).
pub const LOBBY_FLAG_KOEF: f32 = 1.1;

/// Таблица `GetKeyColorByPlayerIndex` (`classes.script:7990-8011`):
/// `(ir, ig, ib, koef)`. Значение uniform'а — `ir*koef/255` и т. д.
/// (`:8012-8014`), БЕЗ клампа в 1.0: у цветов 4 и 6 множитель законно 1.2.
///
/// 13-й («чёрный») в игровом выборе недостижим и существует ради
/// совместимости старых сценариев (`serial.script:381-382`) — держим его,
/// чтобы таблица совпадала с оригиналом строка в строку.
const KEY_COLOR_TABLE: [(u16, u16, u16, f32); 14] = [
    (164, 0, 0, 1.15),    // 0 красный      :7991
    (15, 85, 192, 1.2),   // 1 синий        :7992 (ig = 60+25)
    (44, 180, 148, 1.15), // 2 бирюзовый    :7993
    (127, 50, 190, 1.1),  // 3 фиолетовый   :7996 (koef по умолчанию)
    (255, 90, 0, 1.2),    // 4 оранжевый    :7997
    (0, 164, 0, 1.0),     // 5 зелёный      :8000
    (140, 228, 255, 1.2), // 6 голубой      :8001
    (255, 80, 140, 1.0),  // 7 розовый      :8002
    (255, 190, 0, 1.0),   // 8 жёлтый       :8003
    (0, 128, 140, 1.0),   // 9 тёмно-бирюзовый :8004
    (140, 190, 80, 1.0),  // 10 оливковый   :8005
    (110, 90, 35, 1.1),   // 11 хаки        :8006
    (101, 52, 0, 1.1),    // 12 коричневый (наёмник) :8007
    (50, 50, 68, 1.2),    // 13 «чёрный»    :8008
];

/// Ветка `else` таблицы (`classes.script:8009-8010`): белый × koef 1.1.
const KEY_COLOR_ELSE: (u16, u16, u16, f32) = (255, 255, 255, 1.1);

/// `gKeyColor[color]` — множитель диффузного текселя под маской.
///
/// Индексы вне таблицы дают белый × 1.1, как `else` оригинала. Само по себе
/// это ещё не значит, что объект покрасится: [`applies`] отсекает всё, что
/// вне `0..gc_MaxColorCount`.
pub fn key_color(color: u8) -> [f32; 3] {
    let (ir, ig, ib, koef) = KEY_COLOR_TABLE
        .get(color as usize)
        .copied()
        .unwrap_or(KEY_COLOR_ELSE);
    [
        f32::from(ir) * koef / 255.0,
        f32::from(ig) * koef / 255.0,
        f32::from(ib) * koef / 255.0,
    ]
}

/// Красится ли объект этим цветом: `_misc_ApplyKeyColorRecursiveChild` при
/// `colorInd` вне `0..gc_MaxColorCount` не делает вообще ничего, и uniform
/// остаётся дефолтным `(0,0,0,0)` — модель без масти (`misc.script:5070`,
/// §9 п. 1).
pub fn applies(color: u8) -> bool {
    color < MAX_COLOR_COUNT
}

/// Цвет стороны по умолчанию: `color := ind`, наёмник (сторона 11) →
/// `gc_MaxColorCount-1 = 12` (`_map_ResetMapPlayer`, `map.script:123, 136-137`).
pub fn default_color(side: u8) -> u8 {
    if side == MERCENARY_SIDE {
        MAX_COLOR_COUNT - 1
    } else {
        side
    }
}

/// Цвета сторон по умолчанию — 12 слотов оригинала.
pub fn default_colors() -> Vec<u8> {
    (0..MAX_PLAYERS).map(default_color).collect()
}

/// Цвета сторон ИЗ ЗАПИСИ матча: `MatchStart::colors` через
/// [`sim::MatchStart::color_at`] — то, чем красились мундиры у хозяина партии
/// в момент записи, а не «цвет = номер стороны».
///
/// Индекс результата — СТОРОНА (`owner`), а не место в `MatchStart::slots`:
/// запись перечисляет только играющие слоты (dogenerate.inc:1199-1201), и
/// сторона 3 вполне может стоять в списке второй. Стороны, которых в записи
/// нет, получают [`default_color`]; длина всегда [`MAX_PLAYERS`], чтобы
/// наёмник (сторона 11) забрал свой коричневый 12.
///
/// Короткий (в том числе пустой) `colors` — старая запись: `color_at` сам
/// отдаёт умолчание, поэтому реплеи до `REPLAY_VERSION` 101 поднимаются, как
/// поднимались.
///
/// Это ровно то, что делает оригинал после полной загрузки: перекрашивает
/// каждый объект по `gMap.players[TObj(pobj).pl].color`
/// (`_misc_ApplyKeyColorRecursiveChild`, onloadfull.inc:28) — цвет живёт в
/// описании партии и переживает загрузку.
pub fn colors_from_start(start: &sim::MatchStart) -> Vec<u8> {
    let mut colors = default_colors();
    for (i, &side) in start.slots.iter().enumerate() {
        if let Some(c) = colors.get_mut(side as usize) {
            *c = start.color_at(i);
        }
    }
    colors
}

/// Шаг по кольцу выбора (`eventcustomgame.inc:203-210`):
///
/// ```pascal
/// if (bDirectionForward) then
///    newtestcolor := ((newtestcolor+1) mod (gc_MaxColorCount-1))
/// else
/// begin
///    newtestcolor := newtestcolor-1;
///    if newtestcolor<0 then newtestcolor := gc_MaxColorCount-2;
/// end;
/// ```
///
/// То есть назад заворачивает ТОЛЬКО отрицательный результат: цвет 12
/// (коричневый наёмника) или 13 («чёрный») достаётся из карты или сценария и
/// шагает назад по-обычному, 13 → 12 → 11, а не прыгает сразу в 11. Вперёд —
/// честный `mod 12`, поэтому 12 → 1, а 13 → 2. Считаем в `u16`, чтобы
/// `color + 1` совпадал с оригиналом и на краю диапазона `u8`.
fn step(color: u8, forward: bool) -> u8 {
    if forward {
        ((u16::from(color) + 1) % u16::from(SELECTABLE_COLORS)) as u8
    } else if color == 0 {
        SELECTABLE_COLORS - 1
    } else {
        color - 1
    }
}

/// `CheckDoubleColor` (`eventcustomgame.inc:199-223`): шагнуть по кольцу и
/// продолжать шагать в ту же сторону, пока цвет занят ДРУГИМ существующим
/// игроком.
///
/// `slots[i]` — цвет существующего игрока `i` (None — слота нет). В оригинале
/// это рекурсия без защиты: зациклиться она не может, потому что за 12 цветов
/// конкурируют не больше 11 слотов (§6.3). Мы всё равно ограничиваем обход
/// длиной кольца — падать на крайнем случае нельзя (§9 п. 7).
pub fn next_free_color(slots: &[Option<u8>], me: usize, current: u8, forward: bool) -> u8 {
    let mut color = step(current, forward);
    for _ in 0..SELECTABLE_COLORS {
        let taken = slots
            .iter()
            .enumerate()
            .any(|(i, c)| i != me && *c == Some(color));
        if !taken {
            return color;
        }
        color = step(color, forward);
    }
    color
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ожидаемые значения §4.2 спеки — переписаны из таблицы РУКАМИ, чтобы
    /// тест ловил правку самой таблицы, а не повторял её вычисление.
    const EXPECTED: [[f32; 3]; 13] = [
        [0.7396, 0.0000, 0.0000],
        [0.0706, 0.4000, 0.9035],
        [0.1984, 0.8118, 0.6675],
        [0.5478, 0.2157, 0.8196],
        [1.2000, 0.4235, 0.0000],
        [0.0000, 0.6431, 0.0000],
        [0.6588, 1.0729, 1.2000],
        [1.0000, 0.3137, 0.5490],
        [1.0000, 0.7451, 0.0000],
        [0.0000, 0.5020, 0.5490],
        [0.5490, 0.7451, 0.3137],
        [0.4745, 0.3882, 0.1510],
        [0.4357, 0.2243, 0.0000],
    ];

    /// Палитра моделей = таблица оригинала, допуск — округление спеки (1e-4).
    #[test]
    fn key_color_matches_original_table() {
        for (i, want) in EXPECTED.iter().enumerate() {
            let got = key_color(i as u8);
            for k in 0..3 {
                assert!(
                    (got[k] - want[k]).abs() < 1e-4,
                    "цвет {i}, канал {k}: {} против {}",
                    got[k],
                    want[k]
                );
            }
        }
    }

    /// Значения НЕ клампятся в 1.0: у оранжевого и голубого множитель 1.2
    /// (`player-color.md` §4.1 — koef высветляет, а не нормирует).
    #[test]
    fn key_color_is_not_clamped() {
        assert!((key_color(4)[0] - 1.2).abs() < 1e-6, "оранжевый r = 1.2");
        assert!((key_color(6)[2] - 1.2).abs() < 1e-6, "голубой b = 1.2");
        assert!(key_color(6)[1] > 1.0, "голубой g = 1.0729 > 1");
    }

    /// `else`-ветка таблицы: индексы вне 0..13 — белый × 1.1, и покраска к ним
    /// всё равно не применяется.
    #[test]
    fn out_of_table_is_white_and_not_applied() {
        assert!((key_color(14)[0] - 1.1).abs() < 1e-6);
        assert!(applies(12), "коричневый наёмника красит");
        assert!(!applies(13), "«чёрный» вне gc_MaxColorCount — не красит");
        assert!(!applies(200));
    }

    /// Цвет по умолчанию = индексу стороны, наёмник (11) → последний цвет 12.
    #[test]
    fn default_color_is_side_index_except_mercenary() {
        for side in 0..=10u8 {
            assert_eq!(default_color(side), side);
        }
        assert_eq!(default_color(MERCENARY_SIDE), 12);
        assert_eq!(default_colors().len(), 12);
        assert_eq!(default_colors()[11], 12);
    }

    /// Кольцо выбора в лобби: ЛКМ вперёд перескакивает занятые, ПКМ — назад,
    /// кольцо замыкается по модулю 12 (цвет 12 недостижим).
    #[test]
    fn lobby_ring_skips_taken_colors() {
        // Заняты 0,1,2 (мы — слот 0 с цветом 0): шаг вперёд даёт 3.
        let slots = [Some(0), Some(1), Some(2)];
        assert_eq!(next_free_color(&slots, 0, 0, true), 3);
        // Заняты 11 и 10: шаг назад от 0 даёт 9.
        let slots = [Some(0), Some(11), Some(10)];
        assert_eq!(next_free_color(&slots, 0, 0, false), 9);
        // Кольцо: 11 → 0 вперёд и 0 → 11 назад (модуль 12, не 13).
        let empty: [Option<u8>; 1] = [None];
        assert_eq!(next_free_color(&empty, 0, 11, true), 0);
        assert_eq!(next_free_color(&empty, 0, 0, false), 11);
        // Все 12 цветов заняты чужими — не зацикливаемся (§9 п. 7).
        let full: Vec<Option<u8>> = (0..12u8).map(Some).collect();
        let _ = next_free_color(&full, 100, 0, true);
    }

    /// Цвета ВНЕ кольца (12 коричневый, 13 «чёрный») приходят из карты и
    /// сценария. Оригинал заворачивает назад только отрицательный результат
    /// (`eventcustomgame.inc:208-209`), поэтому 13 → 12, а не 13 → 11; вперёд
    /// работает `mod 12`, поэтому 13 → 2 и 12 → 1.
    #[test]
    fn ring_step_from_colors_outside_the_ring() {
        assert_eq!(step(13, false), 12, "13 назад — обычное вычитание");
        assert_eq!(step(12, false), 11);
        assert_eq!(step(0, false), 11, "и только 0 заворачивается в 11");
        assert_eq!(step(13, true), 2, "(13+1) mod 12");
        assert_eq!(step(12, true), 1);
        // То же через next_free_color: слотов нет, шагаем ровно один раз.
        let empty: [Option<u8>; 1] = [None];
        assert_eq!(next_free_color(&empty, 0, 13, false), 12);
        assert_eq!(next_free_color(&empty, 0, 13, true), 2);
        // Край u8: у оригинала счётчик знаковый и не переполняется —
        // (255+1) mod 12 = 4, а не «0 после переполнения байта».
        assert_eq!(step(u8::MAX, true), 4);
    }

    /// Запись матча везёт цвет (N-C13g, `MatchStart::colors`), и при
    /// ВОСПРОИЗВЕДЕНИИ он обязан вернуться тот же самый — иначе повтор партии
    /// покажет не те мундиры. Кусается на `color := ind`: сторона 0 играет
    /// синим (1), сторона 1 — красным (0).
    #[test]
    fn replayed_match_wears_the_recorded_colors() {
        let start = sim::MatchStart {
            slots: vec![0, 1],
            colors: vec![1, 0],
            ..Default::default()
        };
        let colors = colors_from_start(&start);
        assert_eq!(colors.len(), MAX_PLAYERS as usize);
        assert_eq!(colors[0], 1, "сторона 0 играет синим, а не красным");
        assert_eq!(colors[1], 0);
        assert_eq!(colors[2], 2, "не игравшей стороне — умолчание");
        assert_eq!(colors[11], 12, "наёмник всегда коричневый");
    }

    /// Индекс результата — сторона, а не место в `slots`: запись перечисляет
    /// только играющие слоты, и сторона 3 может стоять в списке второй.
    /// Хвост короче `slots` — старая запись (`#[serde(default)]`), там
    /// `color_at` отдаёт умолчание НОМЕРА СТОРОНЫ, а не номера места.
    #[test]
    fn recorded_colors_are_indexed_by_side() {
        let start = sim::MatchStart {
            slots: vec![0, 3, 11],
            colors: vec![7],
            ..Default::default()
        };
        let colors = colors_from_start(&start);
        assert_eq!(colors[0], 7, "выбранный цвет первого слота");
        assert_eq!(colors[3], 3, "второй слот — сторона 3, умолчание её же");
        assert_eq!(colors[1], 1, "сторона 1 не играла — её цвет не сдвинулся");
        assert_eq!(colors[11], 12);
        // Старая запись (colors пуст) поднимается ровно как раньше.
        let old = sim::MatchStart {
            slots: vec![0, 3],
            ..Default::default()
        };
        assert_eq!(colors_from_start(&old), default_colors());
    }

    /// Цвет из записи доезжает до экрана только через просмотрщик реплеев:
    /// клиент `.replay` не открывает вовсе, дорога одна —
    /// `tools/battle-viewer`. Выпадет звено — повтор снова покрасит по номеру
    /// стороны, и ни один тест выше этого не заметит.
    #[test]
    fn replay_color_road_to_the_viewer_is_wired() {
        // Ищем однострочные куски, поэтому перевод строки рабочей копии
        // (LF или CRLF) на проверку не влияет.
        let viewer = include_str!("../../../../tools/battle-viewer/src/main.rs");
        assert!(
            viewer.contains("playercolor::colors_from_start(start)"),
            "просмотрщик не берёт цвета из записи"
        );
        assert!(
            viewer.contains("playercolor::key_color(color)"),
            "просмотрщик не красит точки палитрой мундиров"
        );
    }
}
