//! M4-D6. cargo test --release -p server --test host_rate -- --ignored --nocapture --test-threads=1
//! Реальные часы и ритм опроса run_host, без клиентов, диска и транспорта.
//! Оставляем автофронт scenario::battle. Срезы плотности только на границах
//! вызова advance: если догон пропустил точку, не подставляем соседний тик.
use net::{HostConfig, HostSession, MS_PER_TICK};
use sim::{Command, Map, World};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

const SEED: u64 = 12345;

fn density(world: &World) {
    let mut cells = BTreeMap::new();
    let mut alive = [0u32; 2];
    let mut sum_x = [0i64; 2];
    let mut center = 0;
    for u in world.units.iter().filter(|u| u.is_playable()) {
        let cell = Map::tile_of(u.pos);
        *cells.entry(cell).or_insert(0u32) += 1;
        alive[u.owner as usize] += 1;
        sum_x[u.owner as usize] += i64::from(cell.0);
        center += u32::from(cell.1 == world.map.height() as i32 / 2);
    }
    let x = [0, 1].map(|i| sum_x[i] as f64 / f64::from(alive[i].max(1)));
    let peak = cells.iter().max_by_key(|(_, count)| **count);
    println!(
        "t={} alive={alive:?} mean_tile_x={x:.2?} occupied={} peak={peak:?} center_row={center}",
        world.tick,
        cells.len()
    );
}

fn measure(n: u32, solo: Option<bool>) {
    let ticks = if solo.is_some() { 600 } else { 2000 };
    let mut r = sim::scenario::battle(n, ticks, SEED);
    if let Some(attack) = solo {
        r.commands.retain_mut(|(_, c)| match c {
            Command::Spawn { owner, .. } => *owner == 0,
            Command::Move {
                units, attack: a, ..
            } => {
                *a = attack;
                units[0].index == 0
            }
            _ => unreachable!(),
        });
    }
    let mut host = HostSession::new(
        r.world(),
        r.commands,
        HostConfig {
            seed: SEED,
            ..Default::default()
        },
    );
    let mut single = Vec::with_capacity(ticks as usize);
    let mut batches = Vec::new();
    let mut work = Duration::ZERO;
    let period = Duration::from_millis(MS_PER_TICK);
    let start = Instant::now();
    let mut next = start;
    let elapsed = loop {
        let before = host.world().tick;
        let now = Instant::now();
        host.advance((now - start).as_millis() as u64);
        let end = Instant::now();
        let dt = end - now;
        let t = host.world().tick;
        match t - before {
            0 => (),
            1 => single.push((dt, t)),
            count => batches.push((dt, t, count)),
        }
        work += dt;
        if t >= ticks {
            break end - start;
        }
        if t != before && matches!(t, 1 | 600 | 1968) {
            density(host.world());
        }
        next += period;
        let now = Instant::now();
        if next > now {
            std::thread::sleep(next - now);
        } else {
            next = now;
        }
    };
    density(host.world());
    single.sort_unstable();
    let t = host.world().tick;
    let pct = |p: usize| single[(p * single.len()).div_ceil(100) - 1].0;
    // В среднее включён весь advance. У догона видна лишь стоимость
    // пакета, поэтому процентили и превышения считаем по одиночным тикам.
    println!(
        "ticks={t} hash={:016x} shifts={} wall={elapsed:?} avg_work_ms={:.3} \
         single={} p95={:?} p99={:?} max={:?} over_period={} catchup_calls={} max_batch={:?}",
        sim::snapshot::state_hash(host.world()),
        host.schedule_shifts(),
        work.as_secs_f64() * 1000. / t as f64,
        single.len(),
        pct(95),
        pct(99),
        single.last(),
        single.iter().filter(|(d, _)| *d > period).count(),
        batches.len(),
        batches.iter().max()
    );
    assert_eq!(t, ticks);
    assert_eq!(host.schedule_shifts(), 0);
}

#[test]
#[ignore]
fn march() {
    measure(10000, Some(false));
}
#[test]
#[ignore]
fn attack_march() {
    measure(10000, Some(true));
}
#[test]
#[ignore]
fn battle_small() {
    measure(5000, None);
}
#[test]
#[ignore]
fn battle_large() {
    measure(10000, None);
}
