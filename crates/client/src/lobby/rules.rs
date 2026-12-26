//! Правила таблицы игроков: уникальность цвета слота (§7), розыгрыш
//! «Случайно» в нациях и готовность строки.

use super::*;

/// `CheckDoubleColor` (`eventcustomgame.inc:199-223`): вернуть свободный цвет.
/// `adjust` — сдвинуть на шаг перед проверкой, `forward` — направление шага.
/// Рекурсия перескакивает занятые цвета; доступны 0..11 (`mod 12`).
pub fn check_double_color(
    slots: &[Slot],
    test_player: usize,
    color: u8,
    adjust: bool,
    forward: bool,
) -> u8 {
    let ring = playercolor::SELECTABLE_COLORS;
    let mut new = color;
    if adjust {
        new = if forward {
            (new + 1) % ring
        } else if new == 0 {
            ring - 1
        } else {
            new - 1
        };
    }
    for (i, s) in slots.iter().enumerate() {
        if i != test_player && s.exists && s.color == new {
            return check_double_color(slots, test_player, new, true, forward);
        }
    }
    new
}

/// Нормализация цветов при показе экрана (`showcustomgame.inc:419-420`):
/// дубликаты сдвигаются вперёд по кругу, обход по возрастанию слота.
pub fn normalize_colors(slots: &mut [Slot]) {
    for i in 0..slots.len() {
        let c = check_double_color(slots, i, slots[i].color, false, true);
        slots[i].color = c;
    }
}

/// Цвета сторон, с которыми уходит партия, — наш `gMap.players[i].color`.
///
/// Цвет НЕ едет в ядро и не входит в state-hash: это свойство матча, а не
/// симуляции (`player-color.md` §1, §9 п. 6 — записей в `color` внутри игры
/// нет вовсе). Поэтому дорога у него клиентская: строка лобби → [`Slot::color`]
/// → сюда → [`crate::menu::PendingSession`] → `Game::colors`, откуда его берут
/// масть моделей ([`playercolor::key_color`]) и точки миникарты.
///
/// Длина — `gc_MaxPlayerCount = 12` (`dmscript.global:97`). Строк на экране
/// меньше (8 оффлайн, 11 онлайн, `showcustomgame.inc:560`), поэтому хвост
/// держит умолчание `_map_ResetMapPlayer` (`map.script:123, 136-137`): цвет =
/// индекс, наёмник (11) → 12. Берутся ВСЕ показанные строки, а не только
/// занятые: в оригинале `color` есть у слота независимо от `bexists`, и пустой
/// слот всё равно участвует в разгоне конфликтов (§9 п. 9).
pub fn match_colors(lobby: &LobbyState) -> Vec<u8> {
    let mut out = playercolor::default_colors();
    for (i, s) in lobby.slots.iter().take(lobby.rows()).enumerate() {
        if i < out.len() && i != usize::from(playercolor::MERCENARY_SIDE) {
            out[i] = s.color;
        }
    }
    out
}

// ---- разрешение «Случайно» -------------------------------------------------

/// Разыграть «Случайно» в нациях (`initmapgen.inc:89-128`): для каждого
/// существующего слота с `cid >= gc_MaxCountryCount` берётся нация из списка
/// доступных, обход по возрастанию индекса слота, ПОВТОРЫ ДОПУСКАЮТСЯ.
/// Поток ГПСЧ у оригинала — `randkey1`; у нас — сид партии.
pub fn resolve_random_nations(slots: &[Slot], dlcs: u8, seed: u64) -> Vec<Option<u8>> {
    let avail = playable_nations(dlcs);
    let mut rng = sim::rng::Rng::new(seed);
    slots
        .iter()
        .map(|s| {
            if !s.exists || s.cid == SPECTATOR {
                return None;
            }
            if s.cid < RANDOM_CID {
                return Some(s.cid);
            }
            if avail.is_empty() {
                return Some(0);
            }
            Some(avail[rng.range(avail.len() as u64) as usize])
        })
        .collect()
}

// «Случайно» в настройках генератора (тип карты, рельеф, залежи, сезон) лобби
// БОЛЬШЕ НЕ РАЗЫГРЫВАЕТ: сырой тег уезжает хосту, а бросок делает ЯДРО по сиду
// партии — `sim::start::MapOptions::resolve` (задача П23). Так исход попадает
// в снапшот и state-hash, и два узла не могут молча собрать разные карты. Та
// же схема давно действует у стартовых ресурсов
// (`sim::start::resolve_resource_start`, `lobby-fixes` п.1).
//
// Прежняя клиентская `resolve_random_gen` убрана вместе с этим: второй
// розыгрыш тех же опций рядом с ядерным — готовый источник расхождения.

/// `bAllReady` (`showcustomgame.inc:284-295`). **`lobby-fixes` п.3**: оригинал
/// считает готовность по слотам `1..maxplayercount-1`, то есть НЕ смотрит на
/// слот 0 (сам сервер) — мы смотрим на все занятые людьми слоты.
pub fn all_ready(slots: &[Slot], rows: usize) -> bool {
    slots
        .iter()
        .take(rows)
        .filter(|s| s.exists && !s.ai)
        .all(|s| s.ready)
}
