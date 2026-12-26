//! Показательный бой: чистые пикинеры против чистых мушкетёров.
//!
//! Встроенный `scenario::battle` даёт СМЕШАННЫЕ армии (каждый 4-й ряд —
//! мушкетёры), поэтому здесь берётся его расстановка и переписываются классы
//! в командах Spawn: сторона 0 — только пикинеры, сторона 1 — только
//! мушкетёры. Всё остальное (карта, attack-move навстречу, ресурсы) — оттуда.
//!
//! `cargo run --release -p headless-runner --example pike_vs_musket --
//!      [--per-side 1000] [--ticks 3000] [--seed 42] [--out файл.replay]`
//!
//! Записанный `--out` смотрится глазами:
//! `cargo run --release -p battle-viewer -- --replay файл.replay`

use sim::scenario::{self, CLASS_MUSKETEER, CLASS_PIKEMAN};
use sim::{Command, World};

fn alive_of(w: &World, owner: u8) -> usize {
    w.alive_by_owner(owner)
}

fn main() -> anyhow::Result<()> {
    let mut per_side: u32 = 1000;
    let mut ticks: u64 = 3000;
    let mut seed: u64 = 42;
    let mut every: u64 = 100;
    let mut out: Option<std::path::PathBuf> = None;

    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        let mut next = || {
            it.next()
                .ok_or_else(|| anyhow::anyhow!("ожидалось значение после {a}"))
        };
        match a.as_str() {
            "--per-side" | "--units" => per_side = next()?.parse()?,
            "--ticks" => ticks = next()?.parse()?,
            "--seed" => seed = next()?.parse()?,
            "--progress" => every = next()?.parse()?,
            "--out" => out = Some(next()?.into()),
            other => anyhow::bail!("неизвестный аргумент: {other}"),
        }
    }

    // Расстановка и приказы — из встроенного сценария, классы — наши.
    let mut replay = scenario::battle(per_side, ticks, seed);
    for (_, cmd) in replay.commands.iter_mut() {
        if let Command::Spawn { owner, class, .. } = cmd {
            *class = if *owner == 0 {
                CLASS_PIKEMAN
            } else {
                CLASS_MUSKETEER
            };
        }
    }

    println!(
        "бой: {per_side} пикинеров (сторона 0) против {per_side} мушкетёров (сторона 1)\n\
         карта {}x{}, тиков {ticks} ({} с игрового времени), seed {seed}",
        replay.map.width(),
        replay.map.height(),
        ticks / u64::from(sim::TICK_RATE),
    );

    let mut ended: Option<u64> = None;
    let mut last = (per_side as usize, per_side as usize);
    let w = replay.run_with(|t, w| {
        let done = t + 1;
        let (a, b) = (alive_of(w, 0), alive_of(w, 1));
        last = (a, b);
        if every > 0 && done % every == 0 {
            println!("  тик {done:>5}  пикинеры {a:>5}  мушкетёры {b:>5}");
        }
        if ended.is_none() && (a == 0 || b == 0) {
            println!("  тик {done:>5}  бой окончен: пикинеры {a}, мушкетёры {b}");
            ended = Some(done);
        }
    });

    let (a, b) = last;
    println!(
        "\nитог за {} тиков: пикинеры {a} из {per_side}, мушкетёры {b} из {per_side}",
        ended.unwrap_or(ticks)
    );
    println!(
        "победа: {}",
        match a.cmp(&b) {
            std::cmp::Ordering::Greater => "пикинеры",
            std::cmp::Ordering::Less => "мушкетёры",
            std::cmp::Ordering::Equal => "ничья",
        }
    );
    println!("state-hash: {:#018x}", sim::snapshot::state_hash(&w));

    if let Some(path) = out {
        // Реплей для обзорщика: тиков ровно до конца боя (плюс небольшой хвост).
        let tail = ended.map(|t| (t + 100).min(ticks)).unwrap_or(ticks);
        replay.ticks = tail;
        replay.expected_hash = 0;
        std::fs::write(&path, replay.encode()?)?;
        println!("реплей записан: {} ({} тиков)", path.display(), tail);
    }
    Ok(())
}
