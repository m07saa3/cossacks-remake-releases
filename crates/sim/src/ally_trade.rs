//! Передача ресурсов союзнику (`sim.ally-trade`) — `WriteTradeResources`
//! (`units/global.inc/writetraderesources.inc` целиком) плюс гейты панели
//! `ShowTradeResources` (`gui/menu.inc/showmenu.inc:89-109`).
//!
//! Спека — `docs/spec/capture-ally-army.md` §3.9-§3.11, разбор решений —
//! `docs/design/m5-economy-frame.md` §3 и `nk12-capture-trade.md`.
//!
//! # Что это единственная форма передачи
//!
//! Ресурсы — ЕДИНСТВЕННОЕ, что переходит союзнику: полный перебор вызовов
//! `_misc_ChangePlayer` (§3.9) не даёт ни одного игрового пути «отдать юнита
//! или здание». Ни кнопки, ни типа приказа в протоколе (`readorder.inc:49-103`)
//! не существует.
//!
//! # Три гейта оригинала и где они у нас
//!
//! | Гейт | Оригинал | У нас |
//! |---|---|---|
//! | союзник по команде есть (`team = мой`, `team ≠ 0`) | кнопка меню, `showmenu.inc:92-93` | [`allowed`] (и клиенту, и исполнителю) |
//! | прошло 15 минут ИГРОВОГО времени | `GetGameTime > 15*60`, `showmenu.inc:95` | [`DELAY_TICKS`] |
//! | не реплей, не зритель, не кампания, партия не кончена | `showmenu.inc:95`, `:100` | рамка клиента, ядру не видна |
//!
//! **Расхождение, на которое пошли сознательно.** В оригинале первые два гейта
//! стоя́т на КНОПКЕ, а исполнитель `WriteTradeResources` не проверяет ничего:
//! ни союзности, ни времени. У нас они продублированы в ядре, потому что
//! команда приходит по сети от чужого узла: без гейта один клиент мог бы
//! перевести ресурсы на 30-й секунде и разойтись с остальными в поведении
//! панели, а «доверять клиенту» в лочстепе нельзя (ADR-0002). Для честного
//! клиента разницы нет — кнопка и так мертва.
//!
//! Союзность исполнитель НЕ проверяет и здесь: в оригинале список получателей
//! собирает панель (`showtraderesources.inc:237`), а `WriteTradeResources`
//! переводит кому угодно — отсюда и перенесённая буквально отрицательная сумма
//! (см. [`crate::Command::TransferResources`]). Гейт [`allowed`] требует лишь
//! того, что союзник у отправителя ЕСТЬ, ровно как кнопка.

use crate::class::NUM_RESOURCES;
use crate::world::{World, MAX_PLAYERS};

/// `GetGameTime > 15*60` (`showmenu.inc:95`) — 900 игровых секунд, при 20 Гц
/// это 18000 тиков. Строгое «>»: на ровно 18000-м тике кнопка ещё мертва.
pub const DELAY_TICKS: u64 = 900 * crate::TICK_RATE as u64;

/// Можно ли игроку `from` передавать ресурсы прямо сейчас: есть живой союзник
/// и прошло [`DELAY_TICKS`] (`btradeallowed`, `showmenu.inc:89-95`).
///
/// Публичная функция ради клиента: панель обязана гасить кнопку по тому же
/// условию, по которому ядро отвергает команду, иначе игрок жмёт в пустоту.
pub fn allowed(w: &World, from: u8) -> bool {
    w.tick > DELAY_TICKS && has_ally(w, from)
}

/// Есть ли у игрока союзник — `count := число i: id ≠ мой, bexists,
/// team = моя, team ≠ 0` (`showmenu.inc:92-93`).
///
/// «Команда 0» у оригинала значит «сам за себя», и наша раскладка
/// ([`crate::player::setup_teams`]) делает такого игрока врагом всем, поэтому
/// отдельной проверки `team ≠ 0` не нужно: у одиночки не-врагов среди
/// присутствующих нет.
pub fn has_ally(w: &World, from: u8) -> bool {
    (0..MAX_PLAYERS as u8).any(|p| p != from && w.player(p).present() && !w.is_enemy(from, p))
}

/// `WriteTradeResources` (`writetraderesources.inc:11-18`): клип по остатку
/// отправителя, начисление получателю, списание у отправителя.
///
/// Клип `min` режет только положительную сумму больше остатка; отрицательная
/// проходит как есть (кроет у союзника) — перенос дословный, см.
/// [`crate::Command::TransferResources`].
pub(crate) fn transfer(w: &mut World, from: u8, to: u8, res: u8, amount: i64) {
    if from == to
        || from as usize >= MAX_PLAYERS
        || to as usize >= MAX_PLAYERS
        || res as usize >= NUM_RESOURCES
        || amount == 0
    {
        return;
    }
    // Гейты панели (см. док модуля): до 15 минут и без союзника кнопки нет,
    // значит и команды быть не может.
    if !allowed(w, from) {
        return;
    }
    // `amount := min(amount, res[from])` (`:12-13`).
    let have = w.resources(from)[res as usize];
    let amount = amount.min(have);
    if amount == 0 {
        return;
    }
    w.add_resource(to, res, amount);
    w.add_resource(from, res, -amount);
    // Статистику передача НЕ трогает — отступление `ally-trade-not-in-restotal`
    // (решение владельца 2026-08-22, `coverage/improvements.ron`).
    //
    // Оригинал прибавляет `gPlayer[plInd].stat.restotal[resource] += amount`
    // (`readtraderesources.inc:33`) ОТПРАВИТЕЛЮ (`plInd` = `fbyte0`,
    // `writetraderesources.inc:6`, `:24`), а не получателю — поправка к
    // `match-frame.md` §4.4 (`capture-ally-army.md` §3.11 п. 1). Но строка эта
    // живёт в СЕТЕВОМ чтении пакета, и в оффлайне не исполняется вовсе
    // (§3.11 п. 2): один и тот же перевод по-разному ложится в статистику
    // скирмиша и сетевой партии. У нас пути «оффлайн» нет (ADR-0002: одиночная
    // партия идёт через ту же очередь команд), поэтому выбрана третья ветка —
    // не начислять НИКОМУ И НИКОГДА: `restotal` значит «добыто», а перевод
    // между союзниками ничего не добывает.
}

#[cfg(test)]
mod tests {
    use super::*;

    /// §4 строка 12: гейт — ровно 900 игровых секунд.
    #[test]
    fn delay_is_fifteen_minutes_of_game_time() {
        assert_eq!(DELAY_TICKS, 18_000);
        assert_eq!(DELAY_TICKS / u64::from(crate::TICK_RATE), 900);
    }
}
