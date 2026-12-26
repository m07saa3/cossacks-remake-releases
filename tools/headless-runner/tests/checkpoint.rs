//! Проверка продолжения партии без сетевого лечения на двух разных маршрутах.
use sim::scenario::{m1_classes, CLASS_PIKEMAN};
use sim::snapshot::{load, save, state_hash};
use sim::{Command, Map, World, V2};

#[test]
fn two_routes_after_checkpoint() {
    let mut map = Map::open(64, 64);
    for y in 0..64 {
        if !(28..36).contains(&y) {
            map.set_blocked(40, y, true);
        }
    }
    let mut host = World::new(12345, map, m1_classes());
    let orders = [8, 52].map(|y| Command::Move {
        units: vec![host.spawn(0, CLASS_PIKEMAN, Map::tile_center(10, y))],
        goal: Map::tile_center(56, y),
        attack: false,
        dir: V2::ZERO,
    });
    host.step(&orders);
    for _ in 1..256 {
        host.step(&[]);
    }
    compare_checkpoint(host, "move");
}

#[test]
fn gatherers_after_checkpoint() {
    let replay = sim::scenario::economy(32, 512, 12345);
    let mut host = replay.world();
    for tick in 0..256 {
        let commands: Vec<_> = replay
            .commands
            .iter()
            .filter(|(t, _)| *t == tick)
            .map(|(_, cmd)| cmd.clone())
            .collect();
        host.step(&commands);
    }
    compare_checkpoint(host, "economy");
}

fn compare_checkpoint(mut host: World, scenario: &str) {
    let bytes = save(&host).unwrap();
    let start = std::time::Instant::now();
    let mut guest = load(&bytes).unwrap();
    let load_us = start.elapsed().as_micros();
    assert_eq!(state_hash(&host), state_hash(&guest));
    for tick in 257..=512 {
        host.step(&[]);
        let start = std::time::Instant::now();
        guest.step(&[]);
        if tick == 257 {
            println!(
                "checkpoint={scenario} bytes={} load_us={load_us} first_step_us={}",
                bytes.len(),
                start.elapsed().as_micros()
            );
        }
        assert_eq!(state_hash(&host), state_hash(&guest), "tick={tick}");
    }
}
