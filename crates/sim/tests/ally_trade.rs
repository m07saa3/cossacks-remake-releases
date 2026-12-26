//! Передача ресурсов союзнику (`sim.ally-trade`).
//!
//! Спека — `docs/spec/capture-ally-army.md` §3.10-§3.11 (уточняет
//! `match-frame.md` §4.4), разбор — `docs/design/nk12-capture-trade.md`.

use sim::ally_trade::DELAY_TICKS;
use sim::economy::RES_GOLD;
use sim::{Command, Map, World};

/// Мир с двумя союзниками (команда 1) и врагом (команда 2), у которого гейт
/// 15 минут уже пройден. Классов юнитов не нужно — передача работает с казной.
fn world() -> World {
    let mut w = World::new(7, Map::open(64, 64), Vec::new());
    w.set_teams(&[1, 1, 2]);
    // `gMap.players[i].bexists` — иначе игрок в списке получателей не значится
    // (showmenu.inc:92).
    w.start_match(&[0, 1, 2]);
    // `GetGameTime > 15*60` (showmenu.inc:95): перематываем игровое время, а не
    // крутим 18000 пустых тиков.
    w.tick = DELAY_TICKS + 1;
    w
}

fn transfer(from: u8, to: u8, res: u8, amount: i64) -> Command {
    Command::TransferResources {
        from,
        to,
        res,
        amount,
    }
}

/// §8 п. 7: передача 1000 золота при остатке 400 переводит ровно 400
/// (`amount := min(amount, res[from])`, writetraderesources.inc:12-13).
/// В статистику «добыто» перевод не идёт НИ У КОГО — отступление
/// `ally-trade-not-in-restotal` (решение владельца 2026-08-22): оригинал
/// начисляет отправителю, но только в сетевой партии
/// (readtraderesources.inc:33 живёт в чтении пакета), в оффлайне — никому.
#[test]
fn transfer_is_clipped_to_sender_balance() {
    let mut w = world();
    w.set_resources(0, [0, 0, 0, 400, 0, 0]);
    w.set_resources(1, [0, 0, 0, 100, 0, 0]);
    w.step(&[transfer(0, 1, RES_GOLD, 1000)]);
    // Полученное — приход, а приход у оригинала ложится в накопитель `setres`
    // и доезжает до тратимой казны на ближайшем `WriteRes`
    // (`writeres.inc:87-91`, `sim::treasury`): тик спустя, не сразу.
    w.step(&[]);
    assert_eq!(
        w.resources(0)[RES_GOLD as usize],
        0,
        "отправитель отдал всё"
    );
    assert_eq!(
        w.resources(1)[RES_GOLD as usize],
        500,
        "получателю пришло ровно 400 (клип по остатку)"
    );
    assert_eq!(
        w.stat(0).res_total[RES_GOLD as usize],
        0,
        "перевод союзнику — не добыча: отправителю в «добыто» не идёт ничего"
    );
    assert_eq!(
        w.stat(1).res_total[RES_GOLD as usize],
        0,
        "получателю в статистику не идёт ничего"
    );
}

/// Обычная передача в пределах остатка: у отправителя −amount, у получателя
/// +amount, ровно.
#[test]
fn transfer_within_balance_moves_exact_amount() {
    let mut w = world();
    w.set_resources(0, [0, 5000, 0, 0, 0, 0]);
    w.step(&[transfer(0, 1, 1 /* wood */, 1500)]);
    // Полученное — приход, а приход у оригинала ложится в накопитель `setres`
    // и доезжает до тратимой казны на ближайшем `WriteRes`
    // (`writeres.inc:87-91`, `sim::treasury`): тик спустя, не сразу.
    w.step(&[]);
    assert_eq!(w.resources(0)[1], 3500);
    assert_eq!(w.resources(1)[1], 1500);
}

/// Отрицательная сумма перенесена КАК ЕСТЬ: клип `min` её не режет, поэтому она
/// кроет у союзника (§3.10, перенос дословный). Ядро ally-ность ПОЛУЧАТЕЛЯ не
/// проверяет — это делает список панели (showtraderesources.inc:237).
#[test]
fn negative_amount_steals_from_recipient() {
    let mut w = world();
    w.set_resources(0, [0, 0, 0, 100, 0, 0]);
    w.set_resources(1, [0, 0, 0, 100, 0, 0]);
    w.step(&[transfer(0, 1, RES_GOLD, -50)]);
    // Полученное — приход, а приход у оригинала ложится в накопитель `setres`
    // и доезжает до тратимой казны на ближайшем `WriteRes`
    // (`writeres.inc:87-91`, `sim::treasury`): тик спустя, не сразу.
    w.step(&[]);
    // amount = min(-50, 100) = -50: получателю −50, отправителю +50.
    assert_eq!(w.resources(0)[RES_GOLD as usize], 150);
    assert_eq!(w.resources(1)[RES_GOLD as usize], 50);
}

/// Передача самому себе, невалидный слот или нулевая сумма игнорируются целиком.
#[test]
fn self_and_invalid_transfers_are_ignored() {
    let mut w = world();
    w.set_resources(0, [0, 0, 0, 100, 0, 0]);
    // Самому себе (§7 п. 5: у оригинала это теряет ресурс, у нас — запрещено).
    w.step(&[transfer(0, 0, RES_GOLD, 50)]);
    assert_eq!(
        w.resources(0)[RES_GOLD as usize],
        100,
        "себе не переводится"
    );
    // Слот вне диапазона.
    w.step(&[transfer(0, 99, RES_GOLD, 50)]);
    assert_eq!(w.resources(0)[RES_GOLD as usize], 100, "нет такого слота");
    // Нулевая сумма.
    w.step(&[transfer(0, 1, RES_GOLD, 0)]);
    assert_eq!(w.resources(0)[RES_GOLD as usize], 100);
    assert_eq!(w.resources(1)[RES_GOLD as usize], 0);
}

/// Передача с пустой казной ничего не делает (клип до нуля).
#[test]
fn transfer_from_empty_treasury_is_noop() {
    let mut w = world();
    w.set_resources(1, [10, 10, 10, 10, 10, 10]);
    w.step(&[transfer(0, 1, RES_GOLD, 1000)]);
    assert_eq!(w.resources(0), [0; 6]);
    assert_eq!(w.resources(1)[RES_GOLD as usize], 10, "получателю ничего");
}

/// §8 п. 6: **первые 15 минут игрового времени передачи нет** — кнопка мертва
/// (`GetGameTime > 15*60`, showmenu.inc:95), и ядро команду отвергает.
#[test]
fn nothing_moves_during_the_first_fifteen_minutes() {
    let mut w = world();
    w.tick = DELAY_TICKS; // ровно 900 с: у оригинала сравнение СТРОГОЕ
    w.set_resources(0, [0, 0, 0, 1000, 0, 0]);
    assert!(!w.ally_trade_allowed(0), "на 900-й секунде кнопка мертва");
    w.step(&[transfer(0, 1, RES_GOLD, 500)]);
    assert_eq!(
        w.resources(0)[RES_GOLD as usize],
        1000,
        "до срока не уходит ничего"
    );
    assert_eq!(w.resources(1)[RES_GOLD as usize], 0);
    // Тик спустя гейт открыт.
    w.tick = DELAY_TICKS + 1;
    assert!(w.ally_trade_allowed(0));
    w.step(&[transfer(0, 1, RES_GOLD, 500)]);
    // Полученное — приход, а приход у оригинала ложится в накопитель `setres`
    // и доезжает до тратимой казны на ближайшем `WriteRes`
    // (`writeres.inc:87-91`, `sim::treasury`): тик спустя, не сразу.
    w.step(&[]);
    assert_eq!(w.resources(1)[RES_GOLD as usize], 500);
}

/// §8 п. 6: без союзника кнопка неактивна ВСЕГДА (`count > 0`,
/// showmenu.inc:92-95) — «сам за себя» (команда 0) союзником не считается.
#[test]
fn without_an_ally_the_button_is_dead_forever() {
    let mut w = World::new(7, Map::open(64, 64), Vec::new());
    w.set_teams(&[0, 0, 0]); // каждый сам за себя
    w.start_match(&[0, 1, 2]);
    w.tick = DELAY_TICKS * 10;
    w.set_resources(0, [0, 0, 0, 1000, 0, 0]);
    assert!(!w.ally_trade_allowed(0), "союзников нет — передачи нет");
    w.step(&[transfer(0, 1, RES_GOLD, 500)]);
    assert_eq!(w.resources(0)[RES_GOLD as usize], 1000);
    assert_eq!(w.resources(1)[RES_GOLD as usize], 0);
}
