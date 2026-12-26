//! Стартовая расстановка партии — момент между «карта сгенерирована» и
//! «партия пошла».
//!
//! Спека — `docs/spec/start-layout.md`, разбор порта — `docs/design/
//! f4-start-layout.md`. Здесь три вещи:
//!
//! 1. **стартовые ресурсы**: база по опции лобби `resourcestart`
//!    (initmapgen.inc:166-189) плюс прибавка набора ([`resources`]);
//! 2. **раздача стартовых точек** игрокам с пересевом ГПСЧ перед каждым
//!    выбором (`RandomStartingPoints`, dogenerate.inc:1199-1227);
//! 3. **высадка стартового набора**: 18 крестьян по умолчанию
//!    (`CreateStartPointPeasants`, dogenerate.inc:1231-1281) либо ASCII-маска
//!    одного из 13 наборов `startingsettings.cfg`
//!    (`CreateUniqueStartingUnits`, dogenerate.inc:230-396).
//!
//! Файлов ядро не читает: наборы и точки приезжают данными в [`MatchStart`]
//! (поле [`crate::Replay::start`]). Разбор `startingsettings.cfg` — забота
//! `tools/spec-extractor` (`--starting`), масок `.tga` — его же
//! (`--startpoints`).
//!
//! **Единицы.** Оригинал держит карту в координатах `-W/2 .. +W/2`
//! (generatemap.inc:500-501), у нас карта `0 .. W`; перевод пикселя маски в
//! мир делает [`point_to_world`]. Один тайл = 0.75 «шага набора»
//! (`unitradius`), см. [`UNIT_STEP_NUM`].

use crate::building::BuildingClass;
use crate::class::{UnitClass, NUM_RESOURCES};
use crate::classgen;
use crate::fx::{Fx, V2};
use crate::map::Map;
use crate::projectile::random_unit;
use crate::rng::Rng;
use crate::world::World;
use serde::{Deserialize, Serialize};

pub use data::starting::{StartSetting, StartingDb, DATA_VERSION};

/// `gc_obj_usage_peasant` (dmscript.global:337) — по нему `CreateStartPointPeasants`
/// ищет крестьянина нации (dogenerate.inc:1243).
pub const USAGE_PEASANT: i64 = 23;

/// Крестьян в наборе по умолчанию: `count = 18` (dogenerate.inc:1255).
pub const DEFAULT_COUNT: u32 = 18;

/// Строк в сетке умолчания: `i mod 3` / `i div 3` (dogenerate.inc:1262-1263).
pub const DEFAULT_ROWS: u32 = 3;

/// Шаг сетки `cUnitR = 0.75` (dogenerate.inc:1258) — он же `unitradius =
/// gc_obj_radius_default*gc_tiles_to_pixels*4 = 10*0.01875*4` у масок наборов
/// (dogenerate.inc:330). Дробь точная: 3/4 тайла.
pub const UNIT_STEP_NUM: i32 = 3;
pub const UNIT_STEP_DEN: i32 = 4;

/// Шаг сетки в тайлах.
pub fn unit_step() -> Fx {
    Fx::from_num(UNIT_STEP_NUM) / Fx::from_num(UNIT_STEP_DEN)
}

/// Амплитуда джиттера умолчания: `(0.5-RandomExt)*0.25` по каждой оси
/// (dogenerate.inc:1262-1263) — смещение в `(-0.125, +0.125]`.
fn default_jitter_radius() -> Fx {
    Fx::ONE / 4
}

/// `dispradius = gc_obj_radius_default*gc_tiles_to_pixels*1.1 +
/// gc_objectEpsilonDist/2 = 10*0.01875*1.1 + 0.25/2 = 0.33125`
/// (dogenerate.inc:85). Точная дробь: 53/160.
fn disp_radius() -> Fx {
    Fx::from_num(53) / Fx::from_num(160)
}

// ---- Набор расстановки ----------------------------------------------------

/// Запись легенды маски, уже разрешённая в числа ядра
/// (dogenerate.inc:293-317).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Legend {
    /// Символ маски (в cfg — строка `key`; берётся первый символ).
    pub key: char,
    /// `gc_ai_unit_*`; 0 — роли нет, смотри [`Legend::basename`].
    pub role: u8,
    /// Нация символа; `None` — нация игрока (dogenerate.inc:351-354).
    pub cid: Option<u8>,
    pub basename: String,
}

/// Группа стран набора: своя маска и своя легенда.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetGroup {
    /// cid'ы, которым достаётся эта маска (`allowedcountries`).
    pub allowed: Vec<u8>,
    /// `addresources` группы. В оригинале эти числа МЁРТВЫЕ (баг
    /// dogenerate.inc:283 читает набор вместо группы), у нас — живые:
    /// `coverage/improvements.ron`, запись `start-resources-single-grant`.
    pub add_resources: [i64; NUM_RESOURCES],
    pub legends: Vec<Legend>,
    /// Строки маски сверху вниз.
    pub mask: Vec<String>,
}

/// Набор стартовой расстановки (`startid` 1..13).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartSet {
    pub startid: u8,
    /// `addresources` записи.
    pub add_resources: [i64; NUM_RESOURCES],
    pub groups: Vec<SetGroup>,
}

impl StartSet {
    /// Перевод сырой записи `startingsettings.cfg` в набор ядра: страны — в
    /// cid, ключи легенды — в символы. Неизвестные sid стран отбрасываются
    /// (`_country_GetIDBySID` вернул бы -1, а сравнение с cid не сошлось бы).
    pub fn from_spec(spec: &StartSetting) -> StartSet {
        StartSet {
            startid: spec.startid.clamp(0, i64::from(u8::MAX)) as u8,
            add_resources: spec.add_resources,
            groups: spec
                .countries
                .iter()
                .map(|g| SetGroup {
                    allowed: g
                        .allowed
                        .iter()
                        .filter_map(|s| data::nation::cid_by_sid(s))
                        .collect(),
                    add_resources: g.add_resources,
                    legends: g
                        .legends
                        .iter()
                        .filter_map(|l| {
                            Some(Legend {
                                key: l.key.chars().next()?,
                                role: l.role.clamp(0, i64::from(u8::MAX)) as u8,
                                cid: if l.countrysid.is_empty() {
                                    None
                                } else {
                                    data::nation::cid_by_sid(&l.countrysid)
                                },
                                basename: l.basename.clone(),
                            })
                        })
                        .collect(),
                    mask: g.mask.clone(),
                })
                .collect(),
        }
    }

    /// Группы, чей `allowedcountries` содержит нацию.
    ///
    /// Их может быть больше одной: `break(ALLOWEDCOUNTRIES)`
    /// (dogenerate.inc:385) прерывает только перебор стран внутри группы, а
    /// внешний цикл по группам идёт дальше. В поставочных данных пересечений
    /// нет (тест `groups_do_not_overlap`), но правило перенесено как есть.
    pub fn groups_for(&self, cid: u8) -> impl Iterator<Item = &SetGroup> {
        self.groups.iter().filter(move |g| g.allowed.contains(&cid))
    }
}

// ---- Настройка старта матча -----------------------------------------------

/// `gMap.settings.additional.century18` (dmscript.global:1068–1070).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Century18 {
    #[default]
    Default = 0,
    No = 1,
    With = 2,
}

impl Century18 {
    pub fn from_tag(tag: u8) -> Self {
        match tag {
            1 => Self::No,
            2 => Self::With,
            _ => Self::Default,
        }
    }
}

/// Всё, что нужно ядру, чтобы поднять партию: где стартовые точки, кто играет
/// и каким набором. Едет в [`crate::Replay`] рядом с картой и классами —
/// это настройка МАТЧА, без неё переигровка началась бы с пустой карты.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchStart {
    /// Стартовые точки карты в мировых координатах, в порядке скана маски
    /// (`arrStartPos`, dogenerate.inc:1596-1604). Пусто — расстановки нет.
    pub points: Vec<V2>,
    /// Слоты играющих (owner) по возрастанию — те, у кого `bexists` и не
    /// спектатор (dogenerate.inc:1199-1201).
    pub slots: Vec<u8>,
    /// Кем занят слот [`MatchStart::slots`] с тем же индексом:
    /// `Some(aidifficulty 0..4)` — БОТ (`gMap.players[i].bai` + `aidifficulty`),
    /// `None` — человек. Список короче `slots` (в том числе пустой) означает
    /// «все оставшиеся — люди»: так поднимаются старые реплеи и сценарии,
    /// которым бота знать неоткуда.
    ///
    /// Уровень едет вместе с флагом, потому что в оригинале он и есть
    /// сложность игрока: `if bai then gPlayer[i].difficulty := aidifficulty`
    /// (initmapgen.inc:131-133). См. [`crate::World::set_player_difficulty`].
    #[serde(default)]
    pub bots: Vec<Option<u8>>,
    /// Цвет слота [`MatchStart::slots`] с тем же индексом
    /// (`gMap.players[i].color`, map.script:123): выбор лобби, а НЕ индекс
    /// стороны. Список короче `slots` (в том числе пустой) означает
    /// «остальным — [`default_color`]»: так поднимаются старые записи и
    /// сценарии, которым цвет знать неоткуда.
    ///
    /// Это описание ПАРТИИ, а не состояние симуляции: цвет не живёт в
    /// [`crate::World`] и не входит в state-hash — ядро его не читает вовсе.
    /// В записи он нужен потому, что его читает клиент: оригинал держит цвет
    /// в `gMap` и в сейве и после полной загрузки перекрашивает по нему все
    /// объекты (`_misc_ApplyKeyColorRecursiveChild(goHnd,
    /// gMap.players[TObj(pobj).pl].color)`, onloadfull.inc:28).
    #[serde(default)]
    pub colors: Vec<u8>,
    /// Команда ЛОББИ слота [`MatchStart::slots`] с тем же индексом:
    /// `gMap.players[i].team`, где 0 — «сам за себя»
    /// ([`crate::scenario::MatchSlot::team`]). Список короче `slots` (в том
    /// числе пустой) означает «все сами за себя»: так поднимаются старые
    /// записи и сценарии.
    ///
    /// Это НЕ `PlayerState::team` мира: тот — результат перенумерации
    /// [`crate::player::setup_teams`], где одиночка получает СВОЙ номер 1..12,
    /// а союзники — общий. Здесь лежит сырой выбор лобби, и раздача точек
    /// читает именно его: `if gMap.players[i].team>4 then teams[0].Add(i) else
    /// teams[gMap.players[i].team].Add(i)` (dogenerate.inc:1137-1140) работает
    /// ДО расстановки, когда перенумерации ещё не было. С `Replay::teams`
    /// совпадает по содержанию, но не по индексу: там номер стороны, здесь —
    /// место в `slots`.
    #[serde(default)]
    pub teams: Vec<u8>,
    /// Опция лобби «Союзники»: `gMap.settings.additional.teams` —
    /// [`SPAWN_ALLIES_AS_IS`] (0) или [`SPAWN_ALLIES_NEARBY`] (1)
    /// (dogenerate.inc:1131).
    #[serde(default)]
    pub spawn_allies: u8,
    /// Опция лобби `startingunits` (0..13, dmscript.global:1032-1045).
    pub setting: u8,
    /// Набор расстановки; `None` — умолчание (18 крестьян).
    pub set: Option<StartSet>,
    /// Порядок применения `<csid>cen.1` при старте (player.script:2611–2639).
    pub century18: Century18,
    /// Расстановка ПЕСОЧНИЦЫ редактора, а не объявление партии.
    ///
    /// `true` — [`deploy`] применит опции лобби (тот же `century18`), но НЕ
    /// позовёт [`World::start_match`]: мир остаётся [`crate::MatchStage::Sandbox`],
    /// рамки матча (проверка живости, добивание, конец партии) нет вовсе — ровно
    /// как в редакторе оригинала, где `gamemode = editor` и блок живости не
    /// исполняется (`progress.inc:54`). Так «партия объявляется» ЯВНО: реальный
    /// матч ставит `sandbox = false`, песочница — `true`.
    ///
    /// До этого пакета песочница обходила проблему в хосте (`crates/server`:
    /// `r.start = None`), из-за чего теряла и опцию «18 век». Разбор —
    /// docs/design/m5-map-mode.md; журнал 2026-08-09, вопрос §9.2.
    #[serde(default)]
    pub sandbox: bool,
}

/// `gc_MaxColorCount` (dmscript.global:121) — цветов 13, индексы `0..=12`.
pub const MAX_COLOR_COUNT: u8 = 13;

/// `gc_player_mercenaryind = gc_MaxPlayerCount-1` (dmscript.global:776) —
/// псевдоигрок «наёмники».
pub const MERCENARY_SIDE: u8 = 11;

/// Цвет стороны по умолчанию: `mapplayer.color := ind` (map.script:123), а у
/// наёмника — `gc_MaxColorCount-1 = 12` (map.script:136-137). Дубль
/// клиентского `playercolor::default_color`: ядро о клиенте не знает, а
/// умолчание нужно обоим — и записи, и экрану лобби.
pub fn default_color(side: u8) -> u8 {
    if side == MERCENARY_SIDE {
        MAX_COLOR_COUNT - 1
    } else {
        side
    }
}

impl MatchStart {
    /// Цвет слота по его месту в [`MatchStart::slots`]. Терпимость к короткому
    /// списку та же, что у [`MatchStart::bots`]: нет записи — [`default_color`]
    /// от номера стороны, ровно как в `_map_ResetMapPlayer`.
    pub fn color_at(&self, i: usize) -> u8 {
        match self.colors.get(i) {
            Some(&c) => c,
            None => default_color(self.slots.get(i).copied().unwrap_or(i as u8)),
        }
    }
}

// ---- Опции генератора карты -------------------------------------------------

/// Опции генератора, которые задаёт лобби («Сезон», «Тип карты», «Вид
/// рельефа», «Ресурсы»): `TMapSettingsGen` оригинала, classes.script:58-67.
///
/// Один и тот же тип носит ДВА состояния, и это осознанно:
///
/// * **сырое** — то, что выбрал игрок, вместе с тегами «Случайно»
///   ([`SEASON_RANDOM`], [`TERRAIN_TYPE_RANDOM`], [`RELIEF_TYPE_RANDOM`],
///   [`RESOURCE_MINES_RANDOM`]); живёт в [`crate::scenario::MatchSetup`];
/// * **разыгранное** — результат [`MapOptions::resolve`]; живёт в
///   [`crate::World`], а значит в снапшоте и в state-hash.
///
/// Разделение важно ровно из-за «Случайно»: бросок обязан быть один и тот же
/// на всех узлах, поэтому он делается ЯДРОМ от сида матча (как
/// [`resolve_resource_start`]), а не экраном лобби. Клиент передаёт хосту
/// сырые теги.
///
/// Из четырёх опций генератора симуляция не читает НИ ОДНУ: тип карты
/// выбирает файл маски, рельеф — вероятности паттернов, сезон — набор
/// текстур И вырубку лиственных зимой ([`crate::season::apply_winter`]),
/// «Ресурсы» — число колец шахт. Все четыре работают ДО первого
/// тика, у генератора карты. Пятая, `resource_start`, — исключение: её читает
/// лестница застройки бота ([`crate::ai_eco`]), а `terrain_type` та же
/// лестница читает как `bIsWaterMap` ([`MapOptions::water_map`]). В
/// [`crate::World`] они лежат по двум причинам: (1) чтобы разыгранное
/// «Случайно» попало в state-hash — узел, разыгравший иначе, обязан
/// разойтись громко, а не молча собрать другую карту; (2) чтобы подключившийся
/// по сети клиент узнал сезон и тип карты из снапшота, а не из своего экрана
/// лобби, которого у него нет.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MapOptions {
    /// `gen.season`: 0 «Лето», 2 «Зима», 3 «Пустыня», отрицательное —
    /// «Случайно» (donewgame.inc:95). Тег 1 не используется никогда.
    pub season: i8,
    /// `gen.terraintype` 0..8 ([`data::terrainwater::TERRAIN_TYPES`]), 9 —
    /// «Случайно».
    pub terrain_type: u8,
    /// `gen.relieftype` 0..4 (`generator.cfg`, секция `ReliefTypes`), 5 —
    /// «Случайно».
    pub relief_type: u8,
    /// `gen.resourcemines` 0..2 («Мало/Средне/Много»), 3 — «Случайно».
    pub resource_mines: u8,
    /// `gen.resourcestart` — «Стартовые ресурсы»: 0 «Нормальные»
    /// (`ai_st_res_normal`), 1, 2 «Тысячи» (`ai_st_res_thousands`),
    /// 3 «Миллионы» (`ai_st_res_millions`), 4 — «Случайно»
    /// ([`RESOURCE_START_RANDOM`]). Константы — `EAI:32-34`.
    ///
    /// В отличие от остальных четырёх, ЭТУ опцию симуляция читает: лестница
    /// застройки бота гейтит по ней четыре строки (склад на старте
    /// `EAI:2679`, дом Турции/Алжира `EAI:2707`, казармы России `EAI:2771`,
    /// ратуша Шотландии `EAI:2784`). Значение хранится УЖЕ разыгранным
    /// ([`resolve_resource_start`]).
    #[serde(default = "default_resource_start")]
    pub resource_start: u8,
}

/// `ai_st_res_normal` (`EAI:32`).
pub const RESOURCE_START_NORMAL: u8 = 0;
/// `ai_st_res_thousands` (`EAI:33`) — умолчание лобби (map.script:252).
pub const RESOURCE_START_THOUSANDS: u8 = 2;
/// `ai_st_res_millions` (`EAI:34`).
pub const RESOURCE_START_MILLIONS: u8 = 3;

/// Умолчание `gen.resourcestart` (map.script:252) — «Тысячи».
fn default_resource_start() -> u8 {
    RESOURCE_START_THOUSANDS
}

/// `gc_mapsettings_season_*`: лето, зима, пустыня (тег 1 пропущен —
/// showcustomgame.inc:173-204) и «Случайно» отрицательным.
pub const SEASON_SUMMER: i8 = 0;
pub const SEASON_WINTER: i8 = 2;
pub const SEASON_DESERT: i8 = 3;
pub const SEASON_RANDOM: i8 = -1;

/// Тег «Тип карты: Случайно» — `gc_MaxTerrainTypeCount = 9`
/// (dmscript.global:236). Проверка оригинала — `terraintype > count-1`
/// (dogenerate.inc:1556), то есть «Случайно» — ЛЮБОЕ значение больше 8.
pub const TERRAIN_TYPE_RANDOM: u8 = data::terrainwater::TERRAIN_TYPE_RANDOM;

/// Тег «Вид рельефа: Случайно» — `gc_MaxReliefTypeCount = 6-1 = 5`
/// (dmscript.global:238); проверка — `relieftype > 4` (dogenerate.inc:1621).
pub const RELIEF_TYPE_RANDOM: u8 = 5;

impl Default for MapOptions {
    /// Умолчания одиночной игры: лето, «Суша», рельеф 3, залежей «Средне»,
    /// стартовые ресурсы «Тысячи» (map.script:250-253; тип карты в
    /// `_map_Reset` остаётся нулём).
    fn default() -> Self {
        MapOptions {
            season: SEASON_SUMMER,
            terrain_type: 0,
            relief_type: 3,
            resource_mines: 1,
            resource_start: RESOURCE_START_THOUSANDS,
        }
    }
}

impl MapOptions {
    /// Разыграть все четыре «Случайно» одним сидом матча.
    ///
    /// `dlcs` — маска `gProfile.lastknowndlcs` (`data::nation::dlc`): от неё
    /// зависит, какие сезоны вообще участвуют в броске
    /// (showcustomgame.inc:43-46, donewgame.inc:97-98).
    pub fn resolve(self, dlcs: u8, seed: u64) -> MapOptions {
        MapOptions {
            season: resolve_season(self.season, dlcs, seed),
            terrain_type: resolve_terrain_type(self.terrain_type, seed),
            relief_type: resolve_relief_type(self.relief_type, seed),
            resource_mines: resolve_resource_mines(self.resource_mines, seed),
            resource_start: resolve_resource_start(self.resource_start, seed),
        }
    }

    /// Сезон-пустыня (`bDesert`, dogenerate.inc:4, 1589-1590) — одна из веток
    /// сезона у генератора оригинала: пустыня меняет наборы паттернов, а зима
    /// после раскладки вырубает лиственные (dogenerate.inc:1971-1983,
    /// [`crate::season::apply_winter`]).
    ///
    /// Есть и третья, праздничная: `if (gc_halloween>0) and (GetSeasonType<>2)`
    /// (dogenerate.inc:1848) — зимой генератор не раздаёт группу `pump`. У нас
    /// `pump` в [`data::patterns::RESOURCE_GROUPS`] нет (как и `christmas`,
    /// :1850-1851), поэтому ветка ничего не меняет, но список веток сезона ею
    /// не исчерпывается.
    pub fn desert(self) -> bool {
        self.season == SEASON_DESERT
    }

    /// Зимняя партия (`GetSeasonType = 2`, dogenerate.inc:1975). Читают
    /// генератор ([`crate::season::apply_winter`]) и клиент — набор текстур,
    /// палитра света и материалы `*w`.
    pub fn winter(self) -> bool {
        crate::season::is_winter(self.season)
    }

    /// `_misc_IsWaterMap` (misc.script:5464-5467) — `terraintype` в 2..4.
    /// Читает лестница застройки бота (`bIsWaterMap`, `EAI:55`).
    pub fn water_map(self) -> bool {
        (2..=4).contains(&self.terrain_type)
    }

    /// `gMap.settings.gen.resourcestart = ai_st_res_millions` (`EAI:34`).
    pub fn millions(self) -> bool {
        self.resource_start == RESOURCE_START_MILLIONS
    }
}

/// Разыграть «Тип карты: Случайно» — `floor(RandomExt*9)`
/// (dogenerate.inc:1556-1557, ветка `gRecordGeneratorVersion >= 91`, то есть
/// каталог `TerrainTypesDLC5`; в старой ветке множитель 6, :1550-1551).
///
/// Бросок именно здесь, а не в лобби: у оригинала он делается внутри
/// генерации карты, у нас — внутри ядра, чтобы результат лёг в снапшот и
/// state-hash (та же причина, что у [`resolve_resource_start`]).
pub fn resolve_terrain_type(option: u8, seed: u64) -> u8 {
    if option < TERRAIN_TYPE_RANDOM {
        return option;
    }
    let mut rng = Rng::new(seed ^ 0x5445_5252_4149_4E00);
    random_below_rng(&mut rng, TERRAIN_TYPE_RANDOM as usize) as u8
}

/// Разыграть «Вид рельефа: Случайно» — `floor(RandomExt*5)`
/// (dogenerate.inc:1621-1622).
pub fn resolve_relief_type(option: u8, seed: u64) -> u8 {
    if option < RELIEF_TYPE_RANDOM {
        return option;
    }
    let mut rng = Rng::new(seed ^ 0x5245_4C49_4546_0000);
    random_below_rng(&mut rng, RELIEF_TYPE_RANDOM as usize) as u8
}

/// Разыграть «Сезон: Случайно» (donewgame.inc:95-127).
///
/// Оригинал тратит на выбор из трёх сезонов ДВА независимых броска:
/// `if RandomExt>0.66 then лето else if RandomExt>0.33 then зима else пустыня`
/// (:101-107) — второй `RandomExt` новый, а не тот же. Отсюда распределение
/// 0.34 / 0.442 / 0.218, а не равные трети; перенесено буквально.
/// Ветки с одним DLC — один бросок с порогом 0.5 (:111-115, :119-123), без
/// DLC — всегда лето (:126).
pub fn resolve_season(option: i8, dlcs: u8, seed: u64) -> i8 {
    if option >= 0 {
        return option;
    }
    let winter = dlcs & (data::nation::dlc::DLC2 | data::nation::dlc::DELUXE) != 0;
    let desert = dlcs & (data::nation::dlc::DLC3 | data::nation::dlc::DELUXE) != 0;
    let mut rng = Rng::new(seed ^ 0x5345_4153_4F4E_0000);
    let half = Fx::ONE / 2;
    match (winter, desert) {
        (true, true) => {
            if random_unit_rng(&mut rng) > Fx::from_num(66) / Fx::from_num(100) {
                SEASON_SUMMER
            } else if random_unit_rng(&mut rng) > Fx::from_num(33) / Fx::from_num(100) {
                SEASON_WINTER
            } else {
                SEASON_DESERT
            }
        }
        (true, false) => {
            if random_unit_rng(&mut rng) > half {
                SEASON_SUMMER
            } else {
                SEASON_WINTER
            }
        }
        (false, true) => {
            if random_unit_rng(&mut rng) > half {
                SEASON_SUMMER
            } else {
                SEASON_DESERT
            }
        }
        (false, false) => SEASON_SUMMER,
    }
}

/// Пиксель маски → мировая точка. Оригинал: `startx := -(W div 2) +
/// (bx/srcwidth)*W` (generatemap.inc:500-501); наша карта начинается в нуле,
/// поэтому слагаемое `-(W div 2)` опущено — вся система координат сдвинута.
pub fn point_to_world(px: u32, py: u32, src: (u32, u32), map: &Map) -> V2 {
    let sx = Fx::from_num(src.0.max(1));
    let sy = Fx::from_num(src.1.max(1));
    V2::new(
        Fx::from_num(px) * Fx::from_num(map.width()) / sx,
        Fx::from_num(py) * Fx::from_num(map.height()) / sy,
    )
}

// ---- Ресурсы --------------------------------------------------------------

/// База по опции `gen.resourcestart` (initmapgen.inc:167-189): 0 «Обычные»
/// 1000, 1 «Богатые» 4000, 2 «Тысячи» 5000, всё прочее (в том числе 3
/// «Миллионы» и 4 «случайно») — 1 000 000. Одинаково по всем шести ресурсам.
pub fn base_resources(option: u8) -> [i64; NUM_RESOURCES] {
    let v = match option {
        0 => 1_000,
        1 => 4_000,
        2 => 5_000,
        _ => 1_000_000,
    };
    [v; NUM_RESOURCES]
}

/// Стартовый банк игрока: база плюс прибавка набора.
///
/// **Отступление (решение владельца, `coverage/improvements.ron`
/// `start-resources-single-grant`).** Оригинал начисляет `addresources`
/// ДВАЖДЫ: второй раз — внутри совпавшей группы стран, но снова из записи
/// набора, а не из группы (`pCountryAddResources :=
/// ParserSelectByHandleByKey(pStartingSetting, ...)`, dogenerate.inc:283).
/// Следствия оригинала — удвоенная прибавка и мёртвые по-национальные блоки
/// `addresources`. У нас прибавка одинарная, а блок группы живой.
pub fn resources(option: u8, set: Option<&StartSet>, cid: u8) -> [i64; NUM_RESOURCES] {
    let mut out = base_resources(option);
    let Some(set) = set else { return out };
    for (slot, add) in out.iter_mut().zip(set.add_resources) {
        *slot = slot.saturating_add(add);
    }
    for g in set.groups_for(cid) {
        for (slot, add) in out.iter_mut().zip(g.add_resources) {
            *slot = slot.saturating_add(add);
        }
    }
    out
}

// ---- Раздача стартовых точек ----------------------------------------------

/// `SetRandomKey(gMap.settings.gen.randkey1); for j:=0 to skip-1 do RandomExt`
/// — пересев ГПСЧ мира ключом матча и «прокрутка» на `skip` бросков.
///
/// Пересев делается ИМЕННО генератору мира: в оригинале `SetRandomKey` тоже
/// бьёт по единственному глобальному генератору, и весь дальнейший поток
/// случайности идёт от него.
fn reseed(w: &mut World, seed: u64, skip: u32) {
    reseed_rng(&mut w.rng, seed, skip);
}

/// То же над голым ГПСЧ — для пути без мира ([`assign_points_from_seed`]).
fn reseed_rng(rng: &mut Rng, seed: u64, skip: u32) {
    *rng = Rng::new(seed);
    for _ in 0..skip {
        rng.next_u64();
    }
}

/// `RandomExt` — равномерно в [0, 1) (та же разрядность, что у
/// `projectile::random_unit`: старшие 32 бита броска).
fn random_unit_rng(rng: &mut Rng) -> Fx {
    Fx::from_bits((rng.next_u64() >> 32) as i64)
}

/// `GetRandom(n)` = `floor(RandomExt*n)` (dogenerate.inc:990-993); `n = 0`
/// даёт 0 (обращений с нулём в раздаче точек не бывает — список проверяется
/// на пустоту).
fn random_below_rng(rng: &mut Rng, n: usize) -> usize {
    if n == 0 {
        return 0;
    }
    let r = random_unit_rng(rng) * Fx::from_num(n as i64);
    (r.floor().to_num::<i64>().max(0) as usize).min(n - 1)
}

/// «Союзники: как есть» — `gc_mapsettings_teams_default` (dmscript.global:1086).
pub const SPAWN_ALLIES_AS_IS: u8 = 0;

/// «Союзники: рядом» — `gc_mapsettings_teams_nearby` (dmscript.global:1087).
/// Умолчание одиночной игры: `map.settings.additional.teams := 1`
/// (map.script:254, тот же блок, что сезон и «Ресурсы»).
pub const SPAWN_ALLIES_NEARBY: u8 = 1;

/// Сколько стартовых точек вообще существует: `arrStartPos : array [0..7]`
/// (dogenerate.inc:486). Команда выбирает точки только из этого диапазона —
/// `for i := 0 to 7` в `GenerateTeamStartingPoints` (dogenerate.inc:1004).
pub const MAX_START_POINTS: usize = 8;

/// Номер последней команды лобби, которую раздача точек считает КОМАНДОЙ:
/// `teams : array [0..4]`, где 0 — «одиночки», 1..4 — настоящие команды
/// (dogenerate.inc:1127). Всё, что больше, оригинал сваливает к одиночкам
/// (`if gMap.players[i].team>4`, dogenerate.inc:1137-1138).
pub const MAX_LOBBY_TEAM: u8 = 4;

/// `GenerateTeamStartingPoints` (dogenerate.inc:999-1088) — жадный кластер:
/// первая точка команды случайна, каждая следующая выбирается ГОЛОСОВАНИЕМ
/// уже взятых точек за свою ближайшую свободную.
///
/// * `count` — сколько точек нужно команде (`teams[team].GetCount`);
/// * `busy` — точки, отданные предыдущим командам (`pointsbusy`);
/// * `points` — координаты стартовых точек карты (`arrStartPos`).
///
/// Голос считается так (dogenerate.inc:1032-1070): для каждой уже взятой точки
/// ищется ближайшая свободная, ей начисляется +1 и К НЕЙ ЖЕ прибавляется
/// расстояние. Побеждает точка с наибольшим числом голосов, при равенстве —
/// с МЕНЬШЕЙ суммой расстояний (dogenerate.inc:1074-1084). Из-за суммы
/// расстояний сравнивать квадраты нельзя — нужен настоящий корень
/// (`VectorDistance`, dogenerate.inc:1048), у нас [`crate::fx::fx_sqrt`].
///
/// Случайность тратится РОВНО одна — на первую точку (dogenerate.inc:1019);
/// пересева внутри нет, поток продолжается после броска номера команды.
fn team_starting_points(rng: &mut Rng, count: usize, busy: &[usize], points: &[V2]) -> Vec<usize> {
    // `pointlast` оригинала — номер первой ПУСТОЙ записи `arrStartPos`
    // (x=0 и y=0), потолок 8 (dogenerate.inc:1002-1011). У нас в `points`
    // лежат только настоящие точки карты, поэтому это просто их число,
    // обрезанное размером массива.
    let pointlast = points.len().min(MAX_START_POINTS);
    let mut out: Vec<usize> = Vec::new();
    let free: Vec<usize> = (0..pointlast).filter(|p| !busy.contains(p)).collect();
    if free.is_empty() {
        return out;
    }
    // Первая точка команды — случайная из свободных (dogenerate.inc:1014-1019).
    out.push(free[random_below_rng(rng, free.len())]);
    for _ in 2..=count {
        // Голоса: (точка, сколько раз названа, сумма расстояний).
        let mut nearest: Vec<(usize, u32, Fx)> = Vec::new();
        for &p1 in &out {
            let mut dist = Fx::ZERO;
            let mut point2: Option<usize> = None;
            for j in 0..pointlast {
                if busy.contains(&j) || out.contains(&j) {
                    continue;
                }
                let d = (points[p1] - points[j]).len();
                // `if (dist = 0) or (dist > d)` (dogenerate.inc:1050) —
                // ноль здесь значит «ещё не мерили».
                if dist == Fx::ZERO || dist > d {
                    point2 = Some(j);
                    dist = d;
                }
            }
            // Свободных точек не осталось вовсе. Оригинал в этом месте
            // проголосовал бы прежним значением `point2` (переменная объявлена
            // выше цикла, dogenerate.inc:1022) — мы просто выходим:
            // добавлять всё равно нечего. Разбор — f4-start-layout.md §9.4.
            let Some(point2) = point2 else {
                return out;
            };
            match nearest.iter_mut().find(|(p, _, _)| *p == point2) {
                Some(entry) => {
                    entry.1 += 1;
                    entry.2 += dist;
                }
                None => nearest.push((point2, 1, dist)),
            }
        }
        if nearest.is_empty() {
            break;
        }
        // Максимум голосов, при равенстве — меньшая сумма расстояний
        // (dogenerate.inc:1074-1084).
        let mut best = 0usize;
        let mut best_count = 0u32;
        for i in 0..nearest.len() {
            if best_count < nearest[i].1 {
                best = i;
                best_count = nearest[i].1;
            } else if best_count == nearest[i].1 && nearest[best].2 > nearest[i].2 {
                best = i;
            }
        }
        out.push(nearest[best].0);
    }
    out
}

/// Раздача стартовых точек — обе ветки `RandomStartingPoints`
/// (dogenerate.inc:1124-1227), поверх голого ГПСЧ.
///
/// Порядок ровно оригинальный: сперва КОМАНДЫ забирают кластеры соседних
/// точек (`teams = nearby`), и только потом одиночки разбирают оставшееся.
///
/// * `slots` — играющие стороны по возрастанию (dogenerate.inc:1134-1135);
/// * `teams` — команда лобби того же слота; короче `slots` = «сам за себя»;
/// * `points` — координаты стартовых точек карты (`arrStartPos`);
/// * `spawn_allies` — опция `additional.teams` ([`SPAWN_ALLIES_NEARBY`]).
///
/// Пересевы ключом матча (`SetRandomKey(randkey1)`) стоят в трёх местах и
/// прокручивают РАЗНОЕ число бросков — это и есть вся «случайность» раздачи:
///
/// | место | прокрутка | якорь |
/// |---|---|---|
/// | выбор очередной команды | `i` (i = 1..teamscount) | dogenerate.inc:1161-1164 |
/// | выбор точки члену команды | `j+1` (j = 0..teamcount-1) | dogenerate.inc:1175-1182 |
/// | выбор точки одиночке | `i+9` (i = 0..) | dogenerate.inc:1213-1216 |
///
/// Возвращает индекс точки для каждого слота `slots` (None — точек не хватило).
pub fn assign_points_with_teams(
    rng: &mut Rng,
    seed: u64,
    slots: &[u8],
    teams: &[u8],
    points: &[V2],
    spawn_allies: u8,
) -> Vec<Option<usize>> {
    let mut out: Vec<Option<usize>> = vec![None; slots.len()];
    // `teams[0]` оригинала — «сам за себя»; здесь это `singles`, а списки
    // команд 1..4 лежат отдельно (dogenerate.inc:1127). Внутри — МЕСТА в
    // `slots`, а не номера сторон: у нас список играющих уже сжат.
    let mut singles: Vec<usize> = Vec::new();
    let mut busy: Vec<usize> = Vec::new();
    if spawn_allies == SPAWN_ALLIES_NEARBY {
        let mut by_team: Vec<Vec<usize>> = vec![Vec::new(); MAX_LOBBY_TEAM as usize];
        for i in 0..slots.len() {
            let t = teams.get(i).copied().unwrap_or(0);
            // team = 0 («сам за себя») и team > 4 — к одиночкам
            // (dogenerate.inc:1137-1140).
            if (1..=MAX_LOBBY_TEAM).contains(&t) {
                by_team[t as usize - 1].push(i);
            } else {
                singles.push(i);
            }
        }
        // Команда из ОДНОГО игрока — не команда: он уезжает к одиночкам
        // (dogenerate.inc:1147-1154). Порядок дописывания важен: он задаёт
        // номер `i` в прокрутке `i+9` у раздачи одиночек.
        let mut teamlist: Vec<usize> = Vec::new();
        for (t, list) in by_team.iter_mut().enumerate() {
            match list.len() {
                0 => {}
                1 => {
                    singles.push(list[0]);
                    list.clear();
                }
                _ => teamlist.push(t),
            }
        }
        let teamscount = teamlist.len();
        for i in 1..=teamscount {
            // `SetRandomKey(randkey1); for j:=0 to i-1 do RandomExt` — i
            // бросков в холостую (dogenerate.inc:1161-1163).
            reseed_rng(rng, seed, i as u32);
            let ti = random_below_rng(rng, teamlist.len());
            let team = teamlist.remove(ti);
            let members = by_team[team].clone();
            // Кластер точек команде: ГПСЧ НЕ пересевается — бросок первой
            // точки идёт следом за броском номера команды.
            let mut pts = team_starting_points(rng, members.len(), &busy, points);
            for (j, &slot) in members.iter().enumerate() {
                if pts.is_empty() {
                    break;
                }
                // `gRecordGeneratorVersion>77` — наша версия всегда новее
                // (dogenerate.inc:1175-1181).
                reseed_rng(rng, seed, j as u32 + 1);
                let k = random_below_rng(rng, pts.len());
                let p = pts.remove(k);
                busy.push(p);
                out[slot] = Some(p);
            }
        }
    } else {
        // «Как есть»: команд нет вовсе, все играющие — одиночки
        // (dogenerate.inc:1199-1201).
        singles.extend(0..slots.len());
    }
    // Остаток точек — одиночкам (dogenerate.inc:1204-1227).
    let mut remained: Vec<usize> = (0..points.len()).filter(|p| !busy.contains(p)).collect();
    for (i, &slot) in singles.iter().enumerate() {
        if remained.is_empty() {
            break;
        }
        reseed_rng(rng, seed, i as u32 + 9);
        let k = random_below_rng(rng, remained.len());
        out[slot] = Some(remained.remove(k));
    }
    out
}

/// Раздача точек игрокам, ветка «Союзники: как есть» (dogenerate.inc:1199-1227).
///
/// Перед КАЖДЫМ выбором ГПСЧ переустанавливается ключом матча и прокручивается
/// на `i+9` бросков (`for j:=0 to i+8 do RandomExt`, dogenerate.inc:1214-1215),
/// поэтому точка игрока `i` зависит только от сида и его номера в списке, а не
/// от истории случайности. Ветку `teams = nearby` считает
/// [`assign_points_with_teams`]: ей нужны команды и КООРДИНАТЫ точек, а этой
/// хватает их числа.
///
/// Возвращает индекс точки для каждого слота `slots` (None — точек не хватило).
pub fn assign_points(w: &mut World, seed: u64, slots: &[u8], points: usize) -> Vec<Option<usize>> {
    assign_points_with_teams(
        &mut w.rng,
        seed,
        slots,
        &[],
        // Координаты в этой ветке не читаются вовсе — важно только число точек.
        &vec![V2::ZERO; points],
        SPAWN_ALLIES_AS_IS,
    )
}

/// Та же раздача, но БЕЗ мира: функция от сида, числа слотов и числа точек.
///
/// Нужна генератору карты: кольцо 0 шахт и домашние лес с камнем оригинал
/// ставит ТОЛЬКО на точках, доставшихся игрокам (`CreateStartPoint` зовётся
/// из `RandomStartingPoints` для занятых точек, dogenerate.inc:1114, 1190,
/// 1223), а карта раскладывается до того, как появился `World`. Совпадение с
/// [`assign_points`] держится тестом `point_assignment_matches_the_world_path`:
/// вся раздача и так была функцией только этих трёх чисел — ГПСЧ мира перед
/// каждым выбором пересевается.
pub fn assign_points_from_seed(seed: u64, slots: usize, points: usize) -> Vec<Option<usize>> {
    let owners: Vec<u8> = (0..slots as u8).collect();
    assign_points_from_seed_with_teams(
        seed,
        &owners,
        &[],
        &vec![V2::ZERO; points],
        SPAWN_ALLIES_AS_IS,
    )
}

/// [`assign_points_with_teams`] БЕЗ мира — та же нужда, что у
/// [`assign_points_from_seed`]: генератор карты обязан знать, какие точки
/// достались игрокам, до того как появился [`World`]. Ветка «рядом» этого
/// требует особенно: она отдаёт команде точки, которых одиночная раздача
/// коснуться не могла.
pub fn assign_points_from_seed_with_teams(
    seed: u64,
    slots: &[u8],
    teams: &[u8],
    points: &[V2],
    spawn_allies: u8,
) -> Vec<Option<usize>> {
    let mut rng = Rng::new(seed);
    assign_points_with_teams(&mut rng, seed, slots, teams, points, spawn_allies)
}

// ---- Кольца шахт ----------------------------------------------------------

/// Код «Ресурсы: Случайно» — `gc_MaxResourceMinesCount = 3`
/// (dmscript.global:240), тег последнего пункта комбобокса
/// (showcustomgame.inc:219-232).
pub const RESOURCE_MINES_RANDOM: u8 = 3;

/// Разыграть «Ресурсы: Случайно» — `floor(RandomExt*3)`
/// (dogenerate.inc:1585-1587). В отличие от стартовых ресурсов, ЭТОТ бросок
/// в оригинале есть, и мы его повторяем.
///
/// Бросок сделан тем же сидом матча, что и всё остальное «Случайно» до
/// генерации; поток случайности оригинала мы всё равно не повторяем побитово
/// (`docs/spec/match-map.md` §6.2).
pub fn resolve_resource_mines(option: u8, seed: u64) -> u8 {
    if option < RESOURCE_MINES_RANDOM {
        return option;
    }
    let mut rng = Rng::new(seed ^ 0x4D49_4E45_5300_0000);
    random_below_rng(&mut rng, RESOURCE_MINES_RANDOM as usize) as u8
}

/// Сколько колец шахт заказывает опция «Ресурсы» (`dogenerate.inc:528-532`):
/// `0 → 3`, `1 → 4`, `2 → 5`. Сколько из них РЕАЛЬНО сработает, решает
/// таблица расстояний генератора: у неё четыре записи, пятое кольцо у
/// оригинала — `continue` в каждой ветке.
pub fn mine_rounds(minesdensity: u8) -> u32 {
    match minesdensity {
        0 => 3,
        1 => 4,
        _ => 5,
    }
}

// ---- «Случайно» в стартовых ресурсах --------------------------------------

/// Код опции «Стартовые ресурсы: Случайно» — `gc_MaxResourcesCount = 4`
/// (dmscript.global:239), тег последнего пункта комбобокса
/// (showcustomgame.inc:800).
pub const RESOURCE_START_RANDOM: u8 = 4;

/// Разыграть «Случайно» в стартовых ресурсах.
///
/// **ОТСТУПЛЕНИЕ ОТ ОРИГИНАЛА** (`coverage/improvements.ron`, `lobby-fixes`
/// п. 1; решение владельца 14.08 «чинить»). В оригинале пункт «Случайно»
/// НИЧЕГО не разыгрывает: `case gMap.settings.gen.resourcestart of 0,1,2 …
/// else 1000000` (initmapgen.inc:167-189) — четвёрка молча падает в ветку
/// `else` и даёт ту же казну, что «Миллионы». Ни одного броска на
/// `resourcestart` во всех скриптах нет (грепом: разыгрываются `terraintype`,
/// `relieftype`, `minesdensity`, `season` и нации — этой опции в списке нет).
///
/// У нас — честный бросок `floor(RandomExt*4)` по образцу соседних опций
/// (`floor(RandomExt*3)` для `minesdensity`, dogenerate.inc:1587), один на
/// партию, тем же сидом матча: значение получают все игроки одинаковое.
/// Значения вне 0..4 оригинал тоже кладёт в «Миллионы» — это сохранено.
pub fn resolve_resource_start(option: u8, seed: u64) -> u8 {
    if option != RESOURCE_START_RANDOM {
        return option;
    }
    let mut rng = Rng::new(seed);
    random_below_rng(&mut rng, RESOURCE_START_RANDOM as usize) as u8
}

// ---- Высадка --------------------------------------------------------------

/// Позиция крестьянина `i` набора по умолчанию БЕЗ джиттера
/// (dogenerate.inc:1262-1263):
/// ```text
/// px = pointx + (i div 3)*0.75 - ((18 div 3)*0.75)/2   // -2.25
/// pz = pointy + (i mod 3)*0.75 - ((18 mod 3)*0.75)/2   // -0, сетка съезжает вниз
/// ```
pub fn default_cell(point: V2, i: u32) -> V2 {
    let r = unit_step();
    let dx = Fx::from_num((DEFAULT_COUNT / DEFAULT_ROWS) as i32) * r / 2;
    let dz = Fx::from_num((DEFAULT_COUNT % DEFAULT_ROWS) as i32) * r / 2;
    V2::new(
        point.x + Fx::from_num(i / DEFAULT_ROWS) * r - dx,
        point.y + Fx::from_num(i % DEFAULT_ROWS) * r - dz,
    )
}

/// Вся сетка умолчания без джиттера — 18 позиций в порядке создания.
pub fn default_grid(point: V2) -> Vec<V2> {
    (0..DEFAULT_COUNT).map(|i| default_cell(point, i)).collect()
}

/// `(0.5-RandomExt)*radius` — один бросок.
fn jitter(w: &mut World, radius: Fx) -> Fx {
    (Fx::ONE / 2 - random_unit(w)) * radius
}

/// Крестьянин нации: ПЕРВЫЙ член ростера с `usage = gc_obj_usage_peasant`
/// (dogenerate.inc:1238-1249). Перебор идёт с id 1 — слот 0 это `null`.
pub fn peasant_class(classes: &[UnitClass], cid: u8) -> Option<u16> {
    let nation = data::nation::build(cid);
    nation.members.iter().skip(1).find_map(|m| {
        classgen::class_index(classes, &m.sid)
            .filter(|i| classes[*i as usize].usage == USAGE_PEASANT)
    })
}

/// Прототип символа маски: здание или юнит.
enum Proto {
    Unit(u16),
    Building(u16),
}

/// sid → класс ядра. Здания проверяются первыми: наборы ставят и то и другое,
/// а пространства имён у них не пересекаются (`misblg` — только здание).
fn proto_of(
    classes: &[UnitClass],
    buildings: &[BuildingClass],
    cid: u8,
    sid: &str,
) -> Option<Proto> {
    if let Some(i) = classgen::building_index_for(buildings, cid, sid) {
        return Some(Proto::Building(i));
    }
    classgen::class_index(classes, sid).map(Proto::Unit)
}

/// Символ легенды → sid прототипа (dogenerate.inc:355-359).
///
/// * `role > 0` — `_country_GetMemberIDByAIRole`: первый член нации с такой
///   ролью (country.script:360-372); нет такого — символ пропускается
///   (оригинал вызвал бы `CreateUnit` с id −1, см. спеку §5);
/// * иначе `basename` — `_unit_ConvertObjSIDToID`: имя вне ростера даёт слот
///   `null`, то есть тоже пропуск (unit.script:441-451).
fn sid_of_legend(cid: u8, legend: &Legend) -> Option<String> {
    let nation = data::nation::build(cid);
    if legend.role > 0 {
        return nation
            .members
            .iter()
            .find(|m| m.airole == legend.role)
            .map(|m| m.sid.clone());
    }
    if legend.basename.is_empty() {
        return None;
    }
    nation
        .is_member(&legend.basename)
        .then(|| legend.basename.clone())
}

/// `CreateUnit` (dogenerate.inc:80-125): два броска ГПСЧ, потом создание.
///
/// **Расхождение (сознательное).** Оригинал крутит вектор джиттера:
/// `dispx = (0.5-RandomExt)*dispradius`, затем `VectorRotateY(dispx, .., ..,
/// RandomExt*360)`. Тригонометрии в фикспойнте у нас нет, и точное совпадение
/// всё равно недостижимо (движковый `RandomExt` неизвестен, спека §6 п.2),
/// поэтому мы тратим ТЕ ЖЕ ДВА броска, но раскладываем их по осям:
/// смещение по каждой оси — `(0.5-RandomExt)*dispradius`. Границы совпадают
/// (|d| ≤ 0.165625 тайла по каждой оси), форма облака — квадрат вместо круга.
/// Разбор — `docs/design/f4-start-layout.md` §5.
///
/// Здание джиттер игнорирует, но броски всё равно тратятся: в оригинале они
/// сделаны ДО проверки `bbuilding` (dogenerate.inc:87-89).
fn create_unit(w: &mut World, owner: u8, cid: u8, sid: &str, x: Fx, z: Fx) {
    let proto = proto_of(&w.classes, &w.building_classes, cid, sid);
    let dx = jitter(w, disp_radius());
    let dz = jitter(w, disp_radius());
    match proto {
        // Здание набора: позиция снапится в центр полуклетки
        // (`floor(x*2)/2+0.25`, dogenerate.inc:94-95) — это и делает
        // `place_building_forced`; проверки места нет и в оригинале, а маски
        // ставят здания теснее нашего запаса. «Недостроенность» оригинала мы
        // не повторяем: на сервере она чинится в первом же тике
        // (спека §3.7, §6 п.6).
        Some(Proto::Building(class)) => {
            let pos = w.map.clamp(V2::new(x, z));
            w.place_building_forced(owner, class, pos);
        }
        Some(Proto::Unit(class)) => {
            let id = w.spawn(owner, class, V2::new(x + dx, z + dz));
            // Крен набора — `dir := -90` (dogenerate.inc:364), взгляд на +X.
            w.units[id.index as usize].facing = crate::rotate::unit_dir_from_roll(-90);
        }
        None => {}
    }
}

/// Набор по умолчанию: ровно 18 крестьян сеткой 6×3 и ни одного здания
/// (`CreateStartPointPeasants`, dogenerate.inc:1231-1281).
///
/// Крестьяне набора рождаются с креном 180° — `SetGameObjectRollAngleByHandle
/// (goHnd, 180)` (dogenerate.inc:1266) — то есть смотрят ЛИЦОМ К КАМЕРЕ,
/// `(0, +1)` в наших осях ([`crate::rotate::unit_dir_from_roll`]: у меша юнита
/// лицо по локальному −Z, поэтому крен пересчитывается со сдвигом 90°).
/// У наборов 1..13 крен −90° (dogenerate.inc:364) — там взгляд на +X
/// (`sim.object-direction`, спека §3.6/§4.3).
pub fn deploy_default(w: &mut World, owner: u8, point: V2) {
    let cid = w.player(owner).nation;
    let Some(class) = peasant_class(&w.classes, cid) else {
        return;
    };
    let facing = crate::rotate::unit_dir_from_roll(180);
    for i in 0..DEFAULT_COUNT {
        let base = default_cell(point, i);
        // Порядок бросков как в оригинале: сначала X, потом Z.
        let dx = jitter(w, default_jitter_radius());
        let dz = jitter(w, default_jitter_radius());
        let id = w.spawn(owner, class, V2::new(base.x + dx, base.y + dz));
        w.units[id.index as usize].facing = facing;
    }
}

/// Набор 1..13: разбор ASCII-маски (`CreateUniqueStartingUnits`,
/// dogenerate.inc:318-383).
///
/// Геометрия (dogenerate.inc:331-332, 362-363):
/// ```text
/// lx = startx - maskwidth *0.75/2      ty = starty - maskheight*0.75/2
/// x  = lx + n*0.75  (n с ЕДИНИЦЫ)      z  = ty + m*0.75  (m с нуля)
/// ```
/// Асимметрия `n`/`m` — поведение оригинала: картинка сдвинута вправо на одну
/// клетку относительно честного центрирования.
pub fn deploy_set(w: &mut World, owner: u8, point: V2, set: &StartSet) {
    let cid = w.player(owner).nation;
    let step = unit_step();
    let groups: Vec<SetGroup> = set.groups_for(cid).cloned().collect();
    for g in groups {
        let mask_h = g.mask.len();
        let mask_w = g.mask.iter().map(|r| r.chars().count()).max().unwrap_or(0);
        if mask_h == 0 || mask_w == 0 {
            continue;
        }
        let lx = point.x - Fx::from_num(mask_w as i64) * step / 2;
        let ty = point.y - Fx::from_num(mask_h as i64) * step / 2;
        for (m, row) in g.mask.iter().enumerate() {
            for (col, ch) in row.chars().enumerate() {
                if ch == '.' || ch == ' ' {
                    continue;
                }
                // Первое совпадение в легенде (dogenerate.inc:342-347).
                let Some(legend) = g.legends.iter().find(|l| l.key == ch) else {
                    continue;
                };
                let country = legend.cid.unwrap_or(cid);
                let Some(sid) = sid_of_legend(country, legend) else {
                    continue;
                };
                let n = col as i64 + 1;
                let x = lx + Fx::from_num(n) * step;
                let z = ty + Fx::from_num(m as i64) * step;
                create_unit(w, owner, country, &sid, x, z);
            }
        }
    }
}

/// Кто за слотом: бот или человек (`gMap.players[i].bai`, initmapgen.inc:131).
///
/// Боту достаётся его уровень из лобби, человеку — сложность матча
/// ([`World::difficulty`], решение владельца 2026-08-12 «живому игроку normal»).
///
/// **Здесь ИИ ВКЛЮЧАЕТСЯ, а не просто помечается.** Это первый в истории
/// вызывающий [`World::set_bot`] (до задачи П23 у метода не было ни одного), а
/// заход ИИ гейтится ровно этим флагом: `is_bot() && in_game()` при
/// `stage == Running` ([`crate::ai::run`], фаза [`World::step`]). Настоящая
/// партия объявляется тут же ([`MatchStart::sandbox`] = false), поэтому
/// слот-бот со следующего тика нанимает юнитов и собирает армии. Оставлять ли
/// это — вопрос владельцу (`docs/port/questions.md`, оборот П23); отключается
/// одной строкой в клиенте (`lobby::to_host_args`, `bot: None`).
///
/// **Расхождение с оригиналом.** Там человек получает не свою настройку, а
/// `maxpldifficulty = Max(easy, максимум aidifficulty по СУЩЕСТВУЮЩИМ слотам)`
/// (initmapgen.inc:133, misc.script:3978-3985): один «невозможный» бот поднял
/// бы порог голода и людям. Мы этого не делаем — иначе решение владельца о
/// `normal` перестало бы что-либо значить в партии с ботом. Вопрос владельцу —
/// `docs/port/questions.md`.
fn apply_bots(w: &mut World, start: &MatchStart) {
    for (i, owner) in start.slots.iter().enumerate() {
        let level = start.bots.get(i).copied().flatten();
        w.set_bot(*owner, level.is_some());
        let difficulty = match level {
            Some(level) => i8::try_from(level).unwrap_or(i8::MAX),
            None => w.difficulty(),
        };
        w.set_player_difficulty(*owner, difficulty);
    }
}

fn apply_century(w: &mut World, slots: &[u8], option: Century18) {
    if option == Century18::Default {
        return;
    }
    // В сценариях без каталога доступна только служебная отметка своей нации.
    if w.upgrade_defs.is_empty() {
        if option == Century18::No {
            return;
        }
        for &owner in slots {
            let Some(csid) = data::nation::sid_by_cid(w.player(owner).nation) else {
                continue;
            };
            // bhave18century (country.script:3435).
            if !matches!(csid, "ukr" | "tur" | "alg" | "sco") {
                w.set_upgrade_done(owner, &format!("{csid}cen.1"));
            }
        }
        return;
    }

    // player.script:2616–2637, dmscript.global:97,120. Обе ветки охватывают
    // все страны и всех игроков, включая незанятые слоты.
    for (cid, csid) in data::nation::COUNTRY_SIDS.iter().enumerate() {
        let sid = format!("{csid}cen.1");
        let Some(def) = crate::upgrade::def_index(&w.upgrade_defs, cid as u8, &sid) else {
            continue;
        };
        if option == Century18::No {
            // player.script:2626–2630. Начальный enabled общий для всех
            // игроков, а включение по связи хранится отдельно у каждого.
            w.upgrade_defs[def as usize].enabled = false;
            for owner in 0..crate::world::MAX_PLAYERS as u8 {
                w.player_mut(owner).enabled.retain(|&id| id != def);
            }
        } else {
            for owner in 0..crate::world::MAX_PLAYERS as u8 {
                crate::upgrade::apply(w, None, owner, def);
            }
        }
    }
}

/// Опции лобби до первого тика (player.script:2611-2662).
fn apply_map_settings(w: &mut World, slots: &[u8], century18: Century18) {
    apply_century(w, slots, century18);
    for owner in slots {
        let cid = w.player(*owner).nation;
        // `gc_mapsettings_balloon_with`: `_player_ApplyUpgrade(plHnd, 0, cid,
        // ind, False)` — полное применение без цены и без объекта
        // (player.script:2651-2656). Индекс ищется ПО ТИПУ, и `if (ind>0)`
        // отсекает нации без шара (Турция, Алжир).
        if w.balloon_option() == crate::upgrade::balloon::WITH {
            if let Some(def) =
                crate::upgrade::def_by_type(&w.upgrade_defs, cid, crate::upgrade::upg_type::BALLOON)
            {
                crate::upgrade::apply(w, None, *owner, def);
            }
        }
    }
}

/// Поднять партию: опции лобби → раздача точек → высадка наборов.
///
/// Порядок и пересевы — по оригиналу: `RandomStartingPoints`
/// (dogenerate.inc:1615) идёт до генерации ландшафта, а перед самой высадкой
/// стоит ещё один `SetRandomKey(randkey1)` (dogenerate.inc:1909), поэтому
/// поток случайности высадки не зависит от всего, что генератор нарисовал
/// между этими двумя точками (леса, шахты, рельеф) — и от того, что мы этого
/// пока не рисуем.
pub fn deploy(w: &mut World, seed: u64, start: &MatchStart) {
    // Объявляем ПАРТИЮ до высадки: `gMap.players[i].bexists := True` и
    // `gamestage := started` оригинал ставит там же, где расставляет стороны
    // и высаживает наборы (initmapgen.inc:102, 134, 266-267). Без этого мир
    // остался бы песочницей, где рамки матча нет вовсе (см.
    // [`crate::victory`]): именно так живёт весь корпус золотых реплеев, у
    // которых `Replay::start = None`.
    //
    // ПЕСОЧНИЦА редактора ([`MatchStart::sandbox`]) партию НЕ объявляет: опции
    // лобби ей нужны (тот же «18 век»), а рамка матча — нет, иначе тик живости
    // объявил бы игрока с нулевым населением проигравшим и снёс бы всё, что он
    // расставил. Это и есть «явный режим матча»: старт партии отделён от
    // применения настроек.
    if !start.sandbox {
        w.start_match(&start.slots);
    }
    // Палитра редактора расставляет БЕСПЛАТНО (`editor-parity.md` §5):
    // флаг живёт в мире, значит едет в снапшоте и в state-hash.
    w.set_sandbox(start.sandbox);
    // Кто человек, а кто бот, объявляется ДО расстановки — как в оригинале,
    // где `gMap.players[i].bai` разбирается там же, где нации и команды
    // (initmapgen.inc:129-134), то есть до `CreateStartPointPeasants`.
    apply_bots(w, start);
    apply_map_settings(w, &start.slots, start.century18);
    if start.points.is_empty() || start.slots.is_empty() {
        return;
    }
    // Раздача точек: сперва кластеры команд, потом одиночки
    // (`RandomStartingPoints`, dogenerate.inc:1124-1227).
    let assign = assign_points_with_teams(
        &mut w.rng,
        seed,
        &start.slots,
        &start.teams,
        &start.points,
        start.spawn_allies,
    );
    // Территории мирного времени (`FillOwnerMap(spcount)`, dogenerate.inc:2062):
    // сеются от ВСЕХ стартовых точек сразу после раздачи и ДО высадки — как в
    // оригинале, где `FillOwnerMap` идёт последней строкой генерации, но от
    // `arrStartPosBusy`, посчитанного `RandomStartingPoints`. Точка, никому не
    // доставшаяся, сеет ничейную зону ([`crate::territory::NOBODY`]).
    let mut busy = vec![crate::territory::NOBODY; start.points.len()];
    for (i, owner) in start.slots.iter().enumerate() {
        if let Some(Some(pi)) = assign.get(i).copied() {
            if let Some(slot) = busy.get_mut(pi) {
                *slot = *owner as i8;
            }
        }
    }
    let seeds: Vec<(V2, i8)> = start
        .points
        .iter()
        .copied()
        .zip(busy.iter().copied())
        .collect();
    w.fill_territory(&seeds);
    reseed(w, seed, 0);
    // Слоты обходятся по возрастанию (dogenerate.inc:1914).
    for (i, owner) in start.slots.iter().enumerate() {
        let Some(Some(pi)) = assign.get(i).copied() else {
            continue;
        };
        let point = start.points[pi];
        // Развилку решает ОПЦИЯ, а не наличие набора:
        // `if (startingunits > default) then CreateUniqueStartingUnits else
        // CreateStartPointPeasants` (dogenerate.inc:1918-1921). Поэтому при
        // ненулевой опции и ненайденной записи не высаживается НИЧЕГО — ровно
        // как в оригинале, где цикл по записям не нашёл бы совпадения.
        match (start.setting > 0, &start.set) {
            (false, _) => deploy_default(w, *owner, point),
            (true, Some(set)) => deploy_set(w, *owner, point, set),
            (true, None) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- Кластер команды (`GenerateTeamStartingPoints`) --------------------

    /// Две далёкие четвёрки точек: «свой» кластер и «чужой» на другом краю
    /// карты. Сторона квадрата 10, диагональ ≈ 14.14, между кластерами ≈ 99.
    fn two_clusters() -> Vec<V2> {
        vec![
            V2::from_int(10, 10),
            V2::from_int(20, 10),
            V2::from_int(10, 20),
            V2::from_int(20, 20),
            V2::from_int(80, 80),
            V2::from_int(90, 80),
            V2::from_int(80, 90),
            V2::from_int(90, 90),
        ]
    }

    /// Второй точкой команды берётся БЛИЖАЙШАЯ свободная к первой
    /// (dogenerate.inc:1040-1055): пара всегда внутри одного кластера, а не
    /// через всю карту.
    #[test]
    fn team_cluster_takes_the_nearest_free_point() {
        let pts = two_clusters();
        for seed in 0..64u64 {
            let mut rng = Rng::new(seed);
            let got = team_starting_points(&mut rng, 2, &[], &pts);
            assert_eq!(got.len(), 2, "сид {seed}: команда без пары");
            let d = (pts[got[0]] - pts[got[1]]).len();
            // Ближайшая к любому углу квадрата — сторона (10), а не
            // диагональ (14.14) и тем более не чужой кластер (~99).
            assert_eq!(d, Fx::from_num(10), "сид {seed}: взята не ближайшая");
        }
    }

    /// Голосование: тройке достаётся точка, которую назвали БОЛЬШЕ раз
    /// (dogenerate.inc:1074-1080). Три угла одного квадрата — и четвёртый
    /// угол собирает два голоса против одного у любой чужой точки.
    #[test]
    fn team_cluster_prefers_the_point_named_twice() {
        let pts = two_clusters();
        for seed in 0..64u64 {
            let mut rng = Rng::new(seed);
            let got = team_starting_points(&mut rng, 4, &[], &pts);
            assert_eq!(got.len(), 4);
            let mut sorted = got.clone();
            sorted.sort_unstable();
            assert!(
                sorted == vec![0, 1, 2, 3] || sorted == vec![4, 5, 6, 7],
                "сид {seed}: команда разъехалась по двум кластерам: {got:?}"
            );
        }
    }

    /// Ничья по числу голосов решается МЕНЬШЕЙ суммой расстояний
    /// (dogenerate.inc:1082-1083).
    ///
    /// Раскладка: `P0(0,0)`, `P1(10,0)`, `A(0,3)`, `B(10,5)`. Начав с `P0`,
    /// кластер берёт `A` (3 против 10 и 11.18), а на третьем шаге голоса
    /// делятся: `P0` зовёт `P1` (10), `A` зовёт `B` (10.198). По одному
    /// голосу у каждого — побеждает `P1` с суммой 10.
    #[test]
    fn team_cluster_breaks_ties_by_total_distance() {
        let pts = vec![
            V2::from_int(0, 0),
            V2::from_int(10, 0),
            V2::from_int(0, 3),
            V2::from_int(10, 5),
        ];
        // Числа ничьей — из самой раскладки, а не «по памяти».
        assert_eq!((pts[0] - pts[1]).len(), Fx::from_num(10));
        assert!((pts[2] - pts[3]).len() > Fx::from_num(10));
        let mut checked = false;
        for seed in 0..256u64 {
            let mut rng = Rng::new(seed);
            let got = team_starting_points(&mut rng, 3, &[], &pts);
            if got[0] != 0 {
                continue;
            }
            assert_eq!(
                got,
                vec![0, 2, 1],
                "сид {seed}: ничья решена не меньшей суммой расстояний"
            );
            checked = true;
        }
        assert!(checked, "ни один сид не начал кластер с P0 — тест пуст");
    }

    /// Занятые предыдущей командой точки не рассматриваются вовсе
    /// (`pointsbusy`, dogenerate.inc:1016, 1042).
    #[test]
    fn team_cluster_never_touches_busy_points() {
        let pts = two_clusters();
        for seed in 0..64u64 {
            let mut rng = Rng::new(seed);
            let got = team_starting_points(&mut rng, 3, &[0, 1, 2], &pts);
            assert_eq!(got.len(), 3);
            for p in &got {
                assert!(*p >= 3, "сид {seed}: взята занятая точка {p}");
            }
        }
    }

    /// Точек больше, чем помещается в `arrStartPos` (dogenerate.inc:486):
    /// команда выбирает только из первых восьми.
    #[test]
    fn team_cluster_stops_at_eight_points() {
        let mut pts = two_clusters();
        pts.push(V2::from_int(50, 50));
        pts.push(V2::from_int(52, 50));
        for seed in 0..64u64 {
            let mut rng = Rng::new(seed);
            let got = team_starting_points(&mut rng, 2, &[], &pts);
            for p in &got {
                assert!(
                    *p < MAX_START_POINTS,
                    "сид {seed}: точка {p} вне arrStartPos"
                );
            }
        }
    }

    #[test]
    fn default_grid_is_six_by_three_with_shift() {
        let p = V2::from_int(40, 40);
        let g = default_grid(p);
        assert_eq!(g.len(), 18);
        // Первый: x = 40 - 2.25, z = 40 - 0.
        assert_eq!(g[0], V2::new(Fx::from_num(40) - unit_step() * 3, p.y));
        // i=2 — третья строка первого столбца.
        assert_eq!(g[2].y, p.y + unit_step() * 2);
        // i=3 — второй столбец, первая строка.
        assert_eq!(g[3].x, g[0].x + unit_step());
        assert_eq!(g[3].y, p.y);
        // Последний (i=17): шестой столбец, третья строка.
        assert_eq!(g[17].x, g[0].x + unit_step() * 5);
        assert_eq!(g[17].y, p.y + unit_step() * 2);
    }

    #[test]
    fn base_resources_by_option() {
        assert_eq!(base_resources(0), [1_000; NUM_RESOURCES]);
        assert_eq!(base_resources(1), [4_000; NUM_RESOURCES]);
        assert_eq!(base_resources(2), [5_000; NUM_RESOURCES]);
        assert_eq!(base_resources(3), [1_000_000; NUM_RESOURCES]);
        // «Случайно» (4) сюда уже не доходит — его разыгрывает
        // `resolve_resource_start`; мусор по-прежнему падает в миллионы.
        assert_eq!(base_resources(4), [1_000_000; NUM_RESOURCES]);
        assert_eq!(base_resources(9), [1_000_000; NUM_RESOURCES]);
    }

    /// «Стартовые ресурсы: Случайно» ЧЕСТНО бросает наш `Rng`
    /// (`improvements.ron`, `lobby-fixes` п. 1): при разных сидах выпадают
    /// разные варианты, при одном сиде — один и тот же, и все четыре
    /// значения достижимы. У оригинала здесь была константа «Миллионы».
    #[test]
    fn random_start_resources_are_actually_rolled() {
        let seen: std::collections::BTreeSet<u8> = (0..200u64)
            .map(|s| resolve_resource_start(RESOURCE_START_RANDOM, s))
            .collect();
        assert_eq!(
            seen,
            [0u8, 1, 2, 3].into_iter().collect(),
            "должны выпадать все четыре набора, и ни одного лишнего"
        );
        assert_eq!(
            resolve_resource_start(RESOURCE_START_RANDOM, 7),
            resolve_resource_start(RESOURCE_START_RANDOM, 7),
            "бросок обязан быть функцией сида"
        );
        // Не «Случайно» — опция проходит насквозь.
        for opt in [0u8, 1, 2, 3] {
            assert_eq!(resolve_resource_start(opt, 12345), opt);
        }
        // И казна получается не миллионами: при сиде, давшем 0, — 1000.
        let s = (0..200u64)
            .find(|s| resolve_resource_start(RESOURCE_START_RANDOM, *s) == 0)
            .expect("сид с исходом «Обычные» найдётся");
        let opt = resolve_resource_start(RESOURCE_START_RANDOM, s);
        assert_eq!(base_resources(opt), [1_000; NUM_RESOURCES]);
    }

    /// «Ресурсы: Случайно» (`minesdensity = 3`) — бросок `floor(RandomExt*3)`,
    /// он ЕСТЬ и в оригинале (dogenerate.inc:1587). Число колец по таблице
    /// `:528-532`.
    #[test]
    fn random_mines_density_and_rounds() {
        let seen: std::collections::BTreeSet<u8> = (0..200u64)
            .map(|s| resolve_resource_mines(RESOURCE_MINES_RANDOM, s))
            .collect();
        assert_eq!(seen, [0u8, 1, 2].into_iter().collect());
        for opt in [0u8, 1, 2] {
            assert_eq!(resolve_resource_mines(opt, 5), opt);
        }
        assert_eq!((mine_rounds(0), mine_rounds(1), mine_rounds(2)), (3, 4, 5));
    }

    /// «Тип карты: Случайно» (тег 9) разыгрывает ЯДРО: `floor(RandomExt*9)`
    /// (dogenerate.inc:1556-1557). Достижимы все девять папок, бросок —
    /// функция сида, обычные теги проходят насквозь.
    #[test]
    fn random_terrain_type_is_rolled_by_the_core() {
        let seen: std::collections::BTreeSet<u8> = (0..400u64)
            .map(|s| resolve_terrain_type(TERRAIN_TYPE_RANDOM, s))
            .collect();
        assert_eq!(
            seen,
            (0u8..9).collect(),
            "должны выпадать все девять типов, и ни одного лишнего"
        );
        for opt in 0u8..9 {
            assert_eq!(resolve_terrain_type(opt, 12345), opt);
        }
        assert_eq!(
            resolve_terrain_type(TERRAIN_TYPE_RANDOM, 7),
            resolve_terrain_type(TERRAIN_TYPE_RANDOM, 7)
        );
        // Тег больше «Случайно» оригинал тоже считает случайным
        // (`terraintype > count-1`, :1556).
        assert_eq!(
            resolve_terrain_type(200, 7),
            resolve_terrain_type(TERRAIN_TYPE_RANDOM, 7)
        );
    }

    /// «Вид рельефа: Случайно» (тег 5) — `floor(RandomExt*5)`
    /// (dogenerate.inc:1621-1622).
    #[test]
    fn random_relief_type_is_rolled_by_the_core() {
        let seen: std::collections::BTreeSet<u8> = (0..400u64)
            .map(|s| resolve_relief_type(RELIEF_TYPE_RANDOM, s))
            .collect();
        assert_eq!(seen, (0u8..5).collect());
        for opt in 0u8..5 {
            assert_eq!(resolve_relief_type(opt, 999), opt);
        }
    }

    /// «Сезон: Случайно» (отрицательный тег) — броски donewgame.inc:99-127.
    /// Без DLC всегда лето; с одним DLC доступны два исхода, с обоими — три.
    #[test]
    fn random_season_follows_the_dlcs() {
        use data::nation::dlc;
        let roll = |dlcs: u8| -> std::collections::BTreeSet<i8> {
            (0..400u64)
                .map(|s| resolve_season(SEASON_RANDOM, dlcs, s))
                .collect()
        };
        assert_eq!(
            roll(0),
            [SEASON_SUMMER].into_iter().collect(),
            "без DLC — лето"
        );
        assert_eq!(
            roll(dlc::DLC2),
            [SEASON_SUMMER, SEASON_WINTER].into_iter().collect(),
            "DLC2 — лето или зима"
        );
        assert_eq!(
            roll(dlc::DLC3),
            [SEASON_SUMMER, SEASON_DESERT].into_iter().collect(),
            "DLC3 — лето или пустыня"
        );
        assert_eq!(
            roll(dlc::DELUXE),
            [SEASON_SUMMER, SEASON_WINTER, SEASON_DESERT]
                .into_iter()
                .collect(),
            "Deluxe открывает оба сезона"
        );
        // Выбранный сезон проходит насквозь и не зависит от DLC.
        for opt in [SEASON_SUMMER, SEASON_WINTER, SEASON_DESERT] {
            assert_eq!(resolve_season(opt, 0, 5), opt);
        }
    }

    /// Распределение сезонов НЕ равномерное: оригинал тратит два независимых
    /// броска (`>0.66`, затем `>0.33`, donewgame.inc:101-107), отчего
    /// P(лето) = 0.34, P(зима) = 0.66·0.67 = 0.4422, P(пустыня) = 0.66·0.33 =
    /// 0.2178.
    ///
    /// Доли задают ПОРОГИ, а не генератор, поэтому сверяются они честными
    /// числами, а не «порядком мод»: `|p − теория| < 0.02` на 3000 сидах
    /// (σ ≈ 0.009 для самой размазанной доли, то есть допуск чуть больше 2σ —
    /// сдвиг любого из двух порогов на 0.03 тест валит). Порядок
    /// «зима > лето > пустыня» проверяется отдельной строкой: это подпись
    /// именно ДВУХбросковой схемы — при одном броске с равными третями
    /// порядок сломался бы, а доли остались бы близки только у леты.
    #[test]
    fn three_season_roll_matches_the_two_roll_shares() {
        const N: u32 = 3_000;
        let mut count = [0u32; 4];
        for s in 0..u64::from(N) {
            let season = resolve_season(SEASON_RANDOM, data::nation::dlc::DELUXE, s);
            count[season as usize] += 1;
        }
        let (summer, winter, desert) = (count[0], count[2], count[3]);
        assert_eq!(summer + winter + desert, N, "иных исходов быть не должно");
        // Доли считаем в целых промилле: во float в ядре нельзя, а точности
        // 1/1000 хватает на допуск 0.02.
        let per_mille = |c: u32| i64::from(c) * 1000 / i64::from(N);
        for (name, got, want) in [
            ("лето", per_mille(summer), 340),
            ("зима", per_mille(winter), 442),
            ("пустыня", per_mille(desert), 218),
        ] {
            assert!(
                (got - want).abs() < 20,
                "{name}: доля {got}‰ против теоретических {want}‰ — \
                 сдвинулся порог броска (donewgame.inc:101-104)"
            );
        }
        assert!(
            winter > summer && summer > desert,
            "ожидался порядок зима > лето > пустыня, получено {winter}/{summer}/{desert}"
        );
    }

    /// Все ПЯТЬ «Случайно» разыгрываются одним вызовом и не путаются
    /// значениями друг друга.
    #[test]
    fn resolve_rolls_every_random_tag() {
        let raw = MapOptions {
            season: SEASON_RANDOM,
            terrain_type: TERRAIN_TYPE_RANDOM,
            relief_type: RELIEF_TYPE_RANDOM,
            resource_mines: RESOURCE_MINES_RANDOM,
            resource_start: RESOURCE_START_RANDOM,
        };
        for seed in [1u64, 7, 42, 1000] {
            let out = raw.resolve(data::nation::dlc::DELUXE, seed);
            assert!(out.terrain_type < TERRAIN_TYPE_RANDOM);
            assert!(out.relief_type < RELIEF_TYPE_RANDOM);
            assert!(out.resource_mines < RESOURCE_MINES_RANDOM);
            assert!(out.resource_start < RESOURCE_START_RANDOM);
            assert!(matches!(
                out.season,
                SEASON_SUMMER | SEASON_WINTER | SEASON_DESERT
            ));
            assert_eq!(out, raw.resolve(data::nation::dlc::DELUXE, seed));
            // Уже разыгранное значение неподвижно — второй проход ничего не
            // меняет (важно: реплей поднимается из УЖЕ разыгранных опций).
            assert_eq!(out, out.resolve(data::nation::dlc::DELUXE, seed));
        }
    }

    /// Флаг бота и его уровень доезжают до мира: слот становится ботом, а его
    /// сложность — уровнем из лобби (initmapgen.inc:131-133). Человеку
    /// достаётся сложность матча.
    #[test]
    fn bots_reach_the_world_with_their_level() {
        let mut w = crate::scenario::sandbox(0, 1).world();
        w.set_difficulty(1);
        let start = MatchStart {
            points: Vec::new(),
            slots: vec![0, 1, 2],
            bots: vec![None, Some(4), Some(0)],
            colors: Vec::new(),
            // Раздача точек: команд нет, «Союзники: как есть».
            teams: Vec::new(),
            spawn_allies: SPAWN_ALLIES_AS_IS,
            setting: 0,
            set: None,
            century18: crate::start::Century18::Default,
            sandbox: false,
        };
        deploy(&mut w, 1, &start);
        assert!(!w.is_bot(0), "слот 0 — человек");
        assert!(w.is_bot(1) && w.is_bot(2), "слоты 1 и 2 — боты");
        assert_eq!(w.player(0).difficulty(), 1, "человеку — сложность матча");
        assert_eq!(w.player(1).difficulty(), 4, "«Невозможный»");
        assert_eq!(w.player(2).difficulty(), 0, "«Лёгкий»");
        // Короткий список = «все оставшиеся люди» (старые реплеи).
        let mut w2 = crate::scenario::sandbox(0, 1).world();
        deploy(
            &mut w2,
            1,
            &MatchStart {
                bots: Vec::new(),
                colors: Vec::new(),
                ..start
            },
        );
        assert!(!w2.is_bot(0) && !w2.is_bot(1) && !w2.is_bot(2));
        assert_eq!(w2.player(1).difficulty(), w2.difficulty());
    }

    /// `FillOwnerMap(spcount)` (dogenerate.inc:2062) сеется ПОДЪЁМОМ ПАРТИИ:
    /// после [`deploy`] у каждой стартовой точки своя ячейка, у занятой —
    /// владелец-слот, у лишней — [`crate::territory::NOBODY`], а вся карта
    /// разобрана волной.
    #[test]
    fn deploy_seeds_the_owner_map() {
        let mut w = crate::scenario::sandbox(0, 1).world();
        // Точки: две по краям карты и одна лишняя — слотов всего два.
        let start = MatchStart {
            points: vec![
                V2::from_int(6, 22),
                V2::from_int(42, 22),
                V2::from_int(24, 44),
            ],
            slots: vec![0, 1],
            bots: Vec::new(),
            colors: Vec::new(),
            // Раздача точек: команд нет, «Союзники: как есть».
            teams: Vec::new(),
            spawn_allies: SPAWN_ALLIES_AS_IS,
            setting: 0,
            set: None,
            century18: crate::start::Century18::Default,
            sandbox: false,
        };
        deploy(&mut w, 1, &start);
        let t = w.territory();
        assert!(!t.is_empty(), "сетка засеяна");
        // Каждая точка получила своего владельца; какие именно слоты куда
        // попали, решает раздача (`assign_points`), поэтому сверяем множество.
        let owners: Vec<Option<i8>> = start.points.iter().map(|p| t.owner_at(*p)).collect();
        let mut seen: Vec<i8> = owners.iter().flatten().copied().collect();
        seen.sort_unstable();
        assert_eq!(
            seen,
            vec![crate::territory::NOBODY, 0, 1],
            "две занятые точки и одна ничейная"
        );
        // Волна разобрала всю карту: ничейных «дыр» вне зоны лишней точки нет.
        assert!(t.owner_at(V2::from_int(1, 1)).is_some());
        assert!(t.owner_at(V2::from_int(46, 46)).is_some());
    }

    /// Раздача точек без мира совпадает с раздачей через мир: обе — функция
    /// сида, числа слотов и числа точек.
    #[test]
    fn point_assignment_matches_the_world_path() {
        for seed in [1u64, 42, 9_999] {
            for points in [2usize, 4, 8] {
                for slots in 1..=4usize {
                    let list: Vec<u8> = (0..slots as u8).collect();
                    let mut w = crate::scenario::sandbox(0, seed).world();
                    let via_world = assign_points(&mut w, seed, &list, points);
                    let pure = assign_points_from_seed(seed, slots, points);
                    assert_eq!(
                        via_world, pure,
                        "сид {seed}, {slots} слотов, {points} точек"
                    );
                }
            }
        }
    }

    #[test]
    fn point_to_world_scales_pixels_to_tiles() {
        let map = Map::open(320, 320);
        assert_eq!(point_to_world(0, 0, (320, 320), &map), V2::ZERO);
        assert_eq!(
            point_to_world(160, 80, (320, 320), &map),
            V2::from_int(160, 80)
        );
        // Карта вдвое меньше битмапа — координаты делятся пополам.
        let small = Map::open(160, 160);
        assert_eq!(
            point_to_world(160, 80, (320, 320), &small),
            V2::from_int(80, 40)
        );
    }

    /// Цвет игрока переживает ЗАПИСЬ матча: он едет в [`MatchStart`] и
    /// возвращается из байтов реплея тем же. У оригинала цвет так же лежит в
    /// сейве (`gMap.players[i].color`), и после полной загрузки по нему
    /// перекрашиваются все объекты (onloadfull.inc:28).
    #[test]
    fn colors_survive_the_replay_round_trip() {
        let mut r = crate::scenario::sandbox(0, 1);
        {
            let start = r.start.as_mut().expect("у песочницы есть настройка старта");
            start.slots = vec![0, 1, 2];
            start.colors = vec![7, 0, 12];
        }
        let bytes = r.encode().expect("кодек реплея");
        let back = crate::Replay::decode(&bytes).expect("декод реплея");
        let start = back.start.expect("настройка старта на месте");
        assert_eq!(start.colors, vec![7, 0, 12], "цвет доехал в записи");
        assert_eq!(start.color_at(0), 7);
        assert_eq!(start.color_at(2), 12);
    }

    /// Запись, снятая ДО этого поля, цвета не знает: список короче `slots` (в
    /// том числе пустой) даёт умолчание оригинала — `mapplayer.color := ind`
    /// (map.script:123), а наёмнику `gc_MaxColorCount-1 = 12` (:136-137,
    /// dmscript.global:121).
    #[test]
    fn a_short_color_list_falls_back_to_the_original_default() {
        let start = MatchStart {
            slots: vec![0, 3, MERCENARY_SIDE],
            colors: Vec::new(),
            ..MatchStart::default()
        };
        assert_eq!(start.color_at(0), 0);
        assert_eq!(start.color_at(1), 3, "цвет = номер стороны, а не слота");
        assert_eq!(start.color_at(2), 12, "наёмник всегда коричневый");
        // Частичный список: записанное берётся, остальное — умолчание.
        let partial = MatchStart {
            colors: vec![9],
            ..start
        };
        assert_eq!(partial.color_at(0), 9);
        assert_eq!(partial.color_at(1), 3);
        assert_eq!(partial.color_at(2), 12);
    }

    /// Цвет — ОПИСАНИЕ партии, а не состояние симуляции: в [`crate::World`] его
    /// нет, поэтому две одинаковые партии с разными цветами дают один и тот же
    /// state-hash. Если этот тест когда-нибудь покраснеет — цвет утёк в ядро.
    #[test]
    fn color_never_reaches_the_state_hash() {
        let run = |colors: Vec<u8>| {
            let mut w = crate::scenario::sandbox(0, 1).world();
            let start = MatchStart {
                points: vec![V2::from_int(12, 12), V2::from_int(36, 36)],
                slots: vec![0, 1],
                colors,
                ..MatchStart::default()
            };
            deploy(&mut w, 1, &start);
            crate::snapshot::state_hash(&w)
        };
        assert_eq!(
            run(Vec::new()),
            run(vec![7, 12]),
            "цвет игрока в state-hash не входит"
        );
    }
}
