//! Итог матча: два источника — ядро и (для песочницы) снимок слотов.
//!
//! С пакета Я7 в ядре есть настоящая рамка партии: `gPlayer[i].victorystate`
//! (`sim::Victory`) и `MatchStage`. В ПАРТИИ баннер обязан идти по ней —
//! аннигиляция там считается по правилам оригинала (крестьянин ИЛИ достроенная
//! ратуша при населении меньше 100, `progress.inc:89-123`), а сдача даёт
//! поражение мгновенно, безо всякой гибели армии.
//!
//! Клиентская проверка «у стороны не осталось живых» ([`outcome`]) осталась
//! ради ПЕСОЧНИЦЫ (`MatchStage::Sandbox`): сценарии `battle`/`formation`/
//! `archer` партию не объявляют вовсе, `victorystate` там навсегда `None`, и
//! без этой эвристики бой заканчивался бы молча.

use crate::logic::UnitView;
use sim::Victory;

/// Решённый итог матча.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Win {
        side: u8,
    },
    /// Все участники вымерли одновременно (экзотика, но честный случай).
    Draw,
}

/// Итог по снимку слотов мира.
///
/// Участник — сторона, у которой есть хоть один слот (живой или труп):
/// мёртвые слоты хранят owner, поэтому поздний наблюдатель тоже видит итог.
/// Решение принимается, только когда участников ≥ 2, а живые остались
/// максимум у одной стороны. До первых спавнов (тик 0, Loading) слотов нет
/// вовсе — None, «победы до старта» не существует.
pub fn outcome(units: &[UnitView]) -> Option<Outcome> {
    let mut participants: Vec<u8> = Vec::new();
    let mut alive: Vec<u8> = Vec::new();
    for u in units {
        if !participants.contains(&u.owner) {
            participants.push(u.owner);
        }
        if u.alive && !alive.contains(&u.owner) {
            alive.push(u.owner);
        }
    }
    if participants.len() < 2 {
        return None;
    }
    match alive[..] {
        [] => Some(Outcome::Draw),
        [side] => Some(Outcome::Win { side }),
        _ => None,
    }
}

/// Текст баннера по ИТОГУ ЯДРА (`gPlayer[i].victorystate`, `ShowEndGame`,
/// showendgame.inc:14-31). `None` — итога ещё нет, баннера нет.
///
/// Тексты у нас английские и короткие: родные строки локали
/// (`gui|text.engame.win`) — это целые фразы с подсказками клавиш под
/// растровый шрифт оригинала, а растровых шрифтов у клиента пока нет
/// (долг `client.native-fonts`).
pub fn core_banner(v: Victory) -> Option<&'static str> {
    match v {
        Victory::None => None,
        Victory::Win => Some("VICTORY"),
        Victory::Lose => Some("DEFEAT"),
    }
}

/// Текст баннера: своя сторона победила — VICTORY, вымерла — DEFEAT,
/// наблюдателю (my_side = None) — SIDE N WINS.
pub fn banner(outcome: Outcome, my_side: Option<u8>) -> String {
    match (outcome, my_side) {
        (Outcome::Draw, _) => "DRAW".into(),
        (Outcome::Win { side }, Some(my)) if my == side => "VICTORY".into(),
        (Outcome::Win { .. }, Some(_)) => "DEFEAT".into(),
        (Outcome::Win { side }, None) => format!("SIDE {side} WINS"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sim::UnitId;

    fn uv(index: u32, owner: u8, alive: bool) -> UnitView {
        UnitView {
            naval: Default::default(),
            facing: (0.0, -1.0),
            id: UnitId {
                index,
                generation: 0,
            },
            alive,
            owner,
            class: 0,
            squad: None,
            stand_ground: false,
            search_enemy: true,
            x: 0.0,
            y: 0.0,
            radius: 0.2,
            pick_box: crate::logic::pick::HitBox::UNIT,
            hp_frac: if alive { 1.0 } else { 0.0 },
            ranged: false,
            cooldown: 0,
            strike_seq: 0,
            attack_state: None,
            clip_ticks: 0,
            clip_after_strike: false,
            prev_weapon_tag: None,
            weapon_ready: false,
            hidden: false,
            birth: false,
            stance: sim::Stance::Normal,
            guarding: false,
            direct_attack: false,
            walking: false,
            carry: sim::Carry::NONE,
            weapon_slot: 0,
            work: crate::logic::WorkKind::None,
            work_beat: 0,
            work_face: None,
            idle: false,
        }
    }

    #[test]
    fn no_units_no_outcome() {
        assert_eq!(outcome(&[]), None, "до старта (Loading/тик 0) итога нет");
    }

    #[test]
    fn single_side_alone_is_not_a_win() {
        // Спавны одной стороны уже пришли, второй ещё нет — победы нет.
        let units = [uv(0, 0, true), uv(1, 0, true)];
        assert_eq!(outcome(&units), None);
    }

    #[test]
    fn both_sides_alive_undecided() {
        let units = [uv(0, 0, true), uv(1, 1, true)];
        assert_eq!(outcome(&units), None);
    }

    #[test]
    fn side_extinct_gives_win() {
        let units = [uv(0, 0, true), uv(1, 0, false), uv(2, 1, false)];
        assert_eq!(outcome(&units), Some(Outcome::Win { side: 0 }));
    }

    #[test]
    fn late_observer_sees_win_from_corpses() {
        // Все слоты стороны 0 мертвы, сторона 1 жива: участники видны по
        // трупам — поздно вошедший наблюдатель тоже получает итог.
        let units = [uv(0, 0, false), uv(1, 1, true)];
        assert_eq!(outcome(&units), Some(Outcome::Win { side: 1 }));
    }

    #[test]
    fn mutual_extinction_is_draw() {
        let units = [uv(0, 0, false), uv(1, 1, false)];
        assert_eq!(outcome(&units), Some(Outcome::Draw));
    }

    /// Итог ядра сильнее эвристики: сдавшийся игрок получает DEFEAT, хотя его
    /// армия ещё жива (сдача не убивает мгновенно, спека §7.2).
    #[test]
    fn core_verdict_shows_defeat_while_army_is_alive() {
        let units = [uv(0, 0, true), uv(1, 1, true)];
        assert_eq!(outcome(&units), None, "эвристика молчит: живы обе стороны");
        assert_eq!(core_banner(Victory::Lose), Some("DEFEAT"));
        assert_eq!(core_banner(Victory::Win), Some("VICTORY"));
        assert_eq!(core_banner(Victory::None), None);
    }

    #[test]
    fn banner_texts() {
        let win0 = Outcome::Win { side: 0 };
        assert_eq!(banner(win0, Some(0)), "VICTORY", "своя сторона выжила");
        assert_eq!(banner(win0, Some(1)), "DEFEAT", "своя сторона вымерла");
        assert_eq!(banner(win0, None), "SIDE 0 WINS", "наблюдатель");
        assert_eq!(banner(Outcome::Draw, Some(0)), "DRAW");
        assert_eq!(banner(Outcome::Draw, None), "DRAW");
    }
}
