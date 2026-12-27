//! Опции матча, реально правящие ПРАВИЛА (`game.match-settings`),
//! спека match-frame.md §6. Разбор «ядро / не ядро» — m5-economy-frame.md §6.
//!
//! Ядром читаются только удорожания: `cannons = expensive` (артиллерия ×10) и
//! `marketdip = expensivemercs` (наёмники ×3). Запреты производства требуют
//! `bproduceenabled`, которого в ядре нет (долг).

use sim::class::{UnitClass, NUM_KINDS, NUM_RESOURCES};
use sim::production::{unit_cost, COST_PERCENT_BASE};
use sim::{Map, World};

const CANNON: u16 = 0; // артиллерия (artind >= 0)
const MERC: u16 = 1; // наёмник (bmercenary)
const FOOT: u16 = 2; // обычная пехота (ни то, ни другое)

fn class(sid: &str, price: [i64; NUM_RESOURCES], artind: i8, mercenary: bool) -> UnitClass {
    UnitClass {
        sid: sid.into(),
        maxhp: 100,
        speed: sim::Fx::ONE,
        radius: sim::Fx::ONE / 4,
        protection: [0; NUM_KINDS],
        price,
        weapon: None,
        weapons: Vec::new(),
        search_min: None,
        build_ticks: 0,
        cost_percent: COST_PERCENT_BASE,
        fishing: Default::default(),
        mercenary,
        usage: 0,
        aiforce: 0,
        unit_lock: 0,
        shield: 0,
        material: sim::class::MATERIAL_BODY,
        kmask: 0,
        artind,
        turn_step: sim::Fx::from_num(11125) / 1000,
        move_turn_step: sim::Fx::from_num(11125) / 1000,
        move_step_interval_ms: 25,
        bcapture: false,
        bartprepare: false,
        shot_cost: [0; NUM_RESOURCES],
        bturnoff: false,
        score: 0,
        vision: 0,
        consume: [0; NUM_RESOURCES],
        nohungry: false,
        bpriest: false,
        sm_interval_ms: 100,
        media: sim::class::MEDIA_LAND,
        show_delay: false,
        transport: 0,
        exit_delay_ticks: 0,
        shot_direction: false,
        shot_sectors: 0,
        explradius: sim::fx::Fx::ZERO,
        explmedia: sim::class::EXPLMEDIA_DEFAULT,
        exit_points: Vec::new(),
        custom_aabb: None,
    }
}

fn world() -> World {
    World::new(
        7,
        Map::open(32, 32),
        vec![
            class("cannon", [0, 0, 0, 300, 30, 40], 0, false),
            class("merc", [70, 0, 0, 150, 0, 0], -1, true),
            class("musketeer", [30, 0, 0, 0, 5, 8], -1, false),
        ],
    )
}

/// `cannons = expensive` (2): цена артиллерии × 10
/// (`gc_gameplay_expensivecannonskoef`, player.script:2730). Пехота и наёмник
/// не дорожают.
#[test]
fn expensive_cannons_multiply_artillery_price_by_ten() {
    let mut w = world();
    let base = unit_cost(&w, 0, CANNON);
    w.set_cannons_option(2);
    let dear = unit_cost(&w, 0, CANNON);
    for k in 0..NUM_RESOURCES {
        assert_eq!(dear[k], base[k] * 10, "ресурс {k}: цена орудия ×10");
    }
    // Пехота не тронута.
    assert_eq!(unit_cost(&w, 0, FOOT), [30, 0, 0, 0, 5, 8]);
}

/// `marketdip = expensivemercs` (4): цена наёмника × 3
/// (`gc_gameplay_expensivemercskoef`, player.script:2760). Артиллерия и пехота
/// не дорожают.
#[test]
fn expensive_mercs_multiply_mercenary_price_by_three() {
    let mut w = world();
    let base = unit_cost(&w, 0, MERC);
    w.set_marketdip_option(4);
    let dear = unit_cost(&w, 0, MERC);
    for k in 0..NUM_RESOURCES {
        assert_eq!(dear[k], base[k] * 3, "ресурс {k}: цена наёмника ×3");
    }
    assert_eq!(
        unit_cost(&w, 0, CANNON),
        [0, 0, 0, 300, 30, 40],
        "орудие не тронуто"
    );
}

/// Не-удорожающие ветки (`cannons = 1`, `marketdip = 1/2/3`) цену НЕ меняют:
/// это запреты через `bproduceenabled`, которого в ядре нет (долг §6).
#[test]
fn ban_options_do_not_touch_price() {
    let mut w = world();
    let base = unit_cost(&w, 0, CANNON);
    w.set_cannons_option(1); // «без пушек» — запрет, не цена
    w.set_marketdip_option(2); // «без рынка» — запрет, не цена
    assert_eq!(unit_cost(&w, 0, CANNON), base, "запрет цену не меняет");
    assert_eq!(unit_cost(&w, 0, MERC), [70, 0, 0, 150, 0, 0]);
}

/// Опции едут в реплее и разворачиваются в мир, а значит входят в state-hash.
#[test]
fn options_ride_replay_and_change_state_hash() {
    let mut r = sim::scenario::sandbox(3, 7);
    let hash0 = sim::snapshot::state_hash(&r.world());
    r.cannons = 2;
    r.marketdip = 4;
    let w = r.world();
    assert_eq!(w.cannons_option(), 2);
    assert_eq!(w.marketdip_option(), 4);
    assert_ne!(
        sim::snapshot::state_hash(&w),
        hash0,
        "опции — часть состояния, хэш обязан измениться"
    );
}
