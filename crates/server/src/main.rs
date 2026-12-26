//! net-host — headless-хост M2 (ADR-0009): тонкая CLI-обёртка над
//! [`server::run_host`] (сам цикл — в lib, его же зовёт клиент в host & play).
//!
//! CLI (стиль headless-runner, без clap):
//! `net-host [--port 7777] [--scenario battle|formation|archer|sandbox|match]
//!  [--per-side N] [--set N] [--ticks T] [--seed S] [--auto] [--record DIR]
//!  [--lan] [--nations aus,ukr] [--teams 0,0]`
//!
//! - `--scenario battle` (дефолт) — битва толп 2×N (`--per-side`, дефолт 500);
//!   `formation` — «строй против толпы», состав фиксирован сценарием;
//!   `archer` — «залп»: лучники и башня против пикинёров, то есть СНАРЯДЫ;
//!   `sandbox` — пустая карта редактора; `match` — настоящая партия
//!   (стартовые точки из масок, набор расстановки `--set 0..13`);
//! - `--ticks 0` (дефолт) — матч без лимита, жить до Ctrl+C;
//! - `--auto` — влить ВСЕ скриптованные команды сценария (вкл. атаки Move);
//!   без него Move отфильтрованы (бой запускают игроки), а спавны и
//!   FormSquad сценария остаются — мир строит хост;
//! - запись реплея включена всегда: `--record DIR` (дефолт `matches/`)
//!   задаёт каталог; `DIR/match-<seed>.replay` переписывается атомарно
//!   (tmp + rename) на каждом чекпойнте CHECKPOINT_PERIOD и в конце;
//! - `--lan` — слушать 0.0.0.0 (иначе только 127.0.0.1);
//! - `--saves DIR` — папка сейвов: включает автосохранение партии каждые 450
//!   игровых секунд в `DIR/autosave.save` (расписание и условия оригинала —
//!   `server::saves`). Без флага хост сейвов не пишет вовсе;
//! - `--nations aus,ukr` — слоты партии (sid или cid через запятую, слот i =
//!   owner i); без флага — умолчания одиночной игры (Австрия против Франции).
//!   `--teams 0,0` задаёт команды тех же слотов (0 — «сам за себя»);
//!   `--allies 0|1` — раздача точек командам («как есть» / «рядом»,
//!   `additional.teams`, умолчание 1).
//! - `--map-type N` — «Тип карты» 0..8 (`data::terrainwater::TERRAIN_TYPES`:
//!   0 Суша, 1 Средиземное море, 2 Полуострова, 3 Острова, 4 Континенты,
//!   5 Континент, 6 Побережье, 7 Озера, 8 Реки) либо 9 «Случайно» (разыграет
//!   ядро). Умолчание 0 — карта сухая; число вне диапазона отвергается.
//! - `--mines N` — «Ресурсы» 0 Мало / 1 Средне / 2 Много / 3 Случайно
//!   (число колец шахт); `--map-size N` — сторона карты в тайлах.
//!
//! `RUST_LOG=debug` вскрывает кухню netcode: renetcode пишет отказы
//! рукопожатий именно в log::debug.

use anyhow::{anyhow, bail, Context};
use server::{run_host, HostArgs};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

fn take_val(it: &mut impl Iterator<Item = String>, name: &str) -> anyhow::Result<String> {
    it.next()
        .with_context(|| format!("ожидалось значение после {name}"))
}

fn take_num<T: std::str::FromStr>(
    it: &mut impl Iterator<Item = String>,
    name: &str,
) -> anyhow::Result<T> {
    let v = take_val(it, name)?;
    v.parse()
        .map_err(|_| anyhow!("ожидалось число после {name}, получено: {v}"))
}

/// `aus,ukr` или `0,5` → нации слотов. Слот i получает `owner = i`.
fn parse_nations(list: &str) -> anyhow::Result<Vec<u8>> {
    list.split(',')
        .map(|s| {
            let s = s.trim();
            if let Ok(cid) = s.parse::<u8>() {
                if data::nation::sid_by_cid(cid).is_some() {
                    return Ok(cid);
                }
            }
            data::nation::cid_by_sid(s).ok_or_else(|| anyhow!("неизвестная нация: {s}"))
        })
        .collect()
}

/// `--bots` — уровень ИИ по слотам: `-` или `-1` = человек, `0..4` = бот
/// такого уровня (`gMap.players[i].aidifficulty`, showcustomgame.inc:73-86).
fn parse_bots(s: &str) -> anyhow::Result<Vec<Option<u8>>> {
    s.split(',')
        .map(|s| {
            let s = s.trim();
            if s.is_empty() || s == "-" || s == "-1" {
                return Ok(None);
            }
            let level: u8 = s
                .parse()
                .map_err(|_| anyhow!("уровень бота — 0..4 либо '-', получено: {s}"))?;
            if level > 4 {
                bail!("уровень бота — 0..4, получено: {level}");
            }
            Ok(Some(level))
        })
        .collect()
}

fn parse_args() -> anyhow::Result<HostArgs> {
    let mut args = HostArgs {
        game_speed: server::DEFAULT_MATCH_SPEED,
        ..HostArgs::default()
    };
    let mut nations: Option<Vec<u8>> = None;
    let mut teams: Vec<u8> = Vec::new();
    let mut bots: Vec<Option<u8>> = Vec::new();
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--nations" => nations = Some(parse_nations(&take_val(&mut it, &a)?)?),
            "--teams" => {
                teams = take_val(&mut it, &a)?
                    .split(',')
                    .map(|s| {
                        s.trim()
                            .parse::<u8>()
                            .map_err(|_| anyhow!("команда — число 0..4, получено: {s}"))
                    })
                    .collect::<anyhow::Result<Vec<u8>>>()?
            }
            "--port" => args.port = take_num(&mut it, &a)?,
            "--scenario" => args.scenario = take_val(&mut it, &a)?.parse()?,
            "--per-side" | "--units" => args.per_side = take_num(&mut it, &a)?,
            "--set" => args.set = server::check_set(take_num(&mut it, &a)?)?,
            "--ticks" => args.ticks = take_num(&mut it, &a)?,
            "--seed" => args.seed = take_num(&mut it, &a)?,
            "--auto" => args.auto = true,
            "--record" => args.record = PathBuf::from(take_val(&mut it, &a)?),
            "--lan" => args.lan = true,
            "--saves" => args.saves = Some(PathBuf::from(take_val(&mut it, &a)?)),
            // Опции лобби числами — у выделенного хоста экрана нет. Теги
            // «Случайно» (тип 9, рельеф 5, шахты 3, сезон -1) разыграет ядро.
            "--map-type" => {
                args.lobby.terrain_type = server::check_map_type(take_num(&mut it, &a)?)?
            }
            "--mines" => args.lobby.resource_mines = take_num(&mut it, &a)?,
            "--relief" => args.lobby.relief_type = take_num(&mut it, &a)?,
            "--season" => {
                args.lobby.season = take_val(&mut it, &a)?
                    .parse()
                    .map_err(|_| anyhow!("--season 0|2|3|-1"))?
            }
            "--dlcs" => args.lobby.dlcs = take_num(&mut it, &a)?,
            "--bots" => bots = parse_bots(&take_val(&mut it, &a)?)?,
            "--map-size" => args.lobby.map_size = take_num(&mut it, &a)?,
            // `additional.teams`: 0 «как есть», 1 «рядом» (умолчание —
            // «рядом», map.script:254).
            "--allies" => args.lobby.spawn_allies = take_num(&mut it, &a)?,
            other => bail!("неизвестный аргумент: {other}"),
        }
    }
    if let Some(nations) = nations {
        args.lobby.slots = nations
            .iter()
            .enumerate()
            .map(|(i, cid)| sim::scenario::MatchSlot {
                owner: i as u8,
                cid: *cid,
                team: teams.get(i).copied().unwrap_or(0),
                bot: bots.get(i).copied().flatten(),
                // Цвет у CLI-хоста не выбирается: умолчание оригинала
                // (`mapplayer.color := ind`, map.script:123).
                color: sim::start::default_color(i as u8),
            })
            .collect();
    } else if !bots.is_empty() {
        for (slot, bot) in args.lobby.slots.iter_mut().zip(&bots) {
            slot.bot = *bot;
        }
    }
    Ok(args)
}

fn main() -> anyhow::Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let args = parse_args()?;
    // Стоп-флаг и паузу итога у выделенного хоста никто не взводит: жить до
    // Ctrl+C/лимита (пауза — привилегия host & play, см. `run_host`).
    run_host(
        args,
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
        |_| {},
    )
}
