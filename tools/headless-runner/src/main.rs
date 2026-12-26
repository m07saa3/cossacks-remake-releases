//! Headless-прогон симуляции: сценарии ядра → state-hash.
//! Используется CI-гейтами (двойной прогон, кросс-ОС сверка, голдены, бенч).
//!
//! Режимы:
//! - дефолт: battle-прогон `[--ticks N] [--seed S] [--units K]` (юнитов НА
//!   СТОРОНУ); вывод: `ticks=... seed=... units=... alive=A+B hash=%016x`;
//! - `--battle [--per-side N] [--ticks T] [--seed S] [--progress K]` — то же,
//!   но каждые K тиков печатается прогресс (приёмочный режим, битва 2×10000);
//! - `--bench [--per-side N] [--ticks T] [--budget-ms B] [--scenario battle|archer]`
//!   — замер времени тика
//!   СНАРУЖИ ядра (Instant разрешён в раннере, в crates/sim — нет); красный
//!   выход, если avg превысил бюджет (--budget-ms, иначе env BENCH_BUDGET_MS,
//!   иначе 50 мс); `--bench-trace <файл>` кладёт потиковую трассу `tick,ms`,
//!   а в вывод добавляется десятка самых тяжёлых тиков — без номеров тика
//!   хвост распределения не с чем связать;
//! - `--write-golden <dir>` — генерация корпуса золотых реплеев;
//! - `--run-replay <file>` — прогон реплея и сверка hash с expected_hash;
//! - `--match [--set 0..13] [--nations 0,1] [--terrain nowater2]
//!   [--map-size 320] [--ticks T] [--seed S]` — НАСТОЯЩАЯ ПАРТИЯ: стартовые
//!   точки, набор расстановки, нации и ресурсы (`docs/spec/start-layout.md`).
//!   Классы берутся из `extracted/*.ron`, точки — из
//!   `asset-cache/startpoints.ron` (без кэша — замена по кругу, см.
//!   [`match_points`]).

use anyhow::{anyhow, bail, Context};
use sim::replay::Replay;
use sim::scenario;
use sim::snapshot::state_hash;
use sim::world::World;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

#[cfg(test)]
mod march;

enum Mode {
    /// Исторический дефолт: тихий battle-прогон, одна строка вывода.
    Default,
    Battle,
    Bench,
    WriteGolden(PathBuf),
    RunReplay(PathBuf),
    /// Настоящая партия: стартовые точки, набор расстановки, ресурсы, нации.
    Match,
    /// Поведенческий отпечаток корпуса ПО КАЖДОМУ ТИКУ на НЕИЗМЕНЯЕМЫХ полях
    /// (позиция, hp, живость каждого юнита) — приём доказательства «до/после»
    /// голденов (docs/design/m5-perception-weapons.md §6). Формат состояния
    /// (новые поля, res0, ноды) в отпечаток НЕ входит, поэтому его можно
    /// сравнивать между кодом HEAD и деревом с правкой: расходится он только
    /// там, где реально изменилась ТРАЕКТОРИЯ.
    Fingerprint,
}

struct Args {
    mode: Mode,
    ticks: Option<u64>,
    seed: u64,
    /// Юнитов на сторону: --units (дефолтный режим) и --per-side — синонимы.
    per_side: Option<u32>,
    /// Каждые K тиков печатать прогресс (--battle); 0 = не печатать.
    progress: Option<u64>,
    budget_ms: Option<f64>,
    /// Сценарий бенча: `battle` (по умолчанию, рукопашная и мушкеты) или
    /// `archer` — лучники и башня, то есть тысячи СНАРЯДОВ в полёте.
    scenario: String,
    /// `--match`: опция лобби «стартовые юниты» (0..13).
    set: u8,
    /// `--match`: нации слотов (cid), по умолчанию Австрия против Франции.
    nations: Vec<u8>,
    /// `--match`: тип местности для выбора маски стартовых точек.
    terrain: String,
    /// `--match`: сторона карты в тайлах.
    map_size: u32,
    /// `--bench`: куда сложить потиковую трассу `tick,ms` (CSV).
    trace: Option<PathBuf>,
    /// `--bench`: разбивка тика по фазам (`World::step_observed`).
    phases: bool,
    /// `--match`: уровень ботов в слотах (`None` — слоты «людей», никто не
    /// шевелится: стенд меряет карту, а не партию).
    bots: Option<u8>,
}

fn take_num<T: std::str::FromStr>(
    it: &mut impl Iterator<Item = String>,
    name: &str,
) -> anyhow::Result<T> {
    let v = it
        .next()
        .with_context(|| format!("ожидалось значение после {name}"))?;
    v.parse()
        .map_err(|_| anyhow!("ожидалось число после {name}, получено: {v}"))
}

fn take_path(it: &mut impl Iterator<Item = String>, name: &str) -> anyhow::Result<PathBuf> {
    it.next()
        .map(PathBuf::from)
        .with_context(|| format!("ожидался путь после {name}"))
}

fn parse_args() -> anyhow::Result<Args> {
    let mut args = Args {
        mode: Mode::Default,
        ticks: None,
        seed: 42,
        per_side: None,
        progress: None,
        budget_ms: None,
        scenario: "battle".into(),
        set: 0,
        nations: vec![0, 1],
        terrain: "nowater2".into(),
        map_size: 320,
        trace: None,
        phases: false,
        bots: None,
    };
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--match" => args.mode = Mode::Match,
            "--set" => args.set = take_num(&mut it, &a)?,
            "--map-size" => args.map_size = take_num(&mut it, &a)?,
            "--terrain" => {
                args.terrain = it
                    .next()
                    .with_context(|| "ожидался тип местности после --terrain".to_string())?
            }
            "--nations" => {
                let v = it
                    .next()
                    .with_context(|| "ожидался список cid после --nations".to_string())?;
                args.nations = v
                    .split(',')
                    .map(|s| s.trim().parse::<u8>())
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|_| anyhow!("--nations: список cid через запятую, получено: {v}"))?;
            }
            "--battle" => args.mode = Mode::Battle,
            "--fingerprint" => args.mode = Mode::Fingerprint,
            "--bench" => args.mode = Mode::Bench,
            "--write-golden" => args.mode = Mode::WriteGolden(take_path(&mut it, &a)?),
            "--run-replay" => args.mode = Mode::RunReplay(take_path(&mut it, &a)?),
            "--ticks" => args.ticks = Some(take_num(&mut it, &a)?),
            "--seed" => args.seed = take_num(&mut it, &a)?,
            "--units" | "--per-side" => args.per_side = Some(take_num(&mut it, &a)?),
            "--progress" => args.progress = Some(take_num(&mut it, &a)?),
            "--budget-ms" => args.budget_ms = Some(take_num(&mut it, &a)?),
            "--bench-trace" => args.trace = Some(take_path(&mut it, &a)?),
            "--phases" => args.phases = true,
            "--bots" => args.bots = Some(take_num(&mut it, &a)?),
            "--scenario" => {
                args.scenario = it
                    .next()
                    .with_context(|| "ожидалось имя сценария после --scenario".to_string())?
            }
            other => bail!("неизвестный аргумент: {other}"),
        }
    }
    Ok(args)
}

/// Итоговая строка прогона. Формат стабилен: его парсят ci.ps1 (двойной
/// прогон) и кросс-ОС сверка в ci.yml — не менять без правки обоих.
fn print_summary(ticks: u64, seed: u64, units: u32, w: &World) {
    println!(
        "ticks={ticks} seed={seed} units={units} alive={}+{} hash={:016x}",
        w.alive_by_owner(0),
        w.alive_by_owner(1),
        state_hash(w),
    );
}

fn run_battle(args: &Args, progress: u64) -> ExitCode {
    let ticks = args.ticks.unwrap_or(1000);
    let per_side = args.per_side.unwrap_or(500);
    let replay = scenario::battle(per_side, ticks, args.seed);
    let w = replay.run_with(|t, w| {
        let done = t + 1;
        if progress > 0 && done % progress == 0 {
            println!(
                "  tick={done} alive={}+{}",
                w.alive_by_owner(0),
                w.alive_by_owner(1)
            );
        }
    });
    print_summary(ticks, args.seed, per_side, &w);
    ExitCode::SUCCESS
}

/// Бюджет бенча: --budget-ms, иначе env BENCH_BUDGET_MS, иначе 50 мс.
fn bench_budget_ms(cli: Option<f64>) -> anyhow::Result<f64> {
    if let Some(b) = cli {
        return Ok(b);
    }
    match std::env::var("BENCH_BUDGET_MS") {
        Ok(s) => s
            .trim()
            .parse()
            .map_err(|_| anyhow!("BENCH_BUDGET_MS не число: {s}")),
        Err(_) => Ok(50.0),
    }
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

/// Перцентиль по методу ближайшего ранга; `sorted` не пуст и отсортирован.
fn percentile(sorted: &[Duration], p: usize) -> Duration {
    let idx = (p * sorted.len()).div_ceil(100).saturating_sub(1);
    sorted[idx.min(sorted.len() - 1)]
}

fn run_bench(args: &Args) -> anyhow::Result<ExitCode> {
    let per_side = args.per_side.unwrap_or(10_000);
    let ticks = args.ticks.unwrap_or(600);
    let budget = bench_budget_ms(args.budget_ms)?;
    if cfg!(debug_assertions) {
        println!("ВНИМАНИЕ: debug-сборка — замеры нерепрезентативны, гоняйте с --release");
    }
    println!(
        "bench: scenario={} per_side={per_side} ticks={ticks} seed={} build={}",
        args.scenario,
        args.seed,
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        }
    );

    let replay = match args.scenario.as_str() {
        // Лучники и башня: снарядов в полёте порядка per_side/47*20.
        "archer" => scenario::archer_volley_sized(per_side, ticks, args.seed),
        // Настоящая партия: `--per-side` тут не при чём, состав даёт набор
        // расстановки (`--set`), а тиков — `--ticks`.
        "match" => build_match_replay(args)?,
        // Экономика: карта партии, лес в 4000 нод, у каждого добытчика своя
        // цель — стенд для гипотез про поля потока (`perf-plan.md` §5.2).
        "economy" => scenario::economy(per_side, ticks, args.seed),
        // Поздняя партия: 40 000 нод, 40 казарм с очередью найма и армия по
        // сторонам — стенд для производных пересчётов (`perf-plan.md` §2.4).
        "late" => scenario::late(per_side, ticks, args.seed),
        // Тот же поздний стенд, но партия ОБЪЯВЛЕНА: только так виден
        // прогресс-тик игрока — содержание армии, голод и бунт
        // (`perf-plan.md` §5.1 Г4, кирпич N-P8).
        "late-match" => scenario::late_match(per_side, ticks, args.seed),
        // Постройка на ходу: та же экономика, но раз в 100 тиков ставится
        // здание. Каждая постановка меняет проходимость, а значит роняет кэш
        // полей и топологию — стенд для «фриза на команде строить».
        "build" => {
            let mut r = scenario::economy(per_side, ticks, args.seed);
            let mut t = 100u64;
            let mut i = 0i32;
            while t < ticks {
                r.commands.push((
                    t,
                    sim::Command::PlaceBuilding {
                        owner: 0,
                        class: 0,
                        pos: sim::map::Map::tile_center(40 + 8 * i, 60),
                    },
                ));
                t += 100;
                i += 1;
            }
            r
        }
        _ => scenario::battle(per_side, ticks, args.seed),
    };
    // Время меряем между колбэками run_with — снаружи ядра.
    let mut durs: Vec<Duration> = Vec::with_capacity(ticks as usize);
    let mut phases: Vec<(sim::Phase, Duration, u64)> = Vec::new();
    let w = if args.phases {
        // Колбэк фаз ведёт и потиковое время: последняя фаза тика — `stats`.
        let mut last = Instant::now();
        let mut tick_start = last;
        let mut obs = |name: sim::Phase| {
            let now = Instant::now();
            let d = now.duration_since(last);
            match phases.iter_mut().find(|p| p.0 == name) {
                Some(p) => {
                    p.1 += d;
                    p.2 += 1;
                }
                None => phases.push((name, d, 1)),
            }
            if name == "stats" {
                durs.push(now.duration_since(tick_start));
                tick_start = now;
            }
            last = now;
        };
        replay.run_phases(&mut obs, |_, _| {})
    } else {
        let mut last = Instant::now();
        replay.run_with(|_, _| {
            let now = Instant::now();
            durs.push(now.duration_since(last));
            last = now;
        })
    };

    let total: Duration = durs.iter().sum();
    let avg_ms = ms(total) / durs.len().max(1) as f64;
    // Порядок тиков нужен для трассы и десятки тяжёлых, поэтому сортируется
    // копия, а `durs` остаётся по номерам тиков.
    let mut sorted = durs.clone();
    sorted.sort_unstable();
    let (p50, p95, p99, max) = match sorted.last() {
        Some(&max) => (
            percentile(&sorted, 50),
            percentile(&sorted, 95),
            percentile(&sorted, 99),
            max,
        ),
        None => (
            Duration::ZERO,
            Duration::ZERO,
            Duration::ZERO,
            Duration::ZERO,
        ),
    };
    println!(
        "tick ms: avg={avg_ms:.3} p50={:.3} p95={:.3} p99={:.3} max={:.3}",
        ms(p50),
        ms(p95),
        ms(p99),
        ms(max)
    );
    let mut heavy: Vec<(usize, Duration)> = durs.iter().copied().enumerate().collect();
    heavy.sort_by_key(|h| std::cmp::Reverse(h.1));
    let top: Vec<String> = heavy
        .iter()
        .take(10)
        .map(|(t, d)| format!("{t}:{:.1}", ms(*d)))
        .collect();
    println!("тяжёлые тики (tick:ms): {}", top.join(" "));
    if !phases.is_empty() {
        let sum: f64 = phases.iter().map(|p| ms(p.1)).sum();
        phases.sort_by_key(|p| std::cmp::Reverse(p.1));
        println!("фазы тика (доля от {sum:.0} мс суммарно):");
        for (name, d, n) in &phases {
            let total = ms(*d);
            println!(
                "  {name:<16} {:>7.3} мс/тик  {:>5.1}%  (заходов {n})",
                total / durs.len().max(1) as f64,
                total / sum * 100.0
            );
        }
    }
    if let Some(path) = &args.trace {
        let mut csv = String::from(
            "tick,ms
",
        );
        for (t, d) in durs.iter().enumerate() {
            csv.push_str(&format!(
                "{t},{:.3}
",
                ms(*d)
            ));
        }
        std::fs::write(path, csv)
            .with_context(|| format!("не записать трассу {}", path.display()))?;
        println!("трасса: {}", path.display());
    }
    println!(
        "alive={}+{} buildings={} projectiles={} hash={:016x}",
        w.alive_by_owner(0),
        w.alive_by_owner(1),
        w.buildings.iter().filter(|b| b.alive).count(),
        sim::projectile::alive(&w),
        state_hash(&w)
    );
    // Г10 (`perf-plan.md` §5.3): цена state-hash — bincode ВСЕГО мира + xxh3.
    // Клиент считает его раз в 32 тика прямо в потоке кадра, хост — снапшот
    // раз в 256 тиков, поэтому число меряется на том же распухшем мире.
    let t0 = Instant::now();
    let bytes = sim::snapshot::save(&w).expect("снапшот мира");
    let save_ms = ms(t0.elapsed());
    let t1 = Instant::now();
    let h = state_hash(&w);
    let hash_ms = ms(t1.elapsed());
    println!(
        "state-hash: снапшот {} КБ, save {save_ms:.3} мс, save+xxh3 {hash_ms:.3} мс (hash={h:016x})",
        bytes.len() / 1024
    );
    if avg_ms > budget {
        println!("budget: avg {avg_ms:.3} ms > {budget:.3} ms — ПРЕВЫШЕН");
        Ok(ExitCode::FAILURE)
    } else {
        println!("budget: avg {avg_ms:.3} ms <= {budget:.3} ms — OK");
        Ok(ExitCode::SUCCESS)
    }
}

/// Корпус золотых реплеев M1. Перегенерация при намеренной смене поведения
/// ядра — отдельным коммитом (см. docs/design/m1-core.md).
fn golden_corpus() -> [(&'static str, Replay); 7] {
    [
        ("battle_small", scenario::battle(60, 600, 11)),
        ("battle_mixed", scenario::battle(300, 900, 12)),
        ("march_gate", scenario::march(80, 800, 13)),
        ("formation_battle", scenario::formation_battle(2000, 14)),
        ("gathering", scenario::gathering(12, 1500, 15)),
        // Пакет Я2: единственный сценарий корпуса со снарядами в полёте.
        ("archer_volley", scenario::archer_volley(1200, 16)),
        // Кирпич N-K74: единственный сценарий корпуса с водным классом
        // (`media = water`). Пиннит гейт N-K73 «стоп по смене региона не
        // применяется к воде»; сюда же ляжет будущая стрельба корабля.
        ("water_march", scenario::water_march(600, 17)),
    ]
}

fn write_golden(dir: &Path) -> anyhow::Result<ExitCode> {
    std::fs::create_dir_all(dir)
        .with_context(|| format!("не удалось создать каталог {}", dir.display()))?;
    for (name, mut replay) in golden_corpus() {
        let hash = replay.final_hash();
        replay.expected_hash = hash;
        let path = dir.join(format!("{name}.replay"));
        std::fs::write(&path, replay.encode()?)
            .with_context(|| format!("не удалось записать {}", path.display()))?;
        println!("{name}: hash={hash:016x} -> {}", path.display());
    }
    Ok(ExitCode::SUCCESS)
}

fn run_replay(file: &Path) -> anyhow::Result<ExitCode> {
    let bytes =
        std::fs::read(file).with_context(|| format!("не удалось прочитать {}", file.display()))?;
    let replay = Replay::decode(&bytes)?;
    let w = replay.run_with(|_, _| {});
    let actual = state_hash(&w);
    // Наблюдаемые числа печатаются всегда: при намеренной смене поведения
    // ядра именно их сверяют «до/после», а не хэш (docs/design/ya2-damage.md §4).
    let observed = format!(
        "ticks={} alive={}+{} buildings={} nodes={} res0={:?}",
        w.tick,
        w.alive_by_owner(0),
        w.alive_by_owner(1),
        w.buildings_alive(),
        w.nodes_alive(),
        w.resources(0),
    );
    if replay.expected_hash == actual {
        println!("OK: {} hash={actual:016x} {observed}", file.display());
        Ok(ExitCode::SUCCESS)
    } else {
        println!(
            "РАСХОЖДЕНИЕ: {} expected={:016x} actual={actual:016x} {observed}",
            file.display(),
            replay.expected_hash
        );
        Ok(ExitCode::FAILURE)
    }
}

// ---- Настоящая партия (`--match`) -----------------------------------------

/// Классы и справочники партии из `extracted/*.ron` (выгрузка экстрактора,
/// в git не идёт). Без файлов партии не собрать: крестьяне живут только там.
fn match_tables() -> anyhow::Result<(
    Vec<sim::UnitClass>,
    Vec<sim::BuildingClass>,
    Vec<sim::UpgradeDef>,
)> {
    let units = data::SpecDb::load(Path::new("extracted/units.ron"))
        .context("extracted/units.ron — запустите spec-extractor")?;
    let buildings = data::BuildingDb::load(Path::new("extracted/buildings.ron"))
        .context("extracted/buildings.ron — запустите spec-extractor --buildings")?;
    let mut classes = sim::classgen::build(&units);
    let mut buildings = sim::classgen::build_buildings(&buildings);
    sim::classgen::attach_production(&mut buildings, &mut classes);
    let upgrades = sim::classgen::build_upgrades(&buildings, &classes);
    Ok((classes, buildings, upgrades))
}

/// Стартовые точки: из разобранных масок оригинала
/// (`asset-cache/startpoints.ron`, кладёт `spec-extractor --startpoints`),
/// а если кэша нет — ЗАМЕНА для стенда: `n` точек по кругу.
///
/// Замена не претендует на порт: настоящие точки нарисованы художником в
/// `.tga` (docs/spec/start-layout.md §3.2), и без Steam-копии их взять
/// неоткуда. Прогон при этом остаётся детерминированным.
fn match_points(
    args: &Args,
    map: &sim::Map,
    plcount: u8,
) -> (Vec<sim::V2>, sim::map::HeightMask, String) {
    let cache = data::cache_path("startpoints.ron");
    let cache = cache.as_path();
    if let Ok(db) = data::starting::StartPointsDb::load(cache) {
        // Индекс файла в оригинале случаен (floor(RandomExt*count),
        // generatemap.inc:190); здесь его задаёт сид — прогон обязан быть
        // воспроизводимым по одному только сиду.
        let index = (args.seed % 1_000_003) as usize;
        if let Some(m) = db.pick(&args.terrain, plcount, index) {
            let points = m
                .points
                .iter()
                .map(|[px, py]| sim::start::point_to_world(*px, *py, (m.width, m.height), map))
                .collect();
            // Синий канал той же маски — форма карты (`terrain.md` §3.6).
            let water = data::terrainwater::TerrainWaterDb::load(&data::terrainwater::cache_path())
                .ok()
                .and_then(|db| {
                    db.find(&m.root, &m.terrain, &m.file)
                        .and_then(|w| w.blue().ok().map(|b| (w.width, w.height, b)))
                })
                .map(|(w, h, b)| sim::map::HeightMask::new(w, h, b))
                .unwrap_or_default();
            return (
                points,
                water,
                format!("{}/{}/{}", m.root, m.terrain, m.file),
            );
        }
    }
    let n = plcount.max(2) as i32;
    let (w, h) = (map.width() as i32, map.height() as i32);
    let points = (0..n)
        .map(|i| {
            // Углы прямоугольника-«кольца» с отступом в четверть карты.
            let (qx, qy) = (w / 4, h / 4);
            match i % 4 {
                0 => sim::V2::from_int(qx, qy),
                1 => sim::V2::from_int(w - qx, h - qy),
                2 => sim::V2::from_int(w - qx, qy),
                _ => sim::V2::from_int(qx, h - qy),
            }
        })
        .collect();
    (
        points,
        sim::map::HeightMask::default(),
        "замена (кэша масок нет)".to_string(),
    )
}

/// Сборка реплея настоящей партии — общая для `--match` и для бенча
/// `--scenario match`: только здесь есть карта mapgen, ноды, здания и
/// `start_match`, то есть upkeep/victory/ai (`perf-plan.md` §2.2 п. 1-2).
fn build_match_replay(args: &Args) -> anyhow::Result<Replay> {
    let (classes, buildings, upgrades) = match_tables()?;
    let setup = sim::scenario::MatchSetup {
        seed: args.seed,
        ticks: args.ticks.unwrap_or(200),
        map_size: args.map_size,
        slots: args
            .nations
            .iter()
            .enumerate()
            .map(|(i, cid)| sim::scenario::MatchSlot {
                owner: i as u8,
                cid: *cid,
                team: 0,
                // По умолчанию ботов нет — стенд меряет карту. С `--bots N`
                // слотами правит ИИ, и тогда стенд меряет живую партию:
                // экономику, стройку и найм (`perf-plan.md` §2.2 п. 1).
                bot: args.bots,
                // Цвета стенд не выбирает: умолчание (map.script:123).
                color: sim::start::default_color(i as u8),
            })
            .collect(),
        starting_units: args.set,
        resource_start: 2,
        // Стенд ходит по типу местности из `--terrain` (имя папки), а не по
        // тегу лобби, поэтому `terrain_type` тут не читается никем.
        resource_mines: 1,
        terrain_type: 0,
        relief_type: sim::MapOptions::default().relief_type,
        season: sim::start::SEASON_SUMMER,
        dlcs: 0,
        population_limit: 0,
        century18: sim::start::Century18::Default,
        balloon: sim::upgrade::balloon::DEFAULT,
        difficulty: 1,
        famine: false,
        peacetime: 0,
        cannons: 0,
        marketdip: 0,
        capture: 0,
        // Команд у стенда нет (`team: 0` у всех), поэтому опция «Союзники»
        // ничего не меняет; берём умолчание оригинала — «рядом»
        // (map.script:254).
        spawn_allies: sim::start::SPAWN_ALLIES_NEARBY,
    };
    // Отбор записи набора по startid и версии данных — на стороне
    // вызывающего (dogenerate.inc:249-253).
    let set = if args.set == 0 {
        None
    } else {
        let db = data::starting::StartingDb::load(Path::new("extracted/starting.ron"))
            .context("extracted/starting.ron — запустите spec-extractor --starting")?;
        let spec = db
            .select(i64::from(args.set), data::starting::DATA_VERSION)
            .with_context(|| format!("набора startid={} нет в startingsettings.cfg", args.set))?;
        Some(sim::start::StartSet::from_spec(spec))
    };
    let mut map = sim::Map::open(args.map_size, args.map_size);
    let (points, water, source) = match_points(args, &map, setup.slots.len() as u8);
    map.generate_terrain(&water);
    let (fw, fh) = map.water_field_dims();
    let land = (0..map.width() as i32)
        .flat_map(|tx| (0..map.height() as i32).map(move |ty| (tx, ty)))
        .filter(|(tx, ty)| !map.is_blocked(*tx, *ty))
        .count();
    println!(
        "match: seed={} набор={} нации={:?} карта={}x{} точки={} из {source}",
        setup.seed,
        setup.starting_units,
        args.nations,
        args.map_size,
        args.map_size,
        points.len(),
    );
    println!(
        "  вода: полей {} из {} ({:.1} %), проходимых тайлов {land} из {} ({:.1} %)",
        map.water_field_count(),
        fw * fh,
        100.0 * map.water_field_count() as f64 / (fw * fh) as f64,
        map.tiles(),
        100.0 * land as f64 / map.tiles() as f64,
    );
    let mut replay = sim::scenario::match_replay(&setup, classes, buildings, upgrades, set, points);
    replay.map = map;
    let w0 = replay.world();
    for slot in &setup.slots {
        let o = slot.owner;
        println!(
            "  игрок {o} (нация {}): юнитов {} зданий {} ресурсы {:?}",
            slot.cid,
            w0.alive_by_owner(o),
            w0.buildings
                .iter()
                .filter(|b| b.alive && b.owner == o)
                .count(),
            w0.resources(o),
        );
    }
    Ok(replay)
}

fn run_match(args: &Args) -> anyhow::Result<ExitCode> {
    let replay = build_match_replay(args)?;
    let w = replay.run_with(|_, _| {});
    println!(
        "ticks={} alive={} buildings={} hash={:016x}",
        replay.ticks,
        w.alive_count(),
        w.buildings_alive(),
        state_hash(&w),
    );
    Ok(ExitCode::SUCCESS)
}

fn main() -> anyhow::Result<ExitCode> {
    let args = parse_args()?;
    match &args.mode {
        // Дефолт — тихий прогон: формат вывода парсится CI, прогресс не печатаем.
        Mode::Default => Ok(run_battle(&args, 0)),
        Mode::Battle => Ok(run_battle(&args, args.progress.unwrap_or(100))),
        Mode::Bench => run_bench(&args),
        Mode::WriteGolden(dir) => write_golden(dir),
        Mode::RunReplay(file) => run_replay(file),
        Mode::Match => run_match(&args),
        Mode::Fingerprint => Ok(fingerprint_corpus()),
    }
}

/// Прогоняет каждый сценарий корпуса и печатает отпечаток по КАЖДОМУ тику,
/// свёрнутый в один хэш, плюс тик первого расхождения было бы видно при
/// сравнении двух выгрузок построчно. Отпечаток берёт только поля, которые
/// пакет НЕ менял: индекс, живость, позицию (биты Fx) и hp каждого юнита.
fn fingerprint_corpus() -> ExitCode {
    for (name, replay) in golden_corpus() {
        let mut rolling: u64 = 0xcbf2_9ce4_8422_2325; // FNV-1a offset
        let mut last_tick_fp: u64 = 0;
        // Мир после прогона не нужен: весь смысл в свёртке ПО ТИКАМ.
        let _ = replay.run_with(|_tick, world| {
            let fp = tick_fingerprint(world);
            last_tick_fp = fp;
            // Свёртка «по каждому тику»: расхождение на любом тике уводит
            // итоговый хэш.
            rolling ^= fp;
            rolling = rolling.wrapping_mul(0x0000_0100_0000_01b3);
        });
        // last — конечный отпечаток отдельной колонкой: видно, сошлись ли хотя
        // бы конечные позиции, если разошёлся ход.
        println!("{name}: roll={rolling:016x} last={last_tick_fp:016x}");
    }
    ExitCode::SUCCESS
}

/// FNV-1a по неизменяемым полям всех юнитов на одном тике.
fn tick_fingerprint(w: &World) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mix = |v: u64, h: &mut u64| {
        *h ^= v;
        *h = h.wrapping_mul(0x0000_0100_0000_01b3);
    };
    for (i, u) in w.units.iter().enumerate() {
        mix(i as u64, &mut h);
        mix(u.alive as u64, &mut h);
        if !u.alive {
            continue;
        }
        mix(u.pos.x.to_bits() as u64, &mut h);
        mix(u.pos.y.to_bits() as u64, &mut h);
        mix(u.hp as i64 as u64, &mut h);
    }
    h
}
