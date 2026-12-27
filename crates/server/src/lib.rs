//! Библиотека хоста (M3): серверный цикл net-host как функция [`run_host`].
//! Её зовут двое: бинарник `net-host` (выделенный отладочный хост, тонкая
//! CLI-обёртка) и клиент `cossacks-remake` в режиме host & play (хост-поток
//! внутри процесса игры, остановка через stop-флаг).
//!
//! Контракт цикла — ADR-0009 (M2): хост — единственный владелец порядка
//! команд и времени; тикает 20 Гц игрового времени, раздаёт поток батчей,
//! лечит клиентов снапшотами и пишет полный реплей матча.

mod atomic_file;
mod background;
pub use background::{replay_writer_main, ReplayWriter};
mod checkpoint;
mod mapgen;
mod resume;
mod room_archive;
pub use net::room;
pub use resume::SoloResume;
use room_archive::archive_room_replay;
/// Файловый слой сохранения партии (`game.save-load`): папка профиля, имена,
/// ротация, список. Ядро отдаёт байты — файлы пишет этот модуль.
pub mod saves;
mod stamps;
mod test_battle;

use anyhow::{anyhow, Context};
use net::{
    ClientMsg, HostConfig, HostMsg, HostSession, Info, PeerId, Transport, TransportEvent,
    UdpServerTransport, CHECKPOINT_PERIOD, MS_PER_TICK, SIDE_OBSERVER,
};
use sim::{scenario, Command};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Сценарий стартового мира (`sim::scenario`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scenario {
    /// Битва толп 2×`per_side` (каждый 4-й ряд — мушкетёры).
    Battle,
    /// «Строй против толпы»: состав фиксирован сценарием, per_side игнорируется.
    Formation,
    /// «Залп» (`sim::scenario::archer_volley`): лучники и башня против
    /// наступающих пикинёров — единственный сценарий корпуса, где работают
    /// СНАРЯДЫ (пакет Я2). Нужен клиенту как стенд записи
    /// `client.projectiles-render`: у battle стреляют мушкетёры, а их пуля —
    /// `immediate`, снаряда в мире не появляется вовсе.
    Archer,
    /// Песочница редактора: пустая карта, юниты расставляет игрок.
    Sandbox,
    /// Настоящая партия (`docs/spec/start-layout.md`): стартовые точки из
    /// масок оригинала, набор расстановки, нации и ресурсы. Слоты и опции
    /// приносит экран «Своя игра» клиента — [`HostArgs::lobby`]; пустой
    /// список слотов означает умолчания одиночной игры
    /// (`scenario::MatchSetup::default`).
    Match,
}

impl Scenario {
    pub fn name(self) -> &'static str {
        match self {
            Scenario::Battle => "battle",
            Scenario::Formation => "formation",
            Scenario::Archer => "archer",
            Scenario::Sandbox => "sandbox",
            Scenario::Match => "match",
        }
    }
}

impl std::str::FromStr for Scenario {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "battle" => Ok(Scenario::Battle),
            "formation" => Ok(Scenario::Formation),
            "archer" => Ok(Scenario::Archer),
            "sandbox" => Ok(Scenario::Sandbox),
            "match" => Ok(Scenario::Match),
            other => Err(anyhow!(
                "--scenario battle|formation|archer|sandbox|match, получено: {other}"
            )),
        }
    }
}

/// Опции лобби «Своей игры» — то, что экран старта партии передаёт хосту
/// поверх сида и набора расстановки (`docs/spec/match-frame.md` §6).
///
/// Это НЕ копия [`scenario::MatchSetup`]: сид, лимит тиков и номер набора
/// живут в [`HostArgs`] (они общие для всех сценариев), а здесь — только то,
/// что имеет смысл у настоящей партии. Умолчания берутся у ядра
/// (`MatchSetup::default`), чтобы числа лобби не разъезжались с симуляцией.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct MatchLobby {
    /// Слоты партии: кто играет, за кого и в чьей команде. Пусто — слоты
    /// умолчания ядра (Австрия против Франции).
    #[serde(skip)] // Храним один раз, в Replay::start.
    pub slots: Vec<scenario::MatchSlot>,
    /// `gen.resourcestart` (0..4; 4 — «Случайно»).
    pub resource_start: u8,
    /// `gen.resourcemines` — «Ресурсы» (0..2; 3 — «Случайно»): число колец шахт.
    pub resource_mines: u8,
    /// `gen.terraintype` — «Тип карты» (0..8; 9 — «Случайно»): папка масок.
    /// Тег едет СЫРЫМ: «Случайно» разыгрывает ядро по сиду партии
    /// ([`sim::start::resolve_terrain_type`]), иначе бросок не попал бы в
    /// снапшот и два узла собрали бы разные карты.
    pub terrain_type: u8,
    /// `gen.relieftype` — «Вид рельефа» (0..4; 5 — «Случайно»), тоже сырой тег.
    pub relief_type: u8,
    /// `gen.season` — 0 «Лето», 2 «Зима», 3 «Пустыня»; отрицательное —
    /// «Случайно» (разыгрывает ядро с оглядкой на [`MatchLobby::dlcs`]).
    pub season: i8,
    /// `gProfile.lastknowndlcs` — какие сезоны вообще доступны в броске.
    pub dlcs: u8,
    /// `additional.century18` (dmscript.global:1068–1070).
    pub century18: sim::start::Century18,
    /// `additional.peacetime` — КОД 0..11 ([`sim::peacetime`]).
    pub peacetime: u8,
    /// `additional.limit` (0..8).
    pub population_limit: u8,
    /// `additional.balloon` (0/1/2).
    pub balloon: u8,
    /// Сложность живого игрока (-1..4).
    pub difficulty: i8,
    /// `gProfile.bFamine`.
    pub famine: bool,
    /// `additional.cannons` (0/1/2).
    pub cannons: u8,
    /// `additional.marketdip` (0..4).
    pub marketdip: u8,
    /// `additional.capture` (dmscript.global:1072–1075).
    pub capture: u8,
    /// `additional.teams` — «Союзники» (0 «как есть», 1 «рядом»,
    /// dmscript.global:1086-1087). Умолчание оригинала — «рядом»
    /// (map.script:254).
    pub spawn_allies: u8,
    /// Размер карты в тайлах (`mapsize`: 0→320, 1→480, 2→640, 3→256).
    pub map_size: u32,
    /// Цвета сторон комнаты (`gMap.players[i].color`) в порядке сторон —
    /// то, что клиент выбрал в лобби. В [`scenario::MatchSetup`] НЕ едет:
    /// симуляция цвета не знает (в state-hash ему делать нечего). Хост
    /// раздаёт таблицу каждому вошедшему в `Welcome`, как оригинал раздаёт
    /// состав комнаты строкой `lanid,cid,team,color,ready`
    /// (`miscext2.script:2346`, читается `:2589`). Пусто — партия мимо
    /// лобби, у всех умолчание `color := ind` (`map.script:123`).
    pub colors: Vec<u8>,
}

impl Default for MatchLobby {
    /// Ровно умолчания одиночной игры ядра — своих чисел лобби не выдумывает.
    fn default() -> Self {
        let d = scenario::MatchSetup::default();
        MatchLobby {
            slots: d.slots.clone(),
            resource_start: d.resource_start,
            resource_mines: d.resource_mines,
            terrain_type: d.terrain_type,
            relief_type: d.relief_type,
            season: d.season,
            dlcs: d.dlcs,
            century18: d.century18,
            peacetime: d.peacetime,
            population_limit: d.population_limit,
            balloon: d.balloon,
            difficulty: d.difficulty,
            famine: d.famine,
            cannons: d.cannons,
            marketdip: d.marketdip,
            capture: d.capture,
            spawn_allies: d.spawn_allies,
            map_size: d.map_size,
            colors: Vec::new(),
        }
    }
}

impl MatchLobby {
    /// Свести опции лобби с параметрами хоста в [`scenario::MatchSetup`].
    /// Пустой список слотов = слоты умолчания ядра.
    pub fn to_setup(&self, seed: u64, ticks: u64, starting_units: u8) -> scenario::MatchSetup {
        let d = scenario::MatchSetup::default();
        scenario::MatchSetup {
            seed,
            ticks,
            starting_units,
            map_size: self.map_size,
            slots: if self.slots.is_empty() {
                d.slots
            } else {
                self.slots.clone()
            },
            resource_start: self.resource_start,
            resource_mines: self.resource_mines,
            terrain_type: self.terrain_type,
            relief_type: self.relief_type,
            season: self.season,
            dlcs: self.dlcs,
            population_limit: self.population_limit,
            century18: self.century18,
            balloon: self.balloon,
            difficulty: self.difficulty,
            famine: self.famine,
            peacetime: self.peacetime,
            cannons: self.cannons,
            marketdip: self.marketdip,
            capture: self.capture,
            spawn_allies: self.spawn_allies,
        }
    }
}

/// Параметры хоста — один в один флаги CLI `net-host`.
#[derive(Clone, Debug)]
pub struct HostArgs {
    pub port: u16,
    pub scenario: Scenario,
    /// Индекс скорости лобби. Меняет только темп часов партии.
    pub game_speed: u8,
    /// Юнитов на сторону (только сценарий battle; formation фиксирован).
    pub per_side: u32,
    /// Набор стартовой расстановки `additional.startingunits`, 0..13 (только
    /// сценарий `match`): 0 — «По умолчанию», 18 крестьян
    /// (`docs/spec/start-layout.md`).
    pub set: u8,
    /// Лимит матча в тиках; 0 — без лимита.
    pub ticks: u64,
    pub seed: u64,
    /// Влить ВСЕ скриптованные команды сценария (вкл. атаки Move). Без него
    /// Move отфильтрованы — бой запускают игроки; спавны и FormSquad остаются.
    pub auto: bool,
    /// Каталог реплеев. Фоновый клиент выбирает свободное имя для партии.
    pub record: PathBuf,
    /// Слушать 0.0.0.0 (иначе только 127.0.0.1).
    pub lan: bool,
    /// Слоты и опции партии (только сценарий `match`; прочие игнорируют).
    pub lobby: MatchLobby,
    /// Папка сейвов профиля (`game.save-load`). `None` — автосейва нет вовсе:
    /// хост ничего не пишет, как сейчас. `Some(dir)` включает автосейв по
    /// расписанию оригинала — 450 игровых секунд в файл `autosave`
    /// (`doprogress.inc:524`, `doautosave.inc:28`). Владелец мира — хост,
    /// поэтому сохраняет именно он ([`crate::saves`]).
    pub saves: Option<PathBuf>,
}

impl Default for HostArgs {
    fn default() -> Self {
        HostArgs {
            port: 7777,
            scenario: Scenario::Battle,
            game_speed: DEFAULT_MATCH_SPEED,
            per_side: 500,
            set: 0,
            ticks: 0,
            seed: 42,
            auto: false,
            record: PathBuf::from("matches"),
            lan: false,
            lobby: MatchLobby::default(),
            saves: None,
        }
    }
}

/// control.script:533-570, docs/spec/pause-speed.md §3.
pub const GAME_SPEED_FACTORS: [u32; 3] = [7, 10, 14];
pub const DEFAULT_MATCH_SPEED: u8 = 2;

impl HostArgs {
    pub fn speed_factor(&self) -> u32 {
        if self.scenario == Scenario::Match {
            GAME_SPEED_FACTORS
                .get(self.game_speed as usize)
                .copied()
                .unwrap_or(GAME_SPEED_FACTORS[DEFAULT_MATCH_SPEED as usize])
        } else {
            10
        }
    }
}

/// Накопление игрового времени в десятых долях наносекунды.
#[derive(Default)]
struct MatchClock {
    scaled_ns: u128,
}

impl MatchClock {
    fn advance(&mut self, active: Duration, factor: u32) -> u64 {
        self.scaled_ns += active.as_nanos() * u128::from(factor);
        (self.scaled_ns / 10_000_000) as u64
    }
}

/// Наибольший номер набора стартовой расстановки: `startingsettings.cfg` даёт
/// 14 наборов, 0..13 (`docs/spec/start-layout.md`, `additional.startingunits`).
pub const MAX_START_SET: u8 = 13;

/// Проверка номера набора расстановки — общая для обеих CLI (`net-host` и
/// клиент в host & play), чтобы опечатка ловилась до подъёма хоста.
pub fn check_set(v: u8) -> anyhow::Result<u8> {
    if v > MAX_START_SET {
        return Err(anyhow!("--set 0..{MAX_START_SET}, получено: {v}"));
    }
    Ok(v)
}

/// Проверка «Типа карты» — общая для обеих CLI, по тому же образцу, что
/// [`check_set`]. Допустимы 0..8 ([`data::terrainwater::TERRAIN_TYPES`], девять
/// папок масок) и 9 = «Случайно» ([`sim::start::TERRAIN_TYPE_RANDOM`], его
/// разыгрывает ядро). Без проверки `parse::<u8>()` пропускал любое число, а
/// `terrain_folder` молча отдавал бы папку типа 0 — партия поднималась бы не
/// на той карте, и узналось бы это только по кадру.
pub fn check_map_type(v: u8) -> anyhow::Result<u8> {
    if v > sim::start::TERRAIN_TYPE_RANDOM {
        return Err(anyhow!(
            "--map-type 0..{} (9 — «Случайно»), получено: {v}",
            sim::start::TERRAIN_TYPE_RANDOM
        ));
    }
    Ok(v)
}

/// Статусы цикла для UI (host & play показывает их в клиенте).
#[derive(Clone, Debug)]
pub enum HostStatus {
    /// Порт открыт, хост готов принимать клиентов.
    Listening { addr: SocketAddr },
    /// Есть хотя бы один принятый участник кроме локального клиента.
    Guests(bool),
    /// Сводка раз в ~10 с: тик головы и число представившихся клиентов.
    Summary { tick: u64, clients: usize },
}

/// Подпись peer'а для лога: имя из Hello, если уже представился.
fn label(names: &BTreeMap<PeerId, String>, peer: PeerId) -> String {
    match names.get(&peer) {
        Some(n) => format!("{n} (peer={peer})"),
        None => format!("peer={peer}"),
    }
}

fn side_name(side: u8) -> String {
    if side == SIDE_OBSERVER {
        "наблюдатель".into()
    } else {
        format!("сторона {side}")
    }
}

/// Классы зданий песочницы: `extracted/buildings.ron` (тот же экстрактор,
/// ключ `--buildings`). Без файла — пустой список: категория «Здания» в
/// редакторе останется недоступной, но песочница поднимется.
fn sandbox_buildings() -> Vec<sim::BuildingClass> {
    match data::BuildingDb::load(Path::new("extracted/buildings.ron")) {
        Ok(db) => {
            let classes = sim::classgen::build_buildings(&db);
            println!(
                "[net-host] sandbox: {} зданий из extracted/buildings.ron",
                classes.len()
            );
            classes
        }
        Err(e) => {
            println!("[net-host] sandbox: buildings.ron не прочитан ({e:#}) — без зданий");
            Vec::new()
        }
    }
}

/// Классы песочницы: полный набор наземных юнитов из `extracted/units.ron`
/// (клиент перед стартом редактора извлекает его из Steam-копии), без файла —
/// m1-четвёрка. Сервер сознательно не ищет игру сам: importer тянет Bevy.
fn sandbox_classes() -> Vec<sim::UnitClass> {
    match data::SpecDb::load(Path::new("extracted/units.ron")) {
        Ok(db) => {
            let classes = sim::classgen::build(&db);
            println!(
                "[net-host] sandbox: {} классов из extracted/units.ron",
                classes.len()
            );
            classes
        }
        Err(e) => {
            println!("[net-host] sandbox: units.ron не прочитан ({e:#}) — m1-классы");
            scenario::m1_classes()
        }
    }
}

/// Стартовые точки И ФОРМА КАРТЫ из разобранных масок оригинала
/// (`asset-cache/startpoints.ron` + `asset-cache/terrainwater.bin`, кладёт
/// `spec-extractor --startpoints`).
///
/// Кэша нет — точки задаются по углам карты, а карта остаётся сухой: без
/// Steam-копии взять настоящие негде, а хост обязан подняться (то же правило,
/// что у классов песочницы).
///
/// Возвращает точки, маску воды и человекочитаемое «откуда взято».
fn match_points(
    map: &sim::Map,
    plcount: u8,
    seed: u64,
    terrain_type: u8,
) -> (Vec<sim::V2>, sim::map::HeightMask, String) {
    let terrain = data::terrainwater::terrain_folder(terrain_type);
    if let Ok(db) = data::starting::StartPointsDb::load(&data::cache_path("startpoints.ron")) {
        // Индекс файла в оригинале случаен (`floor(RandomExt*count)`,
        // generatemap.inc:190); у нас его задаёт сид — партия обязана
        // воспроизводиться по одному сиду.
        if let Some(m) = db.pick(terrain, plcount, (seed % 1_000_003) as usize) {
            let points = m
                .points
                .iter()
                .map(|[px, py]| sim::start::point_to_world(*px, *py, (m.width, m.height), map))
                .collect();
            let water = load_water_mask(m);
            return (
                points,
                water,
                format!("{}/{}/{}", m.root, m.terrain, m.file),
            );
        }
    }
    let (w, h) = (map.width() as i32, map.height() as i32);
    let (qx, qy) = (w / 4, h / 4);
    (
        vec![
            sim::V2::from_int(qx, qy),
            sim::V2::from_int(w - qx, h - qy),
            sim::V2::from_int(w - qx, qy),
            sim::V2::from_int(qx, h - qy),
        ],
        sim::map::HeightMask::default(),
        "замена (кэша масок нет)".into(),
    )
}

/// Синий канал выбранной маски из двоичного кэша. Нет кэша или нет записи —
/// сухая карта и предупреждение: молчать нельзя, «Тип карты» в этом случае
/// не работает вовсе.
fn load_water_mask(m: &data::starting::MaskPoints) -> sim::map::HeightMask {
    let path = data::terrainwater::cache_path();
    let path = path.as_path();
    match data::terrainwater::TerrainWaterDb::load(path)
        .ok()
        .and_then(|db| {
            db.find(&m.root, &m.terrain, &m.file)
                .and_then(|w| w.blue().ok().map(|b| (w.width, w.height, b)))
        }) {
        Some((w, h, blue)) => sim::map::HeightMask::new(w, h, blue),
        None => {
            println!(
                "[net-host] match: водной маски {} нет в {} (запустите \
                 spec-extractor --startpoints) — карта будет сухой",
                m.file,
                path.display()
            );
            sim::map::HeightMask::default()
        }
    }
}

/// Реплей настоящей партии: классы из `extracted/*.ron`, набор расстановки из
/// `extracted/starting.ron`, точки из кэша масок.
fn match_replay(args: &HostArgs) -> sim::Replay {
    let mut classes = sandbox_classes();
    let mut buildings = sandbox_buildings();
    sim::classgen::attach_production(&mut buildings, &mut classes);
    let upgrades = sim::classgen::build_upgrades(&buildings, &classes);
    // Слоты и опции приходят из лобби клиента; пустое лобби = умолчания ядра.
    let setup = args.lobby.to_setup(args.seed, args.ticks, args.set);
    // Отбор записи набора по startid и версии данных — на стороне вызывающего
    // (dogenerate.inc:249-253). Набора нет в кэше — хост обязан подняться, но
    // молчать об этом нельзя: игрок просил не «18 крестьян».
    let set = if setup.starting_units == test_battle::SET {
        Some(test_battle::layout())
    } else if setup.starting_units == 0 {
        None
    } else {
        let picked = data::starting::StartingDb::load(Path::new("extracted/starting.ron"))
            .ok()
            .and_then(|db| {
                db.select(
                    i64::from(setup.starting_units),
                    data::starting::DATA_VERSION,
                )
                .map(sim::start::StartSet::from_spec)
            });
        if picked.is_none() {
            println!(
                "[net-host] match: набор {} не найден в extracted/starting.ron \
                 (запустите spec-extractor --starting) — расстановка по умолчанию",
                setup.starting_units
            );
        }
        picked
    };
    // Опции генератора — УЖЕ разыгранные ядром по сиду («Случайно» в сезоне,
    // типе карты, рельефе и залежах). Тот же результат ляжет в `Replay` и в
    // мир: `MatchSetup::map_options` — единственная точка броска.
    let gen = setup.map_options();
    let mut map = sim::Map::open(setup.map_size, setup.map_size);
    let (points, water, source) =
        match_points(&map, setup.slots.len() as u8, setup.seed, gen.terrain_type);
    // Форма карты: высоты из синего канала маски, вода, берег, непроходимость
    // по уклону и заливка карманов (`Map::generate_terrain`,
    // `docs/spec/terrain.md` §3.3-3.6). Всё это — состояние мира, оно едет в
    // реплее вместе с картой и попадает в state-hash.
    map.generate_terrain(&water);
    // Кольцо 0 и домашние лес с камнем достаются только точкам, занятым
    // игроками, — а какая точка кому досталась, считается тем же сидом, что
    // в мире (`sim::start::assign_points`).
    // Ветка «Союзники: рядом» отдаёт команде точки, до которых одиночная
    // раздача не дотянулась бы, — генератору занятость нужна ТА ЖЕ, что миру
    // (`sim::start::assign_points_with_teams`).
    let lobby_teams: Vec<u8> = setup.slots.iter().map(|s| s.team).collect();
    let owners: Vec<u8> = setup.slots.iter().map(|s| s.owner).collect();
    let assigned = sim::start::assign_points_from_seed_with_teams(
        setup.seed,
        &owners,
        &lobby_teams,
        &points,
        setup.spawn_allies,
    );
    let mut occupied = vec![false; points.len()];
    for i in assigned.into_iter().flatten() {
        occupied[i] = true;
    }
    // Карта партии: детерминированный срез генератора (`sim.mapgen`, §7.3)
    // раскладывает залежи и домашние ресурсы ДАННЫМИ в `Replay::nodes`. Без
    // них экономика партии мертва — дерева, камня и залежей на карте нет вовсе.
    let mines = gen.resource_mines;
    // Штампы лесов и камней: настоящие из `pattern.lib` либо синтетические по
    // замерам разведки (`crates/server/src/stamps.rs`). Молчать о подмене
    // нельзя — карта на такой машине статистически похожа, но не та.
    let (patterns, patterns_source) = stamps::load();
    let objects = mapgen::generate_objects(&mapgen::MapPlan {
        seed: setup.seed,
        map: &map,
        points: &points,
        occupied: &occupied,
        mines_density: mines,
        // Зима — ПРОХОД поверх готовой летней раскладки, как в оригинале
        // (`dogenerate.inc:1971-1983`): её делает сам генератор последним
        // шагом, см. `mapgen::generate_objects`.
        season: gen.season,
        relief_type: gen.relief_type,
        patterns: &patterns,
    });
    let frozen = objects.frozen;
    // Рельеф штампов ложится на карту ПОСЛЕ раскладки, но в порядке
    // постановки: у оригинала это делает сам `StandPattern`
    // (`mapgen::apply_stamps`, `docs/spec/terrain-relief.md` §3.2 п. 6).
    // Коллизия из уклона тут уже не пересчитывается — штамп приносит свою
    // печёную (§3.6), иначе холмы стали бы стенами.
    mapgen::apply_stamps(&mut map, &patterns, &objects.stamps);
    let who: Vec<String> = setup
        .slots
        .iter()
        .map(|s| {
            format!(
                "{}:{}/ком.{}{}",
                s.owner,
                data::nation::sid_by_cid(s.cid).unwrap_or("?"),
                s.team,
                match s.bot {
                    Some(level) => format!("/бот{level}"),
                    None => String::new(),
                }
            )
        })
        .collect();
    println!(
        "[net-host] match: набор={} ресурсы={} 18век={} мир={} слоты=[{}] точек={} из {source}, ресурсных нод={}, декора={}",
        setup.starting_units,
        setup.resource_start,
        setup.century18 as u8,
        setup.peacetime,
        who.join(", "),
        points.len(),
        objects.nodes.len(),
        objects.decor.len()
    );
    if objects.deduped > 0 {
        // Пост-проход оригинала `_misc_FixCollisionInertiaObjectsInOnePoint`
        // (`dogenerate.inc:2070`): узлы, вставшие в одну точку, убраны.
        println!(
            "[net-host] map: узлов в одной точке убрано — {}",
            objects.deduped
        );
    }
    println!("[net-host] match: штампы леса и камня — {patterns_source}");
    let (fw, fh) = map.water_field_dims();
    println!(
        "[net-host] match: тип карты={} ({}), рельеф={}, сезон={}, шахты={mines} ({} колец), \
         вода {} из {} полей 2x2{}",
        gen.terrain_type,
        data::terrainwater::terrain_folder(gen.terrain_type),
        gen.relief_type,
        gen.season,
        sim::start::mine_rounds(mines),
        map.water_field_count(),
        fw * fh,
        if frozen > 0 {
            format!(", зима вырубила лиственных: {frozen}")
        } else {
            String::new()
        },
    );
    // Сырые теги лобби рядом с разыгранными: без этой строки «Случайно» в
    // логе неотличимо от осознанного выбора.
    if (setup.terrain_type, setup.relief_type, setup.resource_mines)
        != (gen.terrain_type, gen.relief_type, gen.resource_mines)
        || setup.season < 0
    {
        println!(
            "[net-host] match: «Случайно» разыграно ядром по сиду {}: тип {} → {}, рельеф {} → {}, \
             сезон {} → {}, шахты {} → {}",
            setup.seed,
            setup.terrain_type,
            gen.terrain_type,
            setup.relief_type,
            gen.relief_type,
            setup.season,
            gen.season,
            setup.resource_mines,
            gen.resource_mines,
        );
    }
    let mut replay = scenario::match_replay(&setup, classes, buildings, upgrades, set, points);
    replay.map = map;
    replay.nodes = objects.nodes;
    // Декор земли (`sim::decor`) — тот же список генератора, но без ресурса:
    // он едет клиентам данными, потому что синтезировать его у себя каждый
    // клиент не может (`ground-decor.md` §5, обоснование — `sim::decor`).
    replay.decor = objects.decor;
    replay
}

/// Серверный цикл: мир сценария → UDP-порт → тики 20 Гц до стоп-флага или
/// лимита `ticks`. `status` дёргается из этого же потока (Listening — сразу
/// после bind, Summary — раз в ~10 с). Выход по стоп-флагу и по лимиту
/// вежливый: реплей дописан, клиентам разосланы disconnect-пакеты.
///
/// `pause` — пауза ОФФЛАЙНОВОГО итога (`SetProgressingPauseMode`,
/// doprogress.inc:555-556): пока флаг взведён, расписание тиков стоит. Это не
/// «не рассылать», а именно остановка часов: база времени сдвигается на
/// длительность паузы, поэтому после снятия хост не догоняет пропущенное
/// пачкой тиков. Взводит его только host & play — клиент в этом же процессе
/// ([`crate::run_host`] в сети такого права никому не даёт, спека §5.1: в
/// онлайне итог партию не останавливает).
pub fn run_host(
    args: HostArgs,
    stop: Arc<AtomicBool>,
    pause: Arc<AtomicBool>,
    status: impl FnMut(HostStatus),
) -> anyhow::Result<()> {
    run_host_with_local(args, stop, pause, None, status)
}

/// Встроенный LAN-хост резервирует сторону 0 ещё до объявления Listening.
pub fn run_host_with_local(
    args: HostArgs,
    stop: Arc<AtomicBool>,
    pause: Arc<AtomicBool>,
    local: Option<net::udp::LocalHostLink>,
    status: impl FnMut(HostStatus),
) -> anyhow::Result<()> {
    run(args, stop, pause, local, None, None, None, status)
}

/// Новая локальная сессия со своим транспортом и полным журналом.
pub fn run_resumed_host(
    resume: SoloResume,
    stop: Arc<AtomicBool>,
    pause: Arc<AtomicBool>,
    status: impl FnMut(HostStatus),
) -> anyhow::Result<()> {
    let (args, history) = resume.into_parts();
    run(
        args,
        stop,
        pause,
        None,
        None,
        Some(ResumeHistory::Solo(Box::new(history))),
        None,
        status,
    )
}

/// Локальный клиент может менять темп только своей Solo-партии.
pub fn run_solo_host(
    args: HostArgs,
    resume: Option<SoloResume>,
    stop: Arc<AtomicBool>,
    pause: Arc<AtomicBool>,
    speed: Arc<AtomicU8>,
    local: Option<net::udp::LocalHostLink>,
    status: impl FnMut(HostStatus),
) -> anyhow::Result<()> {
    anyhow::ensure!(resume::is_solo(&args), "ожидалась Solo-партия");
    let history = resume.map(|r| ResumeHistory::Solo(Box::new(r.into_parts().1)));
    run(args, stop, pause, local, None, history, Some(speed), status)
}

/// Перенос LAN: мир и абсолютный лимит уже проверены потоком клиента.
/// Порт и пути записи берутся с ПК преемника.
pub fn run_migrated_host(
    mut args: HostArgs,
    recovery: net::MigrationRecovery,
    stop: Arc<AtomicBool>,
    pause: Arc<AtomicBool>,
    local: net::udp::LocalHostLink,
    status: impl FnMut(HostStatus),
) -> anyhow::Result<()> {
    args.lan = true;
    args.seed = recovery.seed();
    args.ticks = recovery.ticks();
    run(
        args,
        stop,
        pause,
        Some(local),
        None,
        Some(ResumeHistory::Migration(Box::new(recovery))),
        None,
        status,
    )
}

/// Передать состав комнаты и существующие соединения из лобби в матч.
pub fn run_room_host(
    args: HostArgs,
    stop: Arc<AtomicBool>,
    pause: Arc<AtomicBool>,
    local: net::udp::LocalHostLink,
    room: room::RoomStart,
    status: impl FnMut(HostStatus),
) -> anyhow::Result<()> {
    anyhow::ensure!(
        args.lan && args.scenario == Scenario::Match,
        "ожидался LAN-матч"
    );
    anyhow::ensure!(!args.lobby.slots.is_empty(), "в комнате нет играющих");
    let mut slots = args.lobby.slots.iter();
    for (index, row) in room.state().slots.iter().enumerate() {
        if !row.playing() {
            continue;
        }
        let slot = slots.next().context("неполный состав матча")?;
        anyhow::ensure!(
            slot.owner as usize == index
                && slot.team == row.team
                && slot.color == row.color
                && args.lobby.colors.get(index) == Some(&row.color)
                && row.accepts_cid(slot.cid)
                && slot.bot == row.ai.then_some(row.ai_difficulty),
            "изменился слот {index} при старте"
        );
    }
    anyhow::ensure!(slots.next().is_none(), "в матче лишние слоты");
    run(
        args,
        stop,
        pause,
        Some(local),
        Some(room),
        None,
        None,
        status,
    )
}

fn record_dir<'a>(default: &'a Path, local: bool, requested: Option<&'a Path>) -> &'a Path {
    requested
        .filter(|p| local && p.is_absolute())
        .unwrap_or(default)
}

/// Путь записи хоста, в том числе у локальных стендов с CR_RECORD_DIR.
pub fn record_path(args: &HostArgs) -> PathBuf {
    let requested = std::env::var_os("CR_RECORD_DIR").map(PathBuf::from);
    record_dir(
        &args.record,
        std::env::var("CR_LOOPBACK_ONLY").as_deref() == Ok("1"),
        requested.as_deref(),
    )
    .join(format!("match-{}.replay", args.seed))
}

fn fresh_host(args: &HostArgs) -> (HostSession, usize, usize) {
    let replay = match args.scenario {
        Scenario::Battle => scenario::battle(args.per_side, args.ticks, args.seed),
        Scenario::Formation => scenario::formation_battle(args.ticks, args.seed),
        Scenario::Archer => scenario::archer_volley_sized(args.per_side, args.ticks, args.seed),
        Scenario::Sandbox => {
            let mut classes = sandbox_classes();
            let mut buildings = sandbox_buildings();
            // Таблица найма, требования доступности и `unitlock` живут в
            // скриптах нации, а не в спеке здания (country.script:2911-3129) —
            // доставляем их из справочника наций.
            sim::classgen::attach_production(&mut buildings, &mut classes);
            // Дерево апгрейдов живёт там же (country.script:3434-3897) и едет
            // в реплее рядом с классами: без него шахты не качаются, а
            // требование `<csid>cen.1` у казармы XVIII века невыполнимо.
            let upgrades = sim::classgen::build_upgrades(&buildings, &classes);
            let mut r = scenario::sandbox_with(classes, buildings, args.ticks, args.seed);
            r.upgrades = upgrades;
            r.upgrade_effects = sim::classgen::build_upgrade_effects();
            // Песочница редактора НЕ объявляет партию — но теперь это ЯВНО в
            // самом реплее: `sandbox_with` ставит `MatchStart::sandbox = true`,
            // и `start::deploy` применяет опции лобби («18 век»), не зовя
            // `World::start_match`. Мир остаётся [`sim::MatchStage::Sandbox`],
            // рамка Я7 не сносит расставленное игроком. Прежний костыль хоста
            // (`r.start = None`, из-за которого терялась опция «18 век») убран:
            // починка встала на правильное место — в ядро (журнал 2026-08-09,
            // §9.2; docs/design/m5-map-mode.md).
            r
        }
        Scenario::Match => match_replay(args),
    };
    let world = replay.world();
    let total = replay.commands.len();
    // Расстановка партии не воспроизводится командами (её юниты родились до
    // первого тика), поэтому хост несёт её в конфиге и возвращает в реплей.
    let start = replay.start.clone();
    // Без --auto бой запускают игроки: скриптованные атаки (Move) выбрасываем,
    // спавны и построения сценария остаются.
    let scripted: Vec<(u64, Command)> = if args.auto {
        replay.commands
    } else {
        replay
            .commands
            .into_iter()
            .filter(|(_, c)| !matches!(c, Command::Move { .. }))
            .collect()
    };

    let count = scripted.len();
    let host = HostSession::new_with_start_map(
        world,
        scripted,
        HostConfig {
            seed: args.seed,
            // Песочница редактора: игроки расставляют юнитов сами.
            allow_spawn: args.scenario == Scenario::Sandbox,
            start,
            // Цвета комнаты уезжают вошедшему в Welcome: иначе зашедший по
            // адресу красил бы все стороны по индексу.
            colors: args.lobby.colors.clone(),
        },
        replay.map,
    );
    (host, count, total)
}

/// После Listening меню уже не читает ошибки потока хоста. Вместо Welcome
/// и снимка отдаём терминальный Refuse. До выхода из игры обслуживаем
/// повторы надёжного канала и новое соединение при обрыве первого.
fn refuse_solo_archive(
    transport: &mut UdpServerTransport,
    peer: PeerId,
    stop: &AtomicBool,
    err: &std::io::Error,
) -> anyhow::Result<()> {
    let refusal = HostMsg::Refuse {
        reason: format!("Не удалось сохранить архив повтора: {err}"),
    }
    .encode()?;
    transport.send(peer, refusal.clone());
    while !stop.load(Ordering::Relaxed) {
        transport.flush();
        std::thread::sleep(Duration::from_millis(MS_PER_TICK));
        for event in transport.poll() {
            if let TransportEvent::Connected(peer) = event {
                transport.send(peer, refusal.clone());
            }
        }
    }
    Ok(())
}

enum ResumeHistory {
    Solo(Box<sim::Replay>),
    Migration(Box<net::MigrationRecovery>),
}

enum Recording {
    Sync(checkpoint::Writer),
    Background(background::Recording),
}

impl Recording {
    fn submit(&self, checkpoint: net::host::ReplayCheckpoint) {
        match self {
            Self::Sync(writer) => writer.submit(checkpoint),
            Self::Background(writer) => writer.submit(checkpoint),
        }
    }

    fn finish(self, host: HostSession) -> anyhow::Result<()> {
        match self {
            Self::Sync(writer) => writer.finish(&host),
            Self::Background(writer) => writer.finish(host),
        }
    }
}

#[allow(clippy::too_many_arguments)] // Транспорт, история и управление часами независимы.
fn run(
    mut args: HostArgs,
    stop: Arc<AtomicBool>,
    pause: Arc<AtomicBool>,
    local: Option<net::udp::LocalHostLink>,
    room: Option<room::RoomStart>,
    history: Option<ResumeHistory>,
    speed: Option<Arc<AtomicU8>>,
    mut status: impl FnMut(HostStatus),
) -> anyhow::Result<()> {
    let background = background::current();
    // Listening ещё можно отменить из меню. До выдачи стороны 0
    // обслуживаем сеть, не начиная матч и не трогая файлы.
    let mut waiting_for_solo = matches!(&history, Some(ResumeHistory::Solo(_)));
    let migrated_rate = match &history {
        Some(ResumeHistory::Migration(recovery)) => Some(recovery.tick_rate()),
        _ => None,
    };
    let mut reserve = None;
    let (mut host, count, total) = match history {
        Some(ResumeHistory::Solo(history)) => {
            let host = HostSession::resume_solo(*history, args.lobby.colors.clone(), || {
                stop.load(Ordering::Relaxed)
            })
            .map_err(anyhow::Error::msg)?;
            (host, 0, 0)
        }
        Some(ResumeHistory::Migration(mut recovery)) => {
            reserve = recovery.take_transport();
            ((*recovery).into_host(), 0, 0)
        }
        None => fresh_host(&args),
    };
    let record_path = record_path(&args);
    let dir = record_path.parent().expect("путь содержит имя файла");
    std::fs::create_dir_all(dir)
        .with_context(|| format!("не удалось создать {}", dir.display()))?;
    let solo = migrated_rate.is_none() && room.is_none() && resume::is_solo(&args);
    if migrated_rate.is_none() && args.lan && !solo && args.scenario != Scenario::Sandbox {
        host.enable_lan_migration(sim::TICK_RATE * args.speed_factor() / 10, args.ticks);
    }
    // Локальный сокет нужен и офлайн. Только LAN резервирует сторону 0.
    if args.lan && local.is_some() {
        host = host.with_local_host();
    }
    let mut transport = match (room, reserve) {
        (_, Some(transport)) => {
            if background.is_none() {
                archive_room_replay(&record_path, args.seed)
                    .with_context(|| format!("архивация {}", record_path.display()))?;
            }
            transport
        }
        (Some(room), None) => {
            if background.is_none() {
                archive_room_replay(&record_path, args.seed)
                    .with_context(|| format!("архивация {}", record_path.display()))?;
            }
            room.attach(&mut host)?
        }
        (None, None) => {
            let transport = UdpServerTransport::bind(args.port, args.lan)
                .or_else(|err| {
                    if migrated_rate.is_some()
                        && args.port != 0
                        && err.kind() == std::io::ErrorKind::AddrInUse
                    {
                        UdpServerTransport::bind(0, args.lan)
                    } else {
                        Err(err)
                    }
                })
                .with_context(|| format!("не удалось открыть UDP-порт {}", args.port))?;
            if migrated_rate.is_some() && background.is_none() {
                archive_room_replay(&record_path, args.seed)
                    .with_context(|| format!("архивация {}", record_path.display()))?;
            }
            transport.identify_match(&mut host);
            transport
        }
    };
    if let Some(link) = local.as_ref() {
        transport.authorize_local(link);
    }
    let writer = match background {
        Some(writer) => Recording::Background(writer.record(record_path.clone())),
        None => Recording::Sync(checkpoint::Writer::start(record_path.clone())?),
    };
    status(HostStatus::Listening {
        addr: transport.local_addr(),
    });
    let mut guests = transport.connected_guests(&host).next().is_some();
    status(HostStatus::Guests(guests));

    let mut factor =
        migrated_rate.map_or_else(|| args.speed_factor(), |rate| rate * 10 / sim::TICK_RATE);
    let mut tick_rate = sim::TICK_RATE * factor / 10;
    println!(
        "[net-host] {} на {}:{} | seed={} | {} тиков/с | скриптованных команд {}/{} (auto={}) | лимит {} | реплей → {}",
        args.scenario.name(),
        transport.local_addr().ip(),
        transport.local_addr().port(),
        args.seed,
        tick_rate,
        count,
        total,
        args.auto,
        if args.ticks == 0 {
            "нет".to_string()
        } else {
            format!("{} тиков", args.ticks)
        },
        record_path.display(),
    );

    // Автосейв (`game.save-load`): папка задана — пишем `autosave` каждые 450
    // игровых секунд. `last_autosave` держит записанное окно, чтобы пачка
    // догоняющих тиков не породила два сейва подряд.
    let save_dir = args.saves.as_ref().map(saves::SaveDir::new);
    let mut last_autosave = host.world().tick;

    let mut names: BTreeMap<PeerId, String> = BTreeMap::new();
    let start = Instant::now();
    let mut next = Instant::now();
    let mut last_summary = Instant::now();
    let mut attempted_cp = 0u64; // одна попытка на границу, в том числе на паузе
    let mut shifts_seen = 0u64;
    let mut clock = MatchClock::default();
    let mut last_frame = Instant::now();

    loop {
        // 0) Стоп-флаг (host & play: Disconnect в меню клиента).
        if stop.load(Ordering::Relaxed) {
            if local
                .as_ref()
                .is_some_and(net::udp::LocalHostLink::migration_suppressed)
                || !host.transfer_on_exit(&mut transport)
            {
                host.finish_handoff();
                transport.close_match(&mut host);
            } else if let (Some(link), Some(entry)) = (&local, host.take_match_return()) {
                link.retain_match_return(entry);
            }
            if waiting_for_solo {
                break;
            }
            writer.finish(host)?;
            break;
        }

        // 1) Сеть → сессия хоста.
        for ev in transport.poll() {
            match ev {
                TransportEvent::Connected(p) => {
                    println!("[net-host] + подключение peer={p}");
                    if let Some(link) = &local {
                        link.on_connect(&mut host, &transport, p);
                    } else {
                        host.on_connect(p);
                    }
                }
                TransportEvent::Disconnected(p) => {
                    println!("[net-host] - обрыв {}", label(&names, p));
                    names.remove(&p);
                    host.on_disconnect(p);
                }
                TransportEvent::Message(p, ref bytes)
                    if room::answer_probe(&mut transport, p, bytes) => {}
                TransportEvent::Message(p, bytes) => match ClientMsg::decode(&bytes) {
                    Ok(msg) => {
                        if let ClientMsg::Hello {
                            name, side_hint, ..
                        } = &msg
                        {
                            println!(
                                "[net-host] peer={p} представился: {name:?} side_hint={side_hint:?}"
                            );
                            names.insert(p, name.clone());
                        }
                        host.on_msg(p, msg);
                    }
                    Err(e) => println!("[net-host] peer={p}: битое сообщение отброшено: {e}"),
                },
            }
        }

        // 2) Тики по расписанию (пауза итога останавливает часы, а не рассылку).
        let now = Instant::now();
        let active =
            if (migrated_rate.is_none() && pause.load(Ordering::Relaxed)) || waiting_for_solo {
                Duration::ZERO
            } else {
                now.saturating_duration_since(last_frame)
            };
        last_frame = now;
        let elapsed = now.duration_since(start);
        // Интервал до этой итерации принадлежит прежнему темпу.
        let game_ms = clock.advance(active, factor);
        if !waiting_for_solo {
            host.advance_with_network_time(game_ms, elapsed.as_millis() as u64);
        }
        if let Some(speed) = &speed {
            // Сейв и расписание берут один и тот же темп этой итерации.
            args.game_speed = speed.load(Ordering::Relaxed).min(2);
            factor = args.speed_factor();
            tick_rate = sim::TICK_RATE * factor / 10;
        }
        if host.schedule_shifts() > shifts_seen {
            shifts_seen = host.schedule_shifts();
            println!(
                "[net-host] дрейф больше CATCHUP_MAX: расписание сдвинуто (всего {shifts_seen})"
            );
        }

        host.poll_handoff(&transport);
        // 3) Рассылка (плюс лог значимых сообщений).
        for (peer, mut msg) in host.drain_udp(&transport) {
            if let HostMsg::Welcome {
                tick_rate: rate, ..
            } = &mut msg
            {
                *rate = tick_rate;
            }
            match &msg {
                HostMsg::Welcome { side, .. } => {
                    if waiting_for_solo && *side == 0 {
                        if matches!(writer, Recording::Sync(_)) {
                            if let Err(err) = archive_room_replay(&record_path, args.seed) {
                                refuse_solo_archive(&mut transport, peer, &stop, &err)?;
                                return Err(err).with_context(|| {
                                    format!("архивация {}", record_path.display())
                                });
                            }
                        }
                        waiting_for_solo = false;
                    }
                    println!("[net-host] {} → {}", label(&names, peer), side_name(*side));
                }
                HostMsg::Refuse { reason } => {
                    println!("[net-host] {} отвергнут: {reason}", label(&names, peer));
                }
                HostMsg::Info(Info::Desync { tick }) => println!(
                    "[net-host] ДЕСИНК у {} на тике {tick} — лечу снапшотом",
                    label(&names, peer)
                ),
                _ => {}
            }
            match msg.encode() {
                Ok(bytes) => transport.send(peer, bytes),
                Err(e) => println!("[net-host] кодек исходящего: {e}"),
            }
        }
        transport.flush();
        let present = transport.connected_guests(&host).next().is_some();
        if present != guests {
            guests = present;
            status(HostStatus::Guests(guests));
        }
        if waiting_for_solo {
            std::thread::sleep(Duration::from_millis(MS_PER_TICK));
            next = Instant::now();
            continue;
        }

        // 4) Реплей матча — на каждом свежем чекпойнте.
        let head = host.world().tick;
        let cp = head - head % CHECKPOINT_PERIOD;
        if cp > attempted_cp {
            attempted_cp = cp;
            writer.submit(host.replay_checkpoint());
        }

        // 4б) Автосейв по расписанию оригинала (`doprogress.inc:524-537`):
        //     партия идёт, не пауза, не сеть с двумя и более клиентами.
        //     Ошибка записи не роняет партию — она попадает в лог, как у
        //     оригинала попадала бы в ErrorLog.
        if let Some(dir) = &save_dir {
            let gate = saves::AutosaveGate {
                enabled: true,
                match_running: host.world().stage() == sim::MatchStage::Running,
                replay: false,
                paused: pause.load(Ordering::Relaxed),
                speed_factor: factor,
                // `_net_IsOffline or LanGetClientsCount<=1` (onshortcut.inc:849).
                offline: names.len() <= 1,
            };
            if let Some(window) = gate.due_window(head, last_autosave) {
                last_autosave = window;
                let result = if solo {
                    dir.save_solo(saves::AUTOSAVE_NAME, &args, &host)
                } else {
                    dir.save_world(saves::AUTOSAVE_NAME, host.world(), &[])
                };
                match result {
                    Ok(path) => println!(
                        "[net-host] автосейв tick={window} ({} игровых секунд) → {}",
                        window / sim::TICK_RATE as u64,
                        path.display()
                    ),
                    Err(e) => println!("[net-host] автосейв не записан: {e:#}"),
                }
            }
        }

        // 5) Сводка раз в ~10 с.
        if last_summary.elapsed() >= Duration::from_secs(10) {
            last_summary = Instant::now();
            let who: Vec<String> = names
                .iter()
                .map(|(p, n)| format!("{n} rtt={:.0}мс", transport.rtt_ms(*p)))
                .collect();
            println!(
                "[net-host] tick={head} клиентов={} [{}] сдвигов расписания={}",
                names.len(),
                who.join(", "),
                host.schedule_shifts(),
            );
            status(HostStatus::Summary {
                tick: head,
                clients: names.len(),
            });
        }

        // 6) Лимит матча.
        if args.ticks > 0 && head >= args.ticks {
            host.finish_handoff();
            transport.close_match(&mut host);
            writer.finish(host)?;
            println!("[net-host] лимит {} тиков достигнут", args.ticks);
            break;
        }

        // 7) Сон до следующего тика (без busy-wait). Если отстали — долг не
        //    копим: advance сам догонит или сдвинет расписание.
        next += Duration::from_secs(1) / tick_rate;
        let now = Instant::now();
        if next > now {
            std::thread::sleep(next - now);
        } else {
            next = now;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sim::scenario::MatchSlot;

    #[test]
    fn match_clock_scales_only_active_time_without_rounding_ticks() {
        let mut args = HostArgs {
            scenario: Scenario::Match,
            ..Default::default()
        };
        for (speed, ticks) in [(0, 14), (1, 20), (DEFAULT_MATCH_SPEED, 28)] {
            args.game_speed = speed;
            assert_eq!(
                MatchClock::default().advance(Duration::from_secs(60), args.speed_factor()),
                ticks * 60 * MS_PER_TICK
            );
        }
        let mut clock = MatchClock::default();
        assert_eq!(clock.advance(Duration::from_micros(35_714), 14), 49);
        assert_eq!(clock.advance(Duration::from_micros(1), 14), 50);
        assert_eq!(clock.advance(Duration::ZERO, 7), 50);
        assert_eq!(clock.advance(Duration::from_secs(1), 7), 750);
        assert_eq!(clock.advance(Duration::from_secs(1), 10), 1750);
        args.scenario = Scenario::Sandbox;
        assert_eq!(
            MatchClock::default().advance(Duration::from_secs(1), args.speed_factor()),
            1000
        );
    }

    #[test]
    fn room_replay_uses_first_free_archive() {
        use std::fs;
        let dir = std::env::temp_dir().join(format!("room-archive-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("match-77.replay");
        let first = dir.join("match-77-1.replay");
        archive_room_replay(&path, 77).unwrap();
        assert!(!first.exists());
        fs::write(&path, b"first").unwrap();
        archive_room_replay(&path, 77).unwrap();
        let tmp = path.with_extension("replay.tmp");
        fs::write(&tmp, b"second").unwrap();
        fs::rename(tmp, &path).unwrap();
        archive_room_replay(&path, 77).unwrap();
        assert_eq!(fs::read(first).unwrap(), b"first");
        assert_eq!(fs::read(dir.join("match-77-2.replay")).unwrap(), b"second");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_local_runs_accept_absolute_record_dir() {
        let default = Path::new("matches");
        let absolute = if cfg!(windows) {
            Path::new(r"C:\runs")
        } else {
            Path::new("/runs")
        };
        assert_eq!(record_dir(default, true, Some(absolute)), absolute);
        assert_eq!(record_dir(default, false, Some(absolute)), default);
        for invalid in [None, Some(Path::new("")), Some(Path::new("runs"))] {
            assert_eq!(record_dir(default, true, invalid), default);
        }
    }

    /// Ключи обеих CLI отвергают номера вне таблиц, а не молча подставляют
    /// умолчание: `terrain_folder` на числе вне таблицы отдаёт «Сушу», и
    /// опечатка `--map-type 200` стоила бы кадра не с той карты.
    #[test]
    fn cli_numbers_are_range_checked() {
        assert_eq!(check_map_type(0).unwrap(), 0);
        assert_eq!(check_map_type(8).unwrap(), 8);
        // 9 — «Случайно»: допустимо, бросок делает ядро.
        assert_eq!(
            check_map_type(sim::start::TERRAIN_TYPE_RANDOM).unwrap(),
            sim::start::TERRAIN_TYPE_RANDOM
        );
        assert!(check_map_type(10).is_err());
        assert!(check_map_type(200).is_err());
        assert_eq!(check_set(MAX_START_SET).unwrap(), MAX_START_SET);
        assert!(check_set(MAX_START_SET + 1).is_err());
    }

    fn lobby_args() -> HostArgs {
        HostArgs {
            scenario: Scenario::Match,
            set: 4, // «Множество крестьян»
            seed: 7,
            lobby: MatchLobby {
                slots: vec![
                    MatchSlot {
                        owner: 0,
                        cid: 5, // ukr
                        team: 1,
                        bot: None,
                        color: 0,
                    },
                    MatchSlot {
                        owner: 1,
                        cid: 10, // tur
                        team: 2,
                        bot: Some(3), // «Очень тяжёлый»
                        color: 5,
                    },
                ],
                resource_start: 3, // «Миллионы»
                century18: sim::start::Century18::With,
                peacetime: 11, // 15 минут
                population_limit: 4,
                // «Тип карты: Случайно» — бросок сделает ядро по сиду 7.
                terrain_type: sim::start::TERRAIN_TYPE_RANDOM,
                ..MatchLobby::default()
            },
            ..HostArgs::default()
        }
    }

    /// Пустое лобби = умолчания ядра (Австрия против Франции, «Тысячи»):
    /// старая CLI `net-host --scenario match` ведёт себя как раньше.
    #[test]
    fn empty_lobby_is_core_default() {
        let d = scenario::MatchSetup::default();
        let setup = MatchLobby {
            slots: Vec::new(),
            ..MatchLobby::default()
        }
        .to_setup(42, 0, 0);
        assert_eq!(setup.slots, d.slots);
        assert_eq!(setup.resource_start, d.resource_start);
        assert_eq!(setup.map_size, d.map_size);
        assert_eq!(setup.difficulty, d.difficulty);
        assert_eq!(setup.seed, 42);
    }

    #[test]
    fn century_option_survives_lobby_replay_and_snapshot() {
        use sim::snapshot::{load, save, state_hash};
        use sim::start::Century18;
        let mut args = lobby_args();
        args.lobby.slots[0].cid = 0;
        args.lobby.slots[1].cid = 0;
        for (tag, option) in [
            (0, Century18::Default),
            (1, Century18::No),
            (2, Century18::With),
        ] {
            args.lobby.century18 = Century18::from_tag(tag);
            let replay = match_replay(&args);
            let bytes = replay.encode().unwrap();
            let decoded = sim::Replay::decode(&bytes).unwrap();
            assert_eq!(decoded.start.as_ref().unwrap().century18, option);
            let w = decoded.world();
            assert_eq!(state_hash(&w), state_hash(&replay.world()));
            let restored = load(&save(&w).unwrap()).unwrap();
            assert_eq!(state_hash(&restored), state_hash(&w));
            let age = sim::upgrade::def_index(&restored.upgrade_defs, 0, "auscen.1").unwrap();
            for owner in [0, 1] {
                assert_eq!(
                    restored.upgrade_done_tick(owner, age),
                    (option == Century18::With).then_some(0)
                );
                assert_eq!(
                    restored.upgrade_defs[age as usize].enabled,
                    option != Century18::No
                );
                if option == Century18::No {
                    assert_eq!(
                        sim::upgrade::access(&restored, owner, age),
                        sim::access::Access::NotEnabled
                    );
                }
            }
        }
    }

    #[test]
    fn capture_option_survives_lobby_replay_and_snapshot() {
        use sim::snapshot::{load, save, state_hash};
        let mut args = lobby_args();
        assert_eq!(args.lobby.capture, 0);
        for option in 0..=3 {
            args.lobby.capture = option;
            let replay = match_replay(&args);
            let bytes = replay.encode().unwrap();
            let w = sim::replay::Replay::decode(&bytes).unwrap().world();
            assert_eq!(w.capture_option(), option);
            let mut restored = load(&save(&w).unwrap()).unwrap();
            assert_eq!(restored.capture_option(), option);
            assert_eq!(state_hash(&restored), state_hash(&w));
            restored.set_capture_option(4);
            assert_eq!(restored.capture_option(), option);
            restored.set_capture_option(option ^ 1);
            assert_ne!(state_hash(&restored), state_hash(&w));
        }
    }

    /// Слоты и опции экрана «Своя игра» доезжают до `MatchSetup` без потерь.
    #[test]
    fn lobby_options_reach_setup() {
        let args = lobby_args();
        let setup = args.lobby.to_setup(args.seed, args.ticks, args.set);
        assert_eq!(setup.seed, 7);
        assert_eq!(setup.starting_units, 4);
        assert_eq!(setup.slots.len(), 2);
        assert_eq!(setup.slots[0].cid, 5);
        assert_eq!(setup.slots[0].team, 1);
        assert_eq!(setup.slots[1].cid, 10);
        assert_eq!(setup.slots[1].team, 2);
        assert_eq!(setup.resource_start, 3);
        assert_eq!(setup.century18, sim::start::Century18::With);
        assert_eq!(setup.peacetime, 11);
        assert_eq!(setup.population_limit, 4);
        // Уровень ИИ слота доезжает до партии (П23): раньше он оставался на
        // экране лобби.
        assert_eq!(setup.slots[0].bot, None);
        assert_eq!(setup.slots[1].bot, Some(3));
    }

    /// «Тип карты: Случайно» приезжает от лобби СЫРЫМ тегом 9, а разыгрывает
    /// его ядро по сиду партии: `MatchSetup::map_options` даёт настоящую папку
    /// масок, одну и ту же при каждом вызове.
    #[test]
    fn random_terrain_is_resolved_by_the_core_not_by_the_lobby() {
        let args = lobby_args();
        let setup = args.lobby.to_setup(args.seed, args.ticks, args.set);
        assert_eq!(
            setup.terrain_type,
            sim::start::TERRAIN_TYPE_RANDOM,
            "лобби передаёт сырой тег"
        );
        let gen = setup.map_options();
        assert!(gen.terrain_type < sim::start::TERRAIN_TYPE_RANDOM);
        assert_eq!(gen, setup.map_options(), "бросок — функция сида");
        // И это ДЕЙСТВИТЕЛЬНО другая папка масок, а не «Суша» по умолчанию.
        assert_eq!(
            data::terrainwater::terrain_folder(gen.terrain_type),
            data::terrainwater::TERRAIN_TYPES[gen.terrain_type as usize]
        );
    }

    /// Тот же путь целиком: HostArgs → реплей партии. Нации и команды лежат по
    /// индексу слота, расстановка объявлена НАСТОЯЩЕЙ партией (sandbox=false),
    /// «18 век» и мирное время доехали до мира.
    #[test]
    fn lobby_reaches_replay() {
        let replay = match_replay(&lobby_args());
        assert_eq!(replay.nations, vec![5, 10]);
        assert_eq!(replay.teams, vec![1, 2]);
        assert_eq!(replay.peacetime, 11);
        assert_eq!(replay.population_limit, 4);
        // Опции генератора едут в реплее УЖЕ разыгранными и совпадают с тем,
        // по чему хост выбирал маску карты.
        let setup =
            lobby_args()
                .lobby
                .to_setup(lobby_args().seed, lobby_args().ticks, lobby_args().set);
        assert_eq!(replay.map_options, setup.map_options());
        assert!(replay.map_options.terrain_type < sim::start::TERRAIN_TYPE_RANDOM);
        let start = replay.start.expect("расстановка партии");
        assert!(!start.sandbox, "матч, а не песочница");
        assert_eq!(start.century18, sim::start::Century18::With);
        assert_eq!(start.setting, 4);
        assert_eq!(start.slots, vec![0, 1]);
        assert_eq!(start.bots, vec![None, Some(3)], "уровень ИИ доехал");
        // resourcestart = 3 → «Миллионы» на каждом из шести ресурсов
        // (initmapgen.inc:166-189, docs/spec/start-layout.md §3.8).
        assert_eq!(replay.start_resources.len(), 2);
        assert!(replay.start_resources[0]
            .iter()
            .skip(1)
            .all(|r| *r >= 1_000_000));
    }
}

#[cfg(test)]
mod gameplay_tests;
