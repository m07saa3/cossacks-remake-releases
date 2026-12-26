//! ИИ противника в скирмише (`sim.ai-skirmish`) — ЧЕСТНЫЙ СРЕЗ.
//!
//! # Решение владельца: ИИ ВНУТРИ сима
//!
//! У оригинала `ProgressWarAI` не помечен `LanClientExecute` и на клиентах не
//! исполняется, а `ProgressEconomicAI` под `bprocess` крутится только ради
//! панели советника (спека `ai-skirmish.md` §3.5). У нас — решение владельца
//! (`coverage/improvements.ron`, `ai-inside-sim`): ИИ считается ВНУТРИ ядра на
//! всех узлах, детерминированно, от [`World::rng`]. Всё состояние ИИ —
//! [`AiState`] в [`crate::player::PlayerState`], значит в снапшоте и state-hash.
//!
//! # Что сделано (срез)
//!
//! * **Такт**: заход раз в [`AI_PERIOD`] = 48 тиков (2.4 с, `gc_global_TimeProgressAI`,
//!   спека §3.1), с фазовым сдвигом по слоту `tick % 48 == (pl*4) % 48` —
//!   замена недетерминированного «кто первый занял игровое время» (§8, §9.1).
//! * **Экономика (эконом-бутстрап)**: [`economic`] уходит в [`crate::ai_eco`] —
//!   инициализация центра, эры, лестница застройки (строка 1), очередь идей
//!   LIFO, 12 стройплощадок, зов крестьян на стройку, стартовый разгон
//!   крестьян и раскладка свободных на дерево. Подробности и долги — в шапке
//!   того модуля.
//! * **Найм армии**: [`hire_army`] нанимает пехоту до [`ARMY_UNIT_CAP`] через
//!   [`crate::production::produce`] (та же точка, что клик игрока). Здание само
//!   решает, что оно производит (`produces`), поэтому ИИ передаёт ВСЕ свои
//!   здания, а найм ложится на пригодные.
//! * **Военный (минимальный)**: [`military`] собирает свободных сухопутных
//!   бойцов по типу армии (`army_type_by_usage`), при достижении
//!   `ARMY_MIN_COUNT[type]` формирует ОДНУ армию за заход (`_ai_SmartGamer`,
//!   §5.2) и шлёт каждую армию к центру БЛИЖАЙШЕГО достижимого кластера врага
//!   (`_ai_GetDistanceToArmy` через регион, [`crate::army`]).
//!
//! # Что СРЕЗАНО (долг, разбор — `docs/design/m5-ai-topology.md`,
//! `docs/design/nk15-ai-eco.md`)
//!
//! * **Лестница застройки** — перенесена только СТРОКА 1 (мельница, ратуша,
//!   рынок); строки 2-19, шахты (`_ai_TryMine`), **апгрейды**
//!   (`_ai_MakeUpgrades`, в том числе гейт найма `food140`),
//!   **поля/рынок/торговля**, **таблица `resbalance`** — не перенесены.
//! * **Военные тонкости**: 16 типов армий с раскладкой отрядов, оборона
//!   (`_ai_ProgressDefenders`), отступление и множители силы у города
//!   (`WAI:2332-2482`), «должна отступить но провалилась в атаку» (`WAI:2484`),
//!   слияние армий, диверсанты/рейд, `bitva`/выход из боя, лучники/гренадёры
//!   (`gArcherGrid`), `towerMap` и уход из-под башен — всё в долге.
//! * **Сложность/гандикап** и советник — не перенесены.
//!
//! # Что перенесено сверх среза
//!
//! * **«Характер» бота** (`_ai_SetupDevelopingStrategy`, `EAI:3783-3805`):
//!   пять бросков подряд в инициализирующем заходе задают [`AiState::flags`]
//!   ([`bot_flag`]). Потребителей у флагов пока нет — их принесут перенос
//!   апгрейдов нации и типов армий; состояние уже в снапшоте и state-hash.
//!
//! Срез оставляет НАБЛЮДАЕМОЕ ядро поведения: бот ставит мельницу и ратушу,
//! гонит крестьян на стройку и на дерево, нанимает армию и водит её на
//! ближайшего врага — и делает это детерминированно (двойной прогон одинаков,
//! тесты `ai_is_deterministic` и `tests/ai_eco.rs`).

use crate::army;
use crate::fx::V2;
use crate::world::{UnitId, World, MAX_PLAYERS};
use data::nation::{army_type, army_type_by_usage};
use serde::{Deserialize, Serialize};

/// Период захода ИИ: `gc_global_TimeProgressAI = 2.4 c` = 48 тиков при 20 Гц
/// (спека §3.1).
pub const AI_PERIOD: u64 = 48;

/// Потолок сухопутных бойцов, до которого ИИ нанимает пехоту (срез).
pub const ARMY_UNIT_CAP: u32 = 60;

/// Сколько единиц заказывать за один заход (мелкий батч, чтобы очередь не
/// росла лавиной между заходами).
const HIRE_BATCH: i32 = 4;

/// `gc_obj_usage_lightinfantry`.
const USAGE_LIGHTINFANTRY: i64 = 20;
/// `gc_obj_usage_grenadier` (dmscript.global:318) — исключён из армейского
/// разбора целей (`WAI:1010`).
const USAGE_GRENADIER: i64 = 11;
/// `gc_obj_usage_archer` (dmscript.global:337) — там же.
const USAGE_ARCHER: i64 = 30;

/// `gc_ai_max_construction_sites = 12` (dmscript.global:464) — одновременных
/// стройплощадок у бота.
pub const MAX_CONSTRUCTION_SITES: usize = 12;

/// Индексы «характера» бота в `aidata.bFlags` (`gc_ai_flag_*`, `G:488-498`).
///
/// У оригинала это `bFlags : array[0..gc_ai_max_flags] of Boolean`
/// (`classes.script:2608` — объявление на ОДИН слот длиннее, чем сброс
/// `for i := 0 to gc_ai_max_flags-1` в `classes.script:2673-2674`; слот 10 не
/// использует никто). У нас — битовая маска [`AiState::flags`] с ТЕМИ ЖЕ
/// индексами: десять булей в снапшоте держать незачем, а номер бита сохраняет
/// прямое соответствие константам оригинала.
pub mod bot_flag {
    /// `gc_ai_max_flags = 10` (`G:488`). Флага с индексом 9 у оригинала нет —
    /// массив с запасом.
    pub const MAX: u8 = 10;
    /// `gc_ai_flag_trade_coal_once = 0` (`G:489`) — уголь продан на рынке один
    /// раз (`EAI:3010`, `EAI:3029`, `EAI:3037`). К «характеру» отношения не
    /// имеет и здесь только затем, чтобы маска совпадала с оригиналом по
    /// номерам битов; торговля бота в срез не перенесена.
    pub const TRADE_COAL_ONCE: u8 = 0;
    /// `gc_ai_flag_economic_exp = 1` (`G:491`). МЁРТВЫЙ у оригинала: бросок 1
    /// его задаёт (`EAI:3787`), но не читает никто (проверено grep по
    /// `data/scripts`, спека `ai-skirmish.md` §3.2). Бросок всё равно делается —
    /// он двигает поток ГПСЧ перед остальными четырьмя.
    pub const ECONOMIC_EXP: u8 = 1;
    /// `gc_ai_flag_uniq_inf17 = 2` (`G:492`) — брать уникальную пехоту XVII
    /// вместо обычной (`EAI:361`, `EAI:364`).
    pub const UNIQ_INF17: u8 = 2;
    /// `gc_ai_flag_uniq_cav17 = 3` (`G:493`) — уникальная конница XVII
    /// (`EAI:373`).
    pub const UNIQ_CAV17: u8 = 3;
    /// `gc_ai_flag_drag_cav17 = 4` (`G:494`) — драгуны вместо конницы XVII у
    /// европейских наций (`EAI:371`).
    pub const DRAG_CAV17: u8 = 4;
    /// `gc_ai_flag_uniq_inf18 = 5` (`G:495`) — уникальная пехота XVIII
    /// (`EAI:382`).
    pub const UNIQ_INF18: u8 = 5;
    /// `gc_ai_flag_hussar = 6` (`G:496`) — гусары (`EAI:392`).
    pub const HUSSAR: u8 = 6;
    /// `gc_ai_flag_cuirassiers = 7` (`G:497`) — кирасиры (`EAI:391`).
    pub const CUIRASSIERS: u8 = 7;
    /// `gc_ai_flag_grenadier = 8` (`G:498`) — гренадёры (`EAI:380`).
    pub const GRENADIER: u8 = 8;
}

/// Состояние ИИ игрока (`TAiData`, срез): свои армии, «мой центр» и
/// стройплощадки. Чужие кластеры сюда НЕ входят — пересчёт без кэша
/// ([`army::enemy_clusters`]); списки `_ai_EnumUnits` тоже не входят — они
/// пересобираются каждый заход и живут в локальной структуре
/// [`crate::ai_eco`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiState {
    /// Свои армии (`TArmy`): группы юнитов с одним приказом.
    pub armies: Vec<Army>,
    /// `aidata.centerfound` (`classes.script:2559`) — инициализация пройдена.
    /// Первый заход ИИ только её и делает (`EAI:3910-3919`).
    #[serde(default)]
    pub center_found: bool,
    /// `aidata.centerx/centerz` — «мой город», центроид крестьян ПЕРВОГО
    /// захода; фиксируется на всю партию (`EAI:1573-1603`, `EAI:3913`).
    #[serde(default)]
    pub center: V2,
    /// `aidata.inittime` в тиках — база `_ai_GetTimeFromStart` (`EAI:341`).
    #[serde(default)]
    pub init_tick: u64,
    /// `aidata.developmentera[cid]` (`G:484-485`) для единственной нации
    /// игрока: 0 = еда, 1 = дерево.
    #[serde(default)]
    pub era: u8,
    /// `aidata.buildprojects[0..11]` — занятые стройплощадки. У оригинала это
    /// массив на 12 слотов с флагом `used`; у нас — список с тем же потолком
    /// ([`MAX_CONSTRUCTION_SITES`]), потому что идентичность слота ни на что
    /// не влияет.
    #[serde(default)]
    pub projects: Vec<Project>,
    /// `aidata.bFlags` — «характер» бота на партию: пять бросков
    /// `_ai_SetupDevelopingStrategy` (`EAI:3783-3805`), сделанных ОДИН раз в
    /// инициализирующем заходе (`EAI:3917`). Биты — [`bot_flag`].
    #[serde(default)]
    pub flags: u16,
    /// `aidata.avUnits[cid][id]` (`classes.script:2595`) — «прототип нации
    /// свободен для набора в армию»; читается под `checkAvail` в
    /// `_ai_GetFreeUnitsByArmyType` (`WAI:555`, `WAI:614`, `AIL:1133`).
    ///
    /// У оригинала это матрица `gc_MaxCountryCount × gc_country_maxmembers`
    /// булей, ЦЕЛИКОМ выставленная в `true` при сбросе `TAiData`
    /// (`classes.script:2676-2678`) и заново — в начале каждого
    /// `_ai_TryCreateOfficerSquad` (`WAI:3760-3762`); в `false` уходят только
    /// прототипы, ушедшие в офицерский отряд (`WAI:3641`). Хранить
    /// 24×80 = 1920 булей, из которых почти всегда все `true`, в снапшоте
    /// незачем, поэтому у нас лежит ДОПОЛНЕНИЕ: отсортированный список
    /// занятых пар `(cid, id)`. Пустой список = «доступно всё», как сразу
    /// после сброса. Доступ — [`AiState::unit_available`].
    #[serde(default)]
    pub units_taken: Vec<(u8, u16)>,
    /// `aidata.agressorsSent` (`serial.script:1749`) — сколько раз бот уже
    /// отправлял РЕЙД. Единственный читатель — `_ai_SendAgressors`
    /// (`WAI:3562`), и читает он его как «был ли рейд вообще»:
    /// `agressorsSent = 0`.
    ///
    /// **Баг оригинала, воспроизводимый здесь по решению кирпича N-K56.**
    /// Счётчик растёт ДО попытки собрать армию (`WAI:3564`), а сборка может не
    /// состояться: `_ai_CreateAgressorArmy` (`WAI:3504-3556`) берёт из списка
    /// только бойцов в НОРМАЛЬНОМ состоянии (`gc_statetag_essential_none`,
    /// `WAI:3515`), и если таких меньше `gc_ai_AgressorsCount = 5` (`G:474`),
    /// возвращает всех обратно и отдаёт `nil` (`WAI:3526-3533`). Гейт при этом
    /// уже закрыт навсегда — рейда у этого бота не будет до конца партии.
    /// Порядок этих двух шагов пиннит [`send_agressors_gate`] и тест
    /// `the_raid_is_lost_when_the_army_fails`.
    ///
    /// ПИСАТЕЛЯ у поля пока нет: списков `agressors`/`defenders`/`guards` в
    /// нашем военном срезе нет вовсе (одна армия из свободных бойцов,
    /// [`form_one_army`]). Поле заведено ради чек-листа состояния — тем же
    /// решением, что и `avUnits` в N-K45, — чтобы механика рейда, когда её
    /// перенесут, не начиналась с правки формата снапшота.
    #[serde(default)]
    pub agressors_sent: u32,
}

/// `gc_ai_AgressorsCount` (`G:474`) — столько бойцов забирает рейд.
pub const AGRESSORS_COUNT: usize = 5;

/// Гейт `_ai_SendAgressors` (`WAI:3562`): не мирное время, рейда ещё не было,
/// и агрессоров набралось не меньше пятёрки.
///
/// Сам счётчик увеличивается СРАЗУ после гейта и ДО сборки армии
/// (`WAI:3564-3565`) — см. разбор у [`AiState::agressors_sent`].
pub fn send_agressors_gate(peace: bool, sent: u32, agressors: usize) -> bool {
    !peace && sent == 0 && agressors >= AGRESSORS_COUNT
}

impl AiState {
    /// Бит `bFlags[f]` (`f` — константа [`bot_flag`]).
    pub fn flag(&self, f: u8) -> bool {
        debug_assert!(f < bot_flag::MAX);
        self.flags & (1 << f) != 0
    }

    /// `bFlags[f] := v`.
    pub fn set_flag(&mut self, f: u8, v: bool) {
        debug_assert!(f < bot_flag::MAX);
        if v {
            self.flags |= 1 << f;
        } else {
            self.flags &= !(1 << f);
        }
    }

    /// `avUnits[cid][id]`: прототип `id` нации `cid` свободен для набора.
    pub fn unit_available(&self, cid: u8, id: u16) -> bool {
        self.units_taken.binary_search(&(cid, id)).is_err()
    }

    /// `avUnits[cid][id] := false` (`WAI:3641`).
    pub fn take_unit(&mut self, cid: u8, id: u16) {
        if let Err(at) = self.units_taken.binary_search(&(cid, id)) {
            self.units_taken.insert(at, (cid, id));
        }
    }

    /// `avUnits[*][*] := true` — сброс всей матрицы (`WAI:3760-3762`,
    /// `classes.script:2676-2678`).
    pub fn release_all_units(&mut self) {
        self.units_taken.clear();
    }

    /// `agressorsSent := agressorsSent + 1` (`WAI:3564`) — отметить попытку
    /// рейда. Зовётся ДО сборки армии: в этом и состоит баг оригинала.
    pub fn mark_agressors_sent(&mut self) {
        self.agressors_sent = self.agressors_sent.saturating_add(1);
    }
}

/// Стройплощадка бота (`TAIBuildingProject`, `classes.script:2217-2284`), срез.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    /// Класс здания (`cid`+`id` оригинала).
    pub class: u16,
    /// `airole` роли, ради которой идея заведена.
    pub role: u8,
    /// `nearX/nearZ` — точка, вокруг которой ищется место.
    pub near: V2,
    /// `gohnd` + `placefound`: котлован заложен.
    pub site: Option<crate::building::BuildingId>,
    /// `minpeasants` (`EAI:3444-3457`). Пока не читается: зов крестьян в срезе
    /// идёт по `maxpeasants`, как в `_ai_CallPeasantsToBuildProject`.
    pub min_peasants: u8,
    /// `maxpeasants` — сколько крестьян звать на стройку.
    pub max_peasants: u8,
    /// `peasantscalled`.
    pub peasants_called: bool,
    /// `npeasantscalled`.
    pub called: u8,
    /// `attemptstostand` — радиус случайного поиска места, `+10` за заход.
    pub attempts: i32,
    /// `maxTryDist` (`EAI:3385, 3406-3418`) — храповик удалённости площадки в
    /// ШАГАХ ГРАФА ЗОН от центра бота: `−1` до первой годной точки, дальше
    /// планка, выше которой площадка не уезжает. См.
    /// [`crate::ai_eco::get_construction_site`].
    #[serde(default = "no_max_try_dist")]
    pub max_try_dist: i32,
}

/// `maxTryDist := -1` у свежего проекта (`EAI:3385`).
fn no_max_try_dist() -> i32 {
    -1
}

/// Идея (`TAiIdea`, `classes.script:2136-2215`) — живёт ОДИН заход, поэтому в
/// [`AiState`] и в снапшоте её нет.
#[derive(Clone, Debug)]
pub(crate) struct Idea {
    /// Индекс класса (здания либо юнита — см. `building`).
    pub class: u16,
    /// `airole`.
    pub role: u8,
    /// `TAiIdea.count` — сколько штук заказать (только для юнитов).
    pub count: i32,
    /// `gObjProp[cid][id].bbuilding`.
    pub building: bool,
}

/// Своя армия (`TArmy`, срез): набор юнитов одного типа с общим приказом.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Army {
    /// Бойцы армии (`fSquadList` в развёрнутом виде). Мёртвые вычищаются
    /// каждый заход по generation.
    pub members: Vec<UnitId>,
    /// Тип армии `gc_ai_armytype_*` (`fType` нулевого отряда, `AIL:2411`).
    pub army_type: u8,
    /// Точка последнего приказа движения (`fX/fZ`) — куда послана. `None` до
    /// первого приказа.
    pub target: Option<V2>,
    /// `fOrder.targetUID` — ЦЕЛЬ ЗАХВАТА армии (`_unit_SetArmyOrderTarget`,
    /// `unit.script:4005-4014`): её кладёт ветка `mode = 1`
    /// (`WAI:1084`), а ветка `mode = 0` обнуляет (`WAI:1078`).
    ///
    /// Кирпич N-K49. **Писатель есть, читателя пока нет**: единственный
    /// потребитель `fOrder.targetUID` — `_ai_ArmyBitvaProgress`
    /// (`WAI:1102-1136`, «цель перестала быть врагом или исчезла — сбросить»),
    /// он не перенесён. Поле заведено по тому же правилу, что `agressors_sent`
    /// в N-K56: `TArmy.fOrder` — часть состояния, переживающего сейв, и
    /// заводить его задним числом значило бы второй раз ломать формат.
    #[serde(default)]
    pub capture_target: Option<crate::world::Target>,
    /// `TArmy.fTopZone` — зона ПОСЛЕДНЕГО ПРИКАЗА (взвешенного
    /// центра расставленных элементов), а НЕ текущей позиции
    /// (`_ai_SetArmyPosition`, `AIL:713-723`). Свежая армия начинает с
    /// `fTopZone := -1` (`classes.script:1212`) — у нас это [`None`], и все
    /// гейты вида `fTopZone >= 0` её отсекают, пока приказа не было.
    ///
    /// Заведено кирпичом N-K59 — долг, названный N-K46: его первый
    /// читатель — гейт слияния (`WAI:2284`, `:2300`, `:2302`).
    ///
    /// **Расхождение**: запасная ветка оригинала «центр вне всех зон
    /// → `fTopZone := fCurTopZone`» (`AIL:723`) перенесена как «оставить
    /// прежнее значение»: поля `fCurTopZone` у нас нет.
    #[serde(default)]
    pub top_zone: Option<crate::zones::ZoneId>,
}

impl Army {
    /// Пустая заглушка — чтобы вынуть армию из списка на время
    /// правки (`std::mem::replace`), не копируя весь список бойцов.
    fn empty() -> Self {
        Army {
            members: Vec::new(),
            army_type: 0,
            target: None,
            capture_target: None,
            top_zone: None,
        }
    }
}

/// Заход ИИ: раз в [`AI_PERIOD`] тиков за КАЖДОГО бота, врастяжку по слоту.
/// Вызывается из [`World::step`]. У миров без ботов — мгновенный выход, поэтому
/// голден-сценарии (ботов нет) идут бит-в-бит по-старому.
pub fn run(w: &mut World) {
    // В песочнице ИИ не играет — как редактор оригинала не крутит прогресс.
    if w.stage() != crate::world::MatchStage::Running {
        return;
    }
    // У оригинала распределение крестьян человека требует активного
    // советника (progresseconomicai.inc:3876). Решение владельца
    // M4-worker-stop от 23.12.2026: после завершения приказов игрока
    // самостоятельный сбор не назначается. Экономический ИИ работает за ботов.
    let tick = w.tick;
    // Топология зон — только для миров С БОТАМИ: ни граф, ни буферы не нужны
    // никому другому, а платить за них голден-сценариям и бенчу незачем
    // (`crate::zones`, расхождение 5).
    let any_bot = (0..MAX_PLAYERS).any(|i| {
        let p = w.player(i as u8);
        p.is_bot() && p.in_game()
    });
    if !any_bot {
        return;
    }
    // Разнос опасности — раз в `gc_progress_TimeProgressTopZones` = 2 с
    // (`data/scripts/progress/progress.inc/nothing.inc:746-752`); плюс
    // внеочередной пересчёт, когда буферов ещё нет ИЛИ карту перекроила стена:
    // она гасит их вместе с графом (`World::invalidate_passability_cells`), и длина
    // расходится с числом зон. Ждать таймера тут нельзя — у оригинала
    // `_misc_BaseTopologyUpdate` считает `_misc_CalcPlayerZonesDist(-1)` СРАЗУ
    // за `TopologyUpdate` (`misc.script:5265-5266`), а не через две секунды.
    if tick.is_multiple_of(crate::zones::GLOBAL_TICK) || w.zone_state().len() != w.zones().count() {
        crate::zones::refresh(w);
    }
    let bots: Vec<u8> = (0..MAX_PLAYERS)
        .filter(|&i| {
            let p = w.player(i as u8);
            p.is_bot() && p.in_game() && tick % AI_PERIOD == (i as u64 * 4) % AI_PERIOD
        })
        .map(|i| i as u8)
        .collect();
    for bot in bots {
        economic(w, bot);
        military(w, bot);
    }
}

/// Экономический заход: эконом-бутстрап [`crate::ai_eco`] (инициализация,
/// лестница застройки, идеи, стройплощадки, крестьяне) — он же зовёт
/// [`hire_army`] в той точке захода, где у оригинала стоит
/// `_ai_RequestUnitsProduction` (`EAI:3170-3171`).
fn economic(w: &mut World, bot: u8) {
    crate::ai_eco::pass(w, bot);
}

/// Найм БОЕВЫХ юнитов до потолка — грубая замена `_ai_RequestUnitsProduction`
/// (`EAI:2085-2381`) из военного среза.
///
/// **Расхождение**: у оригинала вызов закрыт гейтом `food140`
/// (`EAI:3170`) — пока апгрейд мельницы не сделан, бот не заказывает ни одного
/// бойца. Сам апгрейд с кирпича N-K33 в ядре ЕСТЬ
/// ([`crate::ai_eco::make_upgrades`]), но гейта здесь по-прежнему нет: эта
/// функция — не `_ai_RequestUnitsProduction`, а грубая замена, и закрыть её
/// гейтом значит выключить военную половину среза на первые минуты партии,
/// ничего не получив взамен. Ставить гейт вместе с настоящим
/// `_ai_RequestUnitsProduction`.
pub(crate) fn hire_army(w: &mut World, bot: u8) {
    let buildings = bot_buildings(w, bot);
    if buildings.is_empty() {
        return;
    }
    if let Some(ic) = class_with_usage(w, USAGE_LIGHTINFANTRY) {
        hire_toward(w, bot, &buildings, ic, ARMY_UNIT_CAP, |c| {
            is_land_combat(c.usage)
        });
    }
}

/// Нанять `class` до потолка `cap` по числу ЖИВЫХ юнитов, удовлетворяющих
/// `count_pred`, минус уже заказанных. Батч ограничен [`HIRE_BATCH`].
fn hire_toward(
    w: &mut World,
    bot: u8,
    buildings: &[crate::building::BuildingId],
    class: u16,
    cap: u32,
    count_pred: impl Fn(&crate::class::UnitClass) -> bool,
) {
    let have = w
        .units
        .iter()
        .filter(|u| u.is_playable() && u.owner == bot && count_pred(&w.classes[u.class as usize]))
        .count() as u32;
    let queued = in_production(w, bot, class);
    let deficit = cap.saturating_sub(have + queued);
    if deficit == 0 {
        return;
    }
    let batch = (deficit as i32).min(HIRE_BATCH);
    crate::production::produce(w, buildings, class, batch);
}

/// Военный заход (срез): формирование одной армии + отправка к ближайшему
/// кластеру.
fn military(w: &mut World, bot: u8) {
    // AiState вынимаем, чтобы свободно звать методы `w.*`.
    let mut ai = std::mem::take(&mut w.player_mut(bot).ai);

    // Вычистить мёртвых и распавшиеся армии.
    ai.armies.retain_mut(|a| {
        a.members.retain(|id| w.unit(*id).is_some());
        !a.members.is_empty()
    });

    // Чужие кластеры — пересчёт без кэша.
    let clusters = army::enemy_clusters(w, bot);
    let max_force = army::max_army_force(&clusters);
    let _ = max_force; // задел под _ai_ArmyTooStrong (долг)

    // Сформировать ОДНУ армию из свободных сухопутных бойцов.
    form_one_army(w, bot, &mut ai);

    // Разобрать каждую армию в ПОРЯДКЕ `_ai_ExecuteArmies`, случай
    // `gc_ai_armyorder_makebattle` (`WAI:4089-4130`):
    //
    // 1. у бойцов УЖЕ есть цели — `_ai_ArmyBitvaLinkExt`, ветка
    //    `count > 0` (`WAI:1068-1086`);
    // 2. враг РЯДОМ — `_ai_CheckArmyBitva` (`WAI:4114`) и подход НА
    //    ЦЕНТР его кластера В РЕЖИМЕ АТАКИ (`_ai_ArmyBitva`,
    //    `WAI:4117`) — кирпич N-K78;
    // 3. иначе марш по графу зон к ближайшему кластеру
    //    (`_ai_ArmyMakeBattleLink`, `WAI:4128`).
    // ШАГ 0 — СЛИЯНИЕ (`WAI:2287-2330`, кирпич N-K59). У оригинала оно
    // стои́т в самом начале `_ai_ArmyMakeLandBattleLink` и при успехе
    // даёт `exit` (`WAI:2308`) — слитая армия в этот заход больше
    // ничего не делает. Обход армий С КОНЦА — `_ai_ExecuteArmies`
    // (`WAI:4074`) и сам цикл поиска (`WAI:2292`).
    //
    // За заход делается НЕ БОЛЕЕ ОДНОГО слияния — сознательно:
    // у оригинала `_ai_ArmyJoin` удаляет донора из `armyList` ПРЯМО ВО
    // ВРЕМЯ обхода этого же списка с уже взятым `armyCount` (`WAI:4071`,
    // `:2125`), то есть дальше читает список со смещёнными индексами.
    // Воспроизводить эту случайность не стоит, а второе слияние в тот
    // же заход и так редкость — разбор в `docs/design/nk59-army-join.md`.
    let city = ai.center;
    let city_region = w.topology().region_at(city).map_or(-1, i32::from);
    let mut merged: Option<usize> = None;
    for me in (0..ai.armies.len()).rev() {
        if let Some(idx) = try_merge_armies(w, &mut ai, me, city, city_region, &clusters) {
            merged = Some(idx);
            break;
        }
    }

    for (ai_index, arm) in ai.armies.iter_mut().enumerate() {
        // `exit` после слияния (`WAI:2308`).
        if merged == Some(ai_index) {
            continue;
        }
        // Позицию первого бойца копируем ДО &mut-вызова topology().
        let Some(first_pos) = arm
            .members
            .first()
            .and_then(|id| w.unit(*id))
            .map(|u| u.pos)
        else {
            continue;
        };
        let region = w.topology().region_at(first_pos).map_or(-1, i32::from);
        let center = center_of_mass(w, &arm.members);
        // ШАГ 1 — `_ai_ArmyBitvaLinkExt` при `count > 0`.
        if army_bitva_link_ext(w, arm, false, V2::ZERO) {
            continue;
        }
        // ШАГ 2 — `bitva := _ai_CheckArmyBitva(pArmy, true, enX, enZ)`
        // (`WAI:4114`); `checkArt = true` — пушки врага тоже повод.
        //
        // `isArt`/`artOnly` оригинал считает по ОТРЯДАМ
        // (`_ai_SquadIsArtillery`, `AIL:2177-2186`), а наша армия ОДНОТИПНА
        // (`form_one_army` берёт бойцов ОДНОГО типа), поэтому оба
        // флага совпадают. `fSpec = grenadier` (`WAI:423`) — тоже ровно
        // тип армии: `_ai_GetUnitArmySpec` (`AIL:104-120`) выдаёт его по
        // `usage = grenadier`.
        let is_art = matches!(
            arm.army_type,
            army_type::CANNON | army_type::MORTAR | army_type::SUPERMORTAR
        );
        let bat_dist = crate::fx::Fx::from_num(if arm.army_type == army_type::GRENADIER {
            army::GRE_ARMY_BATTLE_DIST
        } else {
            army::ARMY_BATTLE_DIST
        });
        if let Some(en) =
            army::check_army_bitva(center, region, is_art, is_art, true, bat_dist, &clusters)
        {
            // `if bitva then _ai_ArmyBitva(pArmy, enX, enZ)` (`WAI:4116-4117`):
            // марша в этот заход уже не будет в любом случае — `else`
            // с `_ai_ArmyMakeBattleLink` стои́т в другой ветке (`WAI:4118`).
            army_bitva(w, arm, en);
            continue;
        }
        // ШАГ 3 — `_ai_ArmyMakeBattleLink` (`WAI:4128`).
        if let Some((ci, _)) = army::nearest_land_cluster(center, region, &clusters) {
            let target = army::cluster_center(&clusters[ci]);
            // Марш идёт ПО ГРАФУ ЗОН, а не по прямой (кирпич N-K47):
            // `nextZone := _ai_GetNextZone(myZone, destZone, false, false)`,
            // и приказ даётся в ЦЕНТР этой зоны (`WAI:2495-2500`).
            let step = next_zone_step(w, center, target);
            let ids: Vec<UnitId> = arm.members.clone();
            let elements = army_elements(w, &ids).len();
            // ГЕЙТ 1 — «пути нет» (`WAI:2633-2640`, кирпич N-K48): порог ДВА,
            // опасность СВОЕЙ позиции, и это единственный из трёх гейтов,
            // который висит на `nextZone < 0`.
            if matches!(step, ZoneStep::NoPath) {
                if army_danger_here(w, bot, elements, center)
                    > crate::fx::Fx::from_num(army::DANGER_RETREAT)
                {
                    send_to_most_safe_position(w, arm);
                }
                continue;
            }
            // ГЕЙТ 2 — «стою в опасности» (`WAI:2661-2669`, кирпич N-K76):
            // порог ОДИН, опасность СВОЕЙ позиции, и он стои́т ДО разбора
            // `nextZone`, то есть работает и когда шага нет (`Stay`).
            // `_ai_GetArmyDanger(pArmy, fCurX, fCurZ, 1, 0)` передаёт `dir`
            // ЯВНО единичным — у нас это получается само: при `pos = center`
            // марш нулевой и берётся тот же запасной `(1, 0)`.
            if army_danger_here(w, bot, elements, center)
                > crate::fx::Fx::from_num(army::DANGER_STAND)
            {
                send_to_most_safe_position(w, arm);
                continue;
            }
            let ZoneStep::Go(goal) = step else {
                // `nextZone = myZone` (`WAI:2673`) — приказа тут НЕТ и у
                // оригинала, и это НЕ дыра: случай «враг в моей зоне»
                // разбирается ВЫШЕ — шагом 2 (`_ai_CheckArmyBitva` →
                // `_ai_ArmyBitva`, `WAI:4114-4117`), до всякого марша. Разбор —
                // `docs/design/nk78-army-approach.md`.
                // Ветка стены (`WAI:2689-2696`) не перенесена: штурма стен в
                // срезе нет.
                continue;
            };
            // ГЕЙТ 3 — «иду в опасность» (`WAI:2678-2680`, кирпич N-K76):
            // порог ДВА, опасность ЦЕЛИ. Отхода здесь НЕТ: армия просто не
            // идёт (`exit`), а с вероятностью 1/8 ещё и равняется
            // (`_ai_ArmyAlign`, `WAI:2681-2682`) — см. долг в доке.
            if army::army_danger(w, bot, elements, center, goal)
                > crate::fx::Fx::from_num(army::DANGER_RETREAT)
            {
                continue;
            }
            arm.target = Some(goal);
            // МАРШ идёт `gc_obj_order_move_mode_default`, то есть БЕЗ агрессии
            // (кирпич N-K77). Все три места оригинала, где армия делает ШАГ по
            // графу зон, единогласны: `WAI:3494` (враг далеко),
            // `WAI:2687` (общая ветка марша), `WAI:2500` (артиллерийская).
            // Режим АТАКИ (`WAI:1091`) стои́т в другом месте — `setPos`-ветке
            // `_ai_ArmyBitvaLinkExt`, куда ведёт шаг 2 этой же функции
            // (`_ai_CheckArmyBitva` → `_ai_ArmyBitva`, кирпич N-K78).
            let placed = order_army(w, &ids, goal, false);
            remember_top_zone(w, arm, placed);
        }
    }

    w.player_mut(bot).ai = ai;
}

/// `_ai_SetArmyPosition` (`AIL:697-725`) + `_ai_SetSquadListPosition`
/// (`AIL:623-693`) — послать армию РЕШЁТКОЙ элементов, а не толпой в одну
/// точку (кирпич N-K46).
///
/// **Что такое «элемент».** У оригинала армия состоит только из ОТРЯДОВ
/// (`TArmy.fSquadList`), и решётка раскладывает именно их. У нас
/// [`Army::members`] — плоский список бойцов, потому что отрядов ИИ пока не
/// собирает (`_ai_CreateMinimalArmy` — кирпич N-K38). Поэтому элементы
/// считаются так: каждый ОТРЯД, встреченный среди членов (в порядке первого
/// появления — детерминизм), плюс ВСЕ свободные бойцы ОДНИМ элементом.
///
/// Это не приближение «на глазок»: у оригинала свежая армия и есть один
/// отряд на всех — `_ai_CreateAgressorArmy` заворачивает всю пятёрку в ОДИН
/// `_player_WriteSquadNew` (`WAI:3538`). Пока ИИ отрядов не собирает, у нашей
/// армии ровно один элемент, решётка вырождается в саму точку `goal`, и
/// поведение не отличается от прежнего «все в точку» — намеренно. Появятся
/// отряды (N-K38) — решётка оживёт без правок здесь.
///
/// **`dir`** (`AIL:702-711`): ИИ его не задаёт, поэтому берётся
/// `normalize(goal − центр армии)`, а при совпадении — `(1, 0)`.
///
/// **Долг**: `fTopZone` армии по взвешенному центру (`AIL:719-723`) — поля у
/// [`Army`] нет, и читателя у него в ядре тоже нет; разбор —
/// `docs/design/nk46-army-grid.md`.
fn order_army(w: &mut World, members: &[UnitId], goal: V2, attack: bool) -> Option<V2> {
    order_army_dir(w, members, goal, V2::ZERO, attack)
}

/// То же с ЯВНЫМ фронтом — полная сигнатура `_ai_SetArmyPosition`.
/// [`V2::ZERO`] = «фронт не задан», и тогда работает вывод из движения
/// (`AIL:702-711`). Явный фронт передаёт только [`army_join`] (`WAI:2186`).
///
/// Возвращает ВЗВЕШЕННЫЙ ЦЕНТР расставленных элементов — `cenX/cenZ`
/// оригинала (`AIL:671-673`, `:688-692`, `:713-714`); его потребитель —
/// [`Army::top_zone`] (`AIL:719-723`).
fn order_army_dir(
    w: &mut World,
    members: &[UnitId],
    goal: V2,
    dir: V2,
    attack: bool,
) -> Option<V2> {
    let elements = army_elements(w, members);
    if elements.is_empty() {
        return None;
    }

    // `dir` = normalize(goal − центр), иначе (1,0) (`AIL:702-711`).
    let dir = if dir == V2::ZERO {
        let center = center_of_mass(w, members);
        let march = goal - center;
        if march == V2::ZERO {
            V2::new(crate::fx::Fx::ONE, crate::fx::Fx::ZERO)
        } else {
            march.norm()
        }
    } else {
        dir
    };

    let slots = army::grid_slots(elements.len(), goal, dir);
    let mut placed: Vec<(V2, i64)> = Vec::new();
    for (el, slot) in elements.iter().zip(slots) {
        // `TraceLineQuadTree` не прошла — элемент ставится в саму точку
        // (`AIL:677-681`).
        let p = army::traced_slot(&w.map, goal, slot);
        placed.push((p, el.len() as i64));
        w.ai_order_move(el, p, attack);
    }
    army::weighted_center(&placed)
}

/// `TArmy.fTopZone := TopologyGetZoneIndex(cenX, cenZ)` (`AIL:719-723`).
/// Точка вне зон — старое значение (см. [`Army::top_zone`]).
fn remember_top_zone(w: &mut World, arm: &mut Army, placed_center: Option<V2>) {
    if let Some(c) = placed_center {
        if let Some(z) = w.zone_at(c) {
            arm.top_zone = Some(z);
        }
    }
}

/// Опасность СОБСТВЕННОЙ позиции армии — `_ai_GetArmyDanger(pArmy, fCurX,
/// fCurZ, 1, 0)` (`WAI:2663`).
///
/// `dir` оригинал передаёт ЯВНО единичным `(1, 0)`, поэтому вывод из движения
/// не работает; у нас то же самое получается само: `pos = center` даёт
/// нулевой марш, а нулевой марш падает в тот же запасной `(1, 0)`
/// (`WAI:1926-1927`).
fn army_danger_here(w: &World, bot: u8, elements: usize, center: V2) -> crate::fx::Fx {
    army::army_danger(w, bot, elements, center, center)
}

/// `_ai_SendToMostSafePosition(pArmy)` (`WAI:1990-2036`) — увести армию в
/// САМУЮ БЕЗОПАСНУЮ зону поблизости.
///
/// ```text
/// minDan = danger(центр СВОЕЙ зоны)                        WAI:1998-1999
/// по связям своей зоны, пока conDist <= 3 (иначе break):   WAI:2003-2025
///     dan = danger(центр связанной зоны)
///     dan < minDan -> запомнить зону
/// нашли -> приказ в центр найденной зоны, move_mode_default WAI:2028-2032
/// ```
///
/// Связи оригинала отсортированы по расстоянию, поэтому цикл РВЁТСЯ на первой
/// дальней (`WAI:2024-2025`), а не пропускает её: у нас список связей строится
/// волной по соседям и тоже растёт по `conDist` ([`crate::zones`]), так что
/// `break` сохранён буквально — он и дешевле, и совпадает по результату.
///
/// Сравнение СТРОГОЕ (`dan < minDan`, `WAI:2017`): при равной опасности армия
/// остаётся на месте, а первая по порядку связь не побеждает.
///
/// Возвращает точку приказа; [`None`] — уходить некуда (зоны нет, связей нет
/// либо нигде не безопаснее).
pub(crate) fn send_to_most_safe_position(w: &mut World, arm: &mut Army) -> Option<V2> {
    let members: &[UnitId] = &arm.members.clone();
    let elements = army_elements(w, members).len();
    if elements == 0 {
        return None;
    }
    let center = center_of_mass(w, members);
    let cur = w.zone_at(center)?;
    let cur_pos = w.zones().center_of(cur)?;
    let mut min_dan = army::army_danger(w, bot_of(w, members)?, elements, center, cur_pos);
    let mut best: Option<V2> = None;
    // Копия связей: `w.zones()` берёт `&mut self` (ленивая сборка графа).
    let cons: Vec<(crate::zones::ZoneId, u8)> = w
        .zones()
        .zone(cur)
        .map(|z| z.connections.clone())
        .unwrap_or_default();
    for (con, dist) in cons {
        // `conDist > gc_ai_SafePositionDist` — СТОП, а не пропуск (`WAI:2024`).
        //
        // ВЕТКА НЕДОСТИЖИМА и перенесена как транскрипция: наш список связей
        // обрезан радиусом [`crate::zones::CONNECTION_RADIUS`] = 3, то есть
        // ровно `gc_ai_SafePositionDist` (`G:469`), поэтому `dist > 3` тут не
        // бывает. Проверено мутантом: замена `break` на `continue` не красит
        // ни одного теста. Оставлено ради буквы — если радиус связей когда-то
        // разъедется с порогом, поведение обязано остаться оригинальным.
        if dist > army::SAFE_POSITION_DIST {
            break;
        }
        let Some(p) = w.zones().center_of(con) else {
            continue;
        };
        let dan = army::army_danger(w, bot_of(w, members)?, elements, center, p);
        if dan < min_dan {
            min_dan = dan;
            best = Some(p);
        }
    }
    let goal = best?;
    // `_ai_SetArmyPosition(..., gc_obj_order_move_mode_default)` (`WAI:2032`):
    // отход идёт БЕЗ агрессии.
    let ids: Vec<UnitId> = members.to_vec();
    let placed = order_army(w, &ids, goal, false);
    remember_top_zone(w, arm, placed);
    Some(goal)
}

/// Владелец армии — по первому живому бойцу.
fn bot_of(w: &World, members: &[UnitId]) -> Option<u8> {
    members.iter().find_map(|id| w.unit(*id).map(|u| u.owner))
}

/// Шаг марша по графу зон (`_ai_GetNextZone` + `WAI:2632-2676`): ЦЕНТР
/// следующей зоны на пути от `from` к `to`.
///
/// [`None`] — приказа не будет:
/// * зоны у точки нет (карта без графа зон — например крошечная);
/// * пути между зонами нет (`_ai_GetNextZone` вернул `−1`, `WAI:1195`);
/// * следующая зона совпала с моей (`nextZone <> myZone`, `WAI:2673`) — так
///   оригинал не марширует, а стои́т.
///
/// **Беднее оригинала на семью опасности (долг N-K48).** У той же ветки
/// оригинала «пути нет» есть продолжение: `_ai_GetArmyDanger(...) > 2` →
/// `_ai_SendToMostSafePosition(pArmy)` (`WAI:2633-2640`); такие же проверки
/// стоя́т на своей позиции (`dan > 1`, `WAI:2661-2669`) и на центре следующей
/// зоны (`dan > 2`, `WAI:2678-2680`). Ни `_ai_GetArmyDanger`, ни
/// `_ai_SendToMostSafePosition` не перенесены, поэтому у нас во всех этих
/// случаях армия просто стои́т — заглушка, а не поведение оригинала.
///
/// Вода (`gc_ai_WaterApproachDist`) и `reduce` (осада стены, `WAI:1203-1212`)
/// не перенесены: водных армий и приказа `attackwall` в срезе нет — разбор в
/// `docs/design/nk47-army-zone-march.md`.
fn next_zone_step(w: &mut World, from: V2, to: V2) -> ZoneStep {
    let (Some(my_zone), Some(dest_zone)) = (w.zone_at(from), w.zone_at(to)) else {
        return ZoneStep::NoPath;
    };
    let Some(next) = w.zones().next_zone_toward(my_zone, dest_zone, false) else {
        return ZoneStep::NoPath;
    };
    if next == my_zone {
        return ZoneStep::Stay;
    }
    match w.zones().center_of(next) {
        Some(p) => ZoneStep::Go(p),
        None => ZoneStep::NoPath,
    }
}

/// Три исхода `_ai_GetNextZone` глазами вызывающего (`WAI:2632-2673`) —
/// у оригинала они ведут в РАЗНЫЕ ветки, поэтому и различаются.
enum ZoneStep {
    /// `nextZone >= 0` и `<> myZone` — марш в центр зоны (`WAI:2671-2676`).
    Go(V2),
    /// `nextZone = myZone` — приказа нет (`WAI:2673`).
    Stay,
    /// `nextZone < 0` — пути нет: у оригинала здесь гейт опасности
    /// (`WAI:2633-2640`).
    NoPath,
}

/// Элементы решётки армии: каждый ОТРЯД среди членов (в порядке первого
/// появления — детерминизм) плюс ВСЕ свободные бойцы ОДНИМ элементом.
///
/// Разбор, почему свободные считаются одним элементом, а не каждый своим, —
/// в доке [`order_army`].
fn army_elements(w: &World, members: &[UnitId]) -> Vec<Vec<UnitId>> {
    let mut squads: Vec<u16> = Vec::new();
    let mut loose: Vec<UnitId> = Vec::new();
    for id in members {
        match w.unit(*id).and_then(|u| u.squad) {
            Some(s) => {
                if !squads.contains(&s) {
                    squads.push(s);
                }
            }
            None => loose.push(*id),
        }
    }
    let mut out: Vec<Vec<UnitId>> = squads
        .iter()
        .map(|s| {
            members
                .iter()
                .filter(|id| w.unit(**id).and_then(|u| u.squad) == Some(*s))
                .copied()
                .collect()
        })
        .collect();
    if !loose.is_empty() {
        out.push(loose);
    }
    out
}

/// Собрать свободных (не в армии) сухопутных бойцов по типу армии; при
/// достижении `ARMY_MIN_COUNT[type]` сформировать ОДНУ армию (первый тип по
/// номеру), взяв до `ARMY_MAX_COUNT[type]` бойцов (`_ai_SmartGamer` +
/// `_ai_CreateMinimalArmy`, спека §5.2).
fn form_one_army(w: &World, bot: u8, ai: &mut AiState) {
    // Индексы уже приписанных к армиям юнитов.
    let assigned: Vec<u32> = ai
        .armies
        .iter()
        .flat_map(|a| a.members.iter().map(|id| id.index))
        .collect();
    // Свободные бойцы по типу армии (обход по индексу — детерминизм).
    let mut by_type: Vec<Vec<UnitId>> = vec![Vec::new(); army_type::MAX];
    for (i, u) in w.units.iter().enumerate() {
        if !u.is_playable() || u.owner != bot || assigned.contains(&(i as u32)) {
            continue;
        }
        let usage = w.classes[u.class as usize].usage;
        if !is_land_combat(usage) {
            continue;
        }
        let at = army_type_by_usage(usage);
        if at < 0 {
            continue;
        }
        by_type[at as usize].push(UnitId {
            index: i as u32,
            generation: u.generation,
        });
    }
    // Первый тип по номеру с достаточным количеством.
    for (at, list) in by_type.iter().enumerate() {
        let min = army_type::ARMY_MIN_COUNT[at] as usize;
        if min > 0 && list.len() >= min {
            let take = (army_type::ARMY_MAX_COUNT[at] as usize).min(list.len());
            ai.armies.push(Army {
                members: list[..take].to_vec(),
                army_type: at as u8,
                target: None,
                capture_target: None,
                top_zone: None,
            });
            break; // не более одной армии за заход (§5.2)
        }
    }
}

/// `_ai_GetArmyCentralPosAndDir` (`AIL:573-619`) — центр армии, ВЗВЕШЕННЫЙ
/// числом юнитов в отряде, и её общий фронт.
///
/// ```text
/// cx += центр_отряда * uCount;  unitCount += uCount           AIL:590-591
/// cDir += fDirX/fDirZ отряда;   count += 1                    AIL:592-594
/// cx /= unitCount;  cDir /= count;  нормировать               AIL:601-610
/// вырожденный cDir → (1, 0)                                   AIL:612-615
/// ```
///
/// Центр — это [`army::weighted_center`], перенесённый ещё N-K46: формула та
/// же самая, и второй копии здесь заводить не надо.
///
/// **Фронт**: оригинал складывает `fDirX/fDirZ` ОТРЯДОВ. У нашей армии
/// свободные бойцы образуют один элемент, который отрядом не является и
/// фронта не имеет ([`order_army`]), поэтому в сумму идут только настоящие
/// отряды; когда их нет вовсе — работает та же ветка вырождения `(1, 0)`.
fn army_central_pos_and_dir(w: &World, members: &[UnitId]) -> (V2, V2) {
    let elements = army_elements(w, members);
    let mut slots: Vec<(V2, i64)> = Vec::new();
    let mut dir_sum = V2::ZERO;
    let mut squads = 0i64;
    for el in &elements {
        if el.is_empty() {
            continue;
        }
        slots.push((center_of_mass(w, el), el.len() as i64));
        // Фронт есть только у НАСТОЯЩЕГО отряда (`TSquad.fDirX/fDirZ`).
        if let Some(s) = w.unit(el[0]).and_then(|u| u.squad) {
            if let Some(sq) = w.squads.get(s as usize) {
                dir_sum = dir_sum + sq.dir;
                squads += 1;
            }
        }
    }
    let pos = army::weighted_center(&slots).unwrap_or_else(|| center_of_mass(w, members));
    let dir = if squads > 0 {
        let mean = dir_sum.scale(crate::fx::Fx::ONE / crate::fx::Fx::from_num(squads));
        if mean == V2::ZERO {
            V2::new(crate::fx::Fx::ONE, crate::fx::Fx::ZERO)
        } else {
            mean.norm()
        }
    } else {
        V2::new(crate::fx::Fx::ONE, crate::fx::Fx::ZERO)
    };
    (pos, dir)
}

/// `_ai_ArmyJoin(pMainArmy, pArmy, setPos)` (`WAI:2108-2189`) — влить `donor`
/// в `main` и решить, где слитая армия встанет. Кирпич N-K59.
///
/// Пять шагов оригинала:
///
/// 1. **отряды донора переезжают** `downto` (`WAI:2117-2122`), донор
///    удаляется из `armyList` (`WAI:2124-2125`) — удаление делает
///    вызывающий [`try_merge_armies`];
/// 2. **позиция и фронт** — [`army_central_pos_and_dir`] (`WAI:2129`);
/// 3. **обе армии сухопутные** (`WAI:2131`) — у нас ВСЕГДА: в армию берётся
///    только `is_land_combat`, а водных армий ИИ не собирает вовсе. Гейт
///    назван, кода не требует;
/// 4. **подтяжка к врагу** — [`army::merge_approach`] (`WAI:2133-2182`);
/// 5. **`setPos`** — `_ai_SetArmyPosition(..., dirX, dirZ, move_mode_default)`
///    (`WAI:2185-2186`): фронт здесь передаётся ЯВНО, а не выводится из
///    движения, поэтому идёт через [`order_army_dir`].
///
/// Гейты `pMainArmy <> nil`, `pArmy <> nil` и «один игрок» (`WAI:2110`)
/// выполняются построением: армии берутся из списка одного бота.
/// `pEnemyInfo <> nil` (`WAI:2114`) — у нас это «кластеры посчитаны», список
/// может быть и пустым.
fn army_join(
    w: &mut World,
    main: &mut Army,
    donor: &Army,
    city: V2,
    city_region: i32,
    clusters: &[army::Cluster],
    set_pos: bool,
) {
    // `for i := fSquadList.GetCount-1 downto 0 do _ai_ArmyAddSquad`
    // (`WAI:2117-2121`): отряды донора добавляются В ОБРАТНОМ порядке.
    for el in army_elements(w, &donor.members).into_iter().rev() {
        main.members.extend(el);
    }
    let (mut pos, dir) = army_central_pos_and_dir(w, &main.members);
    if let Some(p) = army::merge_approach(city, city_region, pos, clusters) {
        pos = p;
    }
    if set_pos {
        main.target = Some(pos);
        // `gc_obj_order_move_mode_default` (`WAI:2186`) — слитая армия идёт
        // БЕЗ агрессии.
        let placed = order_army_dir(w, &main.members.clone(), pos, dir, false);
        remember_top_zone(w, main, placed);
    }
}

/// Блок «проверить, не слиться ли с другой армией» — `WAI:2287-2330`, самое
/// начало `_ai_ArmyMakeLandBattleLink`. Возвращает `true`, если слияние
/// состоялось: у оригинала за ним стои́т `exit` (`WAI:2308`), то есть марша в
/// этот заход уже не будет.
///
/// ```text
/// myZone >= 0 и _ai_ArmyCanMerge(pArmy)                        WAI:2287
/// для армий С КОНЦА (downto), кроме себя:                      WAI:2292-2293
///    fSpec совпал, не fSpecialOrder, приказ не buildmine,      WAI:2299
///    fTopZone >= 0, _ai_ArmyCanMerge                           WAI:2300
///    dist = TopologyGetZonesGraphDist(myZone, его, -1)         WAI:2302
///    dist >= 0 и dist <= 3 → _ai_ArmyJoin(…, true); exit       WAI:2305-2309
///    иначе, если у него отрядов НЕ МЕНЬШЕ → nearArmyZone       WAI:2311-2318
/// ```
///
/// # Что названо, а не перенесено
///
/// * **`_ai_ArmyCanMerge`** (`WAI:2057-2104`) в нашем срезе ТОЖДЕСТВЕННО
///   ИСТИНЕН: он проверяет `not _ai_ArmyTooStrong` (у нас это
///   [`army_too_strong`], требующий > 3 отрядов) и «отряды не расползлись»,
///   а при `sqCount = 1` сразу отдаёт `true` (`WAI:2069-2070`). Отрядов ИИ не
///   собирает (`_ai_CreateMinimalArmy`, долг N-K38), поэтому у армии ровно
///   один элемент;
/// * **`fSpecialOrder`** (`WAI:2299`) — всегда `false`, разбор в
///   `docs/design/nk78-army-approach.md` §1;
/// * **`fOrder.iType <> gc_ai_armyorder_buildmine`** (`WAI:2299`,
///   «Suvorov do not merge mine builders») — приказа `buildmine` у нас нет:
///   `_ai_ProgressMineBuilders` не перенесён;
/// * **`nearArmyZone`** (`WAI:2313-2317`) — единственный его потребитель
///   `WAI:2491` (куда идёт ЧИСТО АРТИЛЛЕРИЙСКАЯ армия) не перенесён, писать
///   некуда;
/// * **`WAI:2321-2326`** — второй вызов `_ai_ArmyJoin` ЗАКОММЕНТИРОВАН
///   фигурными скобками, это мёртвый код. Спека §14.4 числит его живым
///   («вызовы `WAI:2307`/`WAI:2324`») — проверено, `WAI:2324` мёртв.
///
/// `fSpec` (`WAI:2299`) читается как [`Army::army_type`]:
/// `_ai_GetUnitArmySpec` (`AIL:104-120`) выводит `fSpec` из `usage`, а тип
/// армии у нас собирается по тому же `usage`.
fn try_merge_armies(
    w: &mut World,
    ai: &mut AiState,
    me: usize,
    city: V2,
    city_region: i32,
    clusters: &[army::Cluster],
) -> Option<usize> {
    let my_zone = ai.armies[me].top_zone?;
    let my_type = ai.armies[me].army_type;
    // `for army := armyList.GetCount-1 downto 0` (`WAI:2292`).
    let mut found: Option<usize> = None;
    for other in (0..ai.armies.len()).rev() {
        if other == me {
            continue;
        }
        let a = &ai.armies[other];
        if a.army_type != my_type {
            continue;
        }
        let Some(its_zone) = a.top_zone else {
            continue;
        };

        let dist = w.zones().graph_dist(my_zone, its_zone, -1);
        // `if dist >= 0 then if dist <= gc_ai_MergeArmyDist` (`WAI:2303-2305`):
        // `-1` от `graph_dist` — «пути нет», он гейт не проходит.
        if (0..=army::MERGE_ARMY_DIST).contains(&dist) {
            found = Some(other);
            break;
        }
    }
    let other = found?;
    let donor = ai.armies.remove(other);
    let me = if other < me { me - 1 } else { me };
    let mut main = std::mem::replace(&mut ai.armies[me], Army::empty());
    army_join(w, &mut main, &donor, city, city_region, clusters, true);
    ai.armies[me] = main;
    Some(me)
}

/// `_ai_ArmyBitva(pArmy, posX, posZ)` (`WAI:1140-1189`) — «развернуться в бой»:
/// армия признаёт, что дерётся, и идёт к точке `pos` В РЕЖИМЕ АТАКИ.
///
/// Зовётся из `_ai_ExecuteArmies` (`WAI:4117`), когда `_ai_CheckArmyBitva`
/// нашла врага ближе `gc_ai_ArmyBattleDist`. Кирпич N-K78.
///
/// Процедура делает СЕМЬ вещей; ниже — каждая, перенесённая или названная.
///
/// 1. **`pArmy <> nil`** (`WAI:1145`) — у нас армия по построению есть.
/// 2. **`not fSpecialOrder`** (`WAI:1145`) — гейт «у армии особый приказ».
///    `fSpecialOrder := true` в игре ставится РОВНО ДВАЖДЫ: диверсионной
///    (`WAI:2775`) и агрессорской (`WAI:3456`) армии, и НИГДЕ не снимается
///    обратно (проверено `grep fSpecialOrder` по всем скриптам). Ни тех, ни
///    других армий наш ИИ не создаёт, поэтому флаг в срезе всегда `false`, а
///    гейт — тождественно пропускающий; поля не заводим. Побочное следствие
///    этого гейта разобрано в `docs/design/nk78-army-approach.md`: у
///    `_ai_ArmyAgressorLink` (`WAI:3488`) вызов `_ai_ArmyBitva` МЁРТВ.
/// 3. **`fOrder.iType <> gc_ai_armyorder_bitva`** (`WAI:1145`) — «уже
///    дерусь, второй раз не разворачиваться». НЕ перенесён, и это
///    сознательно: `fOrder.iType` — вход в диспетчер `_ai_ExecuteArmies`
///    (`WAI:4088`), и выход из `bitva` у оригинала есть, но его дают
///    ещё четыре неперенесённые процедуры (`_ai_ArmyBitvaProgress`,
///    `_ai_ArmyCancelOrders`, `_ai_ArmyClearOrder`, `_ai_ArmyAlign`) и ветка
///    диспетчера `WAI:4190-4200`. Перенести ОДИН гейт без выхода —
///    значит намертво выключить шаг 2 после первого срабатывания. Разбор
///    и цена — `docs/design/nk78-army-approach.md` §4.
/// 4. **`bitva` — есть ли хоть один ЖИВОЙ боец** (`WAI:1149-1163`): перенесён
///    буквально. В нашем срезе всегда `true`: мёртвых вычищает [`military`] в
///    начале захода, а пустые армии распускает.
/// 5. **`bSearchEnemy := true` всем** (`WAI:1167-1178`) — перенесён. Заметьте
///    буквальность: гейта `bDead` в этом цикле НЕТ (в отличие от цикла выше),
///    флаг ставится и мёртвым; у нас мёртвых в списке уже нет.
/// 6. **`fOrder.tag := 0`** (`WAI:1181`) — `tag` хранит `mode` ветки
///    `count > 0` (`WAI:1070`), а читает его только `_ai_ArmyBitvaProgress`
///    (`WAI:1107`), не перенесённый. Поля у [`Army`] нет — писать некуда,
///    обнулять нечего.
/// 7. **`fLastBattleTime := GetGameTime`** (`WAI:1182`) — единственный
///    читатель тот же `_ai_ArmyBitvaProgress` (`WAI:1122`, интервал
///    `gc_ai_BitvaInterval = 8`, `dmscript.global:478`). Не перенесён вместе с
///    ним.
///
/// Ветка `else` (`WAI:1185-1187`, «живых нет — приказ `none`») недостижима по
/// пункту 4 и не перенесена.
fn army_bitva(w: &mut World, arm: &mut Army, pos: V2) {
    // `bitva` (`WAI:1149-1163`).
    if !arm.members.iter().any(|id| w.unit(*id).is_some()) {
        return;
    }
    // `TObj(pObj).bsearchenemy := True` (`WAI:1176`).
    for id in &arm.members {
        if let Some(u) = w.unit_mut(*id) {
            u.search_enemy = true;
        }
    }
    // `_ai_ArmyBitvaLinkExt(pArmy, true, posX, posZ)` (`WAI:1183`).
    army_bitva_link_ext(w, arm, true, pos);
}

/// `_ai_ArmyBitvaLinkExt(pArmy, setPos, x, z)` (`WAI:996-1098`) целиком:
/// разбор целей ([`army_battle_link`]) и ОБЕ ветки исхода.
///
/// * `count > 0` (`WAI:1068-1086`) — приказ в центр масс целей, режим по
///   `mode`; цель захвата — в [`Army::capture_target`];
/// * `count = 0` и `setPos` (`WAI:1090-1091`) — приказ в `pos`
///   `gc_obj_order_move_mode_attack`. ЭТО и есть подход к врагу, ради
///   которого заведён кирпич N-K78;
/// * `count = 0` и `not setPos` (`WAI:1093`) — `_ai_ArmyCancelOrders`
///   (`AIL:1330-1364`: снять у бойцов приказы `attackobj`/`attackpoint`,
///   погасить `bsearchenemy` неартиллерийским, `_ai_ArmyClearOrder` и
///   `_ai_ArmyAlign`). Не перенесён: он живёт в ветке диспетчера
///   `gc_ai_armyorder_bitva` (`WAI:4196`), которой у нас нет (см. пункт 3
///   у [`army_bitva`]).
///
/// Возвращает `true`, если приказ выдан.
fn army_bitva_link_ext(w: &mut World, arm: &mut Army, set_pos: bool, pos: V2) -> bool {
    if let Some((goal, attack, capture)) = army_battle_link(w, &arm.members) {
        arm.target = Some(goal);
        // `_unit_SetArmyOrderTarget` (`WAI:1078`, `:1084`).
        arm.capture_target = capture;
        let ids: Vec<UnitId> = arm.members.clone();
        let placed = order_army(w, &ids, goal, attack);
        remember_top_zone(w, arm, placed);
        return true;
    }
    if set_pos {
        arm.target = Some(pos);
        let ids: Vec<UnitId> = arm.members.clone();
        // `gc_obj_order_move_mode_attack` (`WAI:1091`).
        let placed = order_army(w, &ids, pos, true);
        remember_top_zone(w, arm, placed);
        return true;
    }
    false
}

/// `_ai_ArmyBitvaLinkExt` (`units/global.inc/progresswarai.inc:996-1098`) —
/// ЕДИНСТВЕННЫЙ «приказ захвата» в игре (спека `capture-ally-army.md` §3.8).
///
/// Армия смотрит, у кого из бойцов есть цель, и решает одним числом `mode`:
///
/// ```text
/// kill := (orders[0].iType = attackobj)              // WAI:1038
/// если kill → mode := 0
/// иначе:  если у цели bCapture → kill := true        // :1044-1045
///         если mode < 0 → enHnd := цель; mode := 1   // :1047-1051
/// если kill → накопить позицию цели, count += 1      // :1054-1061
///
/// count > 0:  mode = 0 → центр масс, move_mode_attack   // :1078-1079
///             mode = 1 → центр масс, move_mode_default  // :1084-1085
/// ```
///
/// То есть «армия идёт захватывать» — это движение в **центр масс целей БЕЗ
/// агрессии**: `mode = 1` возможен только когда ни у одного бойца нет ПРИКАЗА
/// `attackobj`, а накопить центр некому, кроме бойцов с захватываемой целью.
///
/// Возвращает `(точка, режим_атаки, цель_захвата)`; `None` — `count = 0`, то
/// есть решать нечего и работает ветка «идти на кластер» (`setPos`,
/// `WAI:1091`). Цель захвата — `enHnd` оригинала (`WAI:1049`): она
/// запоминается ПЕРВЫМ бойцом, у которого цель нашлась, а приказа `attackobj`
/// нет (`mode < 0`), и в ветке `mode = 0` не используется вовсе.
///
/// # Дыра, которой НЕТ: `kill` из `orders[0]`
///
/// Ревизия N-R7 числила расхождением то, что `kill` берётся из `orders[0]`
/// (`WAI:1038`), а цель — из `orders[curOrder]` (`WAI:1024-1026`). Внутри
/// ЭТОЙ процедуры это ОДИН И ТОТ ЖЕ слот: `_unit_GetCurrentOrder`
/// (`unit.script:7378-7400`) отдаёт единицу ТОЛЬКО для артиллерии бота с
/// ненулевым `attackDelay`, а артиллерию гейт `not bArtillery` (`WAI:1018`)
/// в цикл не пускает. У нас [`crate::world::Unit::order`] и есть `orders[0]`
/// (очередь — слоты 1..11), так что читается ровно то же самое.
///
/// # Чего в этом срезе нет
///
/// * **Залп лучников в хвосте** (`WAI:1095-1096`): оригинал БЕЗУСЛОВНО зовёт
///   `_ai_ArmyHandleArchers(pArmy, 1000000)` последней строкой, с пометкой
///   автора `// IMPORTANT CHANGE`, и результат выбрасывает. Это не микродыра,
///   а весь кирпич N-K50 целиком: функция (`ai.script:1572-1629`) собирает
///   лучников армии, считает центр с весом 16 у лучника против 1 у прочих,
///   зовёт `_ai_GetBestVictimForArchers` и раздаёт ВСЕМ лучникам одну цель с
///   `bLockTrg`. Выбора жертвы у нас нет, значит звать нечего: перенесён
///   только вызов был бы пустым местом. Радиус `1000000` — просто «без
///   ограничения расстояния» (ср. `WAI:2232`, где он `18 * ArcherArrayFactor`).
/// * **Артиллерия как цель**: наш `combat::acquire` не берёт в `chase` того,
///   кого не может убить (`can_kill`, `combat.rs:1478`), а предпочтение
///   захватываемой цели `_unit_TestCapture` — запись `sim.search-enemy`, она
///   не перенесена. Поэтому `mode = 1` в ядре достижим через ЗАХВАТЫВАЕМОГО
///   КРЕСТЬЯНИНА (его убить можно, значит он попадает в `chase`), но не через
///   вражескую пушку. Долг записан в `docs/design/nk12-capture-trade.md`.
fn army_battle_link(
    w: &World,
    members: &[UnitId],
) -> Option<(V2, bool, Option<crate::world::Target>)> {
    let mut mode: i8 = -1;
    let mut sum = V2::ZERO;
    let mut count: i64 = 0;
    // `enHnd` (`WAI:1005`, `:1049`): цель ветки захвата.
    let mut capture: Option<crate::world::Target> = None;
    for id in members {
        let Some(u) = w.unit(*id) else { continue };
        let class = &w.classes[u.class as usize];
        // `not bArtillery and not bPriest and usage <> archer and usage <>
        // grenadier` (`WAI:1018`).
        if class.is_artillery()
            || class.bpriest
            || class.usage == USAGE_ARCHER
            || class.usage == USAGE_GRENADIER
        {
            continue;
        }
        // Цель: приказ `attackobj` (`:1021-1027`), иначе самопоиск
        // (`:1029-1034`) — у нас его результат уже лежит в `chase`.
        let (target, explicit) = match u.order {
            crate::world::Order::Attack { target, .. } => (Some(target), true),
            _ => (u.chase, false),
        };
        let Some(t) = target else { continue };
        let Some(pos) = w.target_pos(t) else { continue };
        let mut kill = explicit;
        if kill {
            mode = 0;
        } else {
            if capturable(w, t) {
                kill = true;
            }
            if mode < 0 {
                // `enHnd := trgHnd; mode := 1` (`WAI:1049-1050`) — запоминает
                // ПЕРВЫЙ такой боец, дальше `mode` уже не отрицательный.
                capture = Some(t);
                mode = 1;
            }
        }
        if kill {
            sum = sum + pos;
            count += 1;
        }
    }
    if count == 0 {
        return None;
    }
    // `mode = 0` — цель захвата обнуляется (`_unit_SetArmyOrderTarget(pArmy, 0)`,
    // `WAI:1078`).
    let capture = if mode == 0 { None } else { capture };
    Some((V2::new(sum.x / count, sum.y / count), mode == 0, capture))
}

/// `objprop.bCapture` цели (`WAI:1044`): юнит или здание, которое можно
/// ЗАБРАТЬ. У недостроя флага нет, но захватывается он всегда
/// (`bld/nothing.inc:298-304`), поэтому считается захватываемым и здесь.
fn capturable(w: &World, t: crate::world::Target) -> bool {
    match t {
        crate::world::Target::Unit(id) => w
            .unit(id)
            .is_some_and(|u| w.classes[u.class as usize].bcapture),
        crate::world::Target::Building(id) => w
            .building(id)
            .is_some_and(|b| !b.built || w.building_classes[b.class as usize].bcapture),
    }
}

/// Сухопутный боевой `usage` (в армию берутся не крестьяне, не корабли).
fn is_land_combat(usage: i64) -> bool {
    let at = army_type_by_usage(usage);
    !(at < 0
        || at == army_type::PEASANT as i8
        || at == army_type::WEAKUNIT as i8
        || at >= army_type::GALLEY as i8)
}

/// Центр масс группы юнитов (среднее позиций живых).
fn center_of_mass(w: &World, members: &[UnitId]) -> V2 {
    let mut sum = V2::ZERO;
    let mut n = 0i64;
    for id in members {
        if let Some(u) = w.unit(*id) {
            sum = sum + u.pos;
            n += 1;
        }
    }
    if n == 0 {
        return V2::ZERO;
    }
    V2::new(sum.x / n, sum.y / n)
}

/// Все живые построенные здания бота (`BuildingId` с актуальным generation).
pub(crate) fn bot_buildings(w: &World, bot: u8) -> Vec<crate::building::BuildingId> {
    w.buildings
        .iter()
        .enumerate()
        .filter(|(_, b)| b.alive && b.built && b.owner == bot)
        .map(|(i, b)| crate::building::BuildingId {
            index: i as u32,
            generation: b.generation,
        })
        .collect()
}

/// Первый класс с данным `usage`.
fn class_with_usage(w: &World, usage: i64) -> Option<u16> {
    w.classes
        .iter()
        .position(|c| c.usage == usage)
        .map(|i| i as u16)
}

/// Сколько единиц `class` уже в очередях зданий бота (конечные — по остатку,
/// бесконечные — как «много», чтобы не переполнять очередь).
pub(crate) fn in_production(w: &World, bot: u8, class: u16) -> u32 {
    let mut n = 0u32;
    for b in &w.buildings {
        if !b.alive || b.owner != bot {
            continue;
        }
        for o in &b.orders {
            if o.class == class {
                n += if o.is_infinite() {
                    1_000
                } else {
                    o.amount.max(0) as u32
                };
            }
        }
    }
    n
}

/// Задел: армия «слишком сильна» (`_ai_ArmyTooStrong`, WAI:2040) — не тянет
/// подкрепление. Пока не влияет (слияния нет), но формула зафиксирована.
#[allow(dead_code)]
fn army_too_strong(force: i64, squads: usize, max_army_force: i64) -> bool {
    squads > 3 && force > max_army_force
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::army::{max_dist, Cluster};
    use crate::class::UnitClass;
    use crate::fx::Fx;
    use crate::map::Map;

    fn combat_class(sid: &str, usage: i64, aiforce: i64) -> UnitClass {
        let mut c = crate::scenario::m1_classes()[0].clone();
        c.sid = sid.into();
        c.usage = usage;
        c.aiforce = aiforce;
        c
    }

    /// Армия-заготовка для тестов: тип 0, приказов ещё не было.
    fn test_army(ids: &[UnitId]) -> super::Army {
        super::Army {
            members: ids.to_vec(),
            army_type: 0,
            target: None,
            capture_target: None,
            top_zone: None,
        }
    }

    /// Тот же мир, но карта крупнее — чтобы зон было несколько.
    fn bot_world_big() -> World {
        let classes = vec![combat_class("cav", 22, 50)];
        let mut w = World::new(7, Map::open(96, 96), classes);
        w.start_match(&[0, 1]);
        w.player_mut(0).bot = true;
        w
    }

    /// Мир: bot=0 против врага=1, открытая карта, матч объявлен.
    fn bot_world() -> World {
        // classes: [0]=cavalry(hardhorse) force50 — порог армии 16.
        let classes = vec![combat_class("cav", 22, 50)];
        let mut w = World::new(7, Map::open(64, 64), classes);
        w.start_match(&[0, 1]);
        w.player_mut(0).bot = true;
        w
    }

    // ---- состояние ИИ в снапшоте (кирпич N-K56) --------------------------

    /// `AiState`, у которого КАЖДОЕ поле отличается от умолчания.
    ///
    /// Литерал ИСЧЕРПЫВАЮЩИЙ (без `..Default::default()`) намеренно: добавили
    /// поле в состояние ИИ — тест перестал компилироваться, и его придётся
    /// вписать сюда, а значит и проверить снапшотом. Это и есть машинная
    /// защита правила «всё состояние — в `World`» (CLAUDE.md № 4) для `AiState`.
    fn filled_state() -> AiState {
        AiState {
            armies: vec![Army {
                top_zone: None,
                members: vec![UnitId {
                    index: 3,
                    generation: 1,
                }],
                army_type: 2,
                target: Some(V2::new(Fx::from_num(7), Fx::from_num(9))),
                capture_target: Some(crate::world::Target::Unit(UnitId {
                    index: 5,
                    generation: 2,
                })),
            }],
            center_found: true,
            center: V2::new(Fx::from_num(11), Fx::from_num(13)),
            init_tick: 4242,
            era: 1,
            projects: vec![Project {
                class: 5,
                role: 7,
                near: V2::new(Fx::from_num(1), Fx::from_num(2)),
                site: None,
                min_peasants: 3,
                max_peasants: 8,
                peasants_called: true,
                called: 2,
                attempts: 4,
                max_try_dist: 21,
            }],
            flags: 0b1010_1010,
            units_taken: vec![(4, 17)],
            agressors_sent: 1,
        }
    }

    /// Все поля `AiState` доезжают до снапшота И до state-hash.
    ///
    /// Проверка двойная: (а) после `save`/`load` состояние равно исходному —
    /// значит ни одно поле не потерялось при сериализации; (б) хэш мира с
    /// заполненным состоянием отличается от хэша мира с пустым — значит
    /// состояние вообще участвует в сверке (иначе рассинхрон реджойна не
    /// поймается).
    #[test]
    fn every_ai_state_field_reaches_the_snapshot() {
        let plain = bot_world();
        let mut w = bot_world();
        w.player_mut(0).ai = filled_state();
        assert_ne!(
            crate::snapshot::state_hash(&w),
            crate::snapshot::state_hash(&plain),
            "состояние ИИ не участвует в state-hash"
        );
        let bytes = crate::snapshot::save(&w).unwrap();
        let back = crate::snapshot::load(&bytes).unwrap();
        assert_eq!(
            back.player(0).ai(),
            &filled_state(),
            "поле состояния ИИ не пережило снапшот"
        );
    }

    /// Каждое поле по отдельности меняет state-hash: сравнение целого
    /// `AiState` выше поймало бы потерю при сериализации, а это — потерю в
    /// самом хэше (например, если хэш считается по выборке полей).
    #[test]
    fn each_ai_field_moves_the_state_hash() {
        let base = crate::snapshot::state_hash(&bot_world());
        let full = filled_state();
        // Каждый зонд — пустое состояние ПЛЮС одно поле.
        let probes: Vec<(&str, AiState)> = vec![
            (
                "armies",
                AiState {
                    armies: full.armies.clone(),
                    ..AiState::default()
                },
            ),
            (
                "center_found",
                AiState {
                    center_found: true,
                    ..AiState::default()
                },
            ),
            (
                "center",
                AiState {
                    center: full.center,
                    ..AiState::default()
                },
            ),
            (
                "init_tick",
                AiState {
                    init_tick: full.init_tick,
                    ..AiState::default()
                },
            ),
            (
                "era",
                AiState {
                    era: full.era,
                    ..AiState::default()
                },
            ),
            (
                "projects",
                AiState {
                    projects: full.projects.clone(),
                    ..AiState::default()
                },
            ),
            (
                "flags",
                AiState {
                    flags: full.flags,
                    ..AiState::default()
                },
            ),
            (
                "units_taken",
                AiState {
                    units_taken: full.units_taken.clone(),
                    ..AiState::default()
                },
            ),
            (
                "agressors_sent",
                AiState {
                    agressors_sent: full.agressors_sent,
                    ..AiState::default()
                },
            ),
        ];
        for (name, state) in probes {
            let mut w = bot_world();
            w.player_mut(0).ai = state;
            assert_ne!(
                crate::snapshot::state_hash(&w),
                base,
                "поле {name} не влияет на state-hash"
            );
        }
    }

    /// `WAI:3562`: гейт рейда — не мирное время, рейда ещё не было и
    /// агрессоров не меньше `gc_ai_AgressorsCount = 5` (`G:474`). Сцена стои́т
    /// РЯДОМ с границей: четверо — рано, пятеро — пора.
    #[test]
    fn the_raid_gate_needs_five() {
        assert!(!send_agressors_gate(false, 0, 4), "четверых мало");
        assert!(send_agressors_gate(false, 0, 5), "пятеро — пора");
        assert!(!send_agressors_gate(true, 0, 9), "в мирное время не ходят");
        assert!(!send_agressors_gate(false, 1, 9), "рейд уже был");
    }

    /// БАГ оригинала (`WAI:3564-3567`): счётчик растёт ДО сборки армии,
    /// поэтому провал сборки (`_ai_CreateAgressorArmy` вернула `nil`, потому
    /// что бойцов в нормальном состоянии меньше пяти) закрывает гейт НАВСЕГДА
    /// — второго рейда у бота не будет.
    #[test]
    fn the_raid_is_lost_when_the_army_fails() {
        let mut ai = AiState::default();
        // Заход первый: гейт открыт, счётчик взведён, армия НЕ собралась.
        assert!(send_agressors_gate(false, ai.agressors_sent, 9));
        ai.mark_agressors_sent();
        let army_built = false;
        assert!(!army_built, "сборка провалилась (`WAI:3533`)");
        // Заход второй: агрессоров сколько угодно — гейт уже закрыт.
        assert!(
            !send_agressors_gate(false, ai.agressors_sent, 99),
            "рейд потерян навсегда — это баг оригинала, а не наш"
        );
    }

    // ---- N-K59: слияние армий (`WAI:2287-2330` -> `_ai_ArmyJoin`) --------

    /// Армия из `ids` с уже выданным приказом: `fTopZone` = зона её позиции.
    fn army_with_zone(w: &mut World, ids: &[UnitId], at: V2) -> super::Army {
        let z = w.zone_at(at).expect("точка внутри зоны");
        super::Army {
            members: ids.to_vec(),
            army_type: 0,
            target: None,
            capture_target: None,
            top_zone: Some(z),
        }
    }

    /// ГЛАВНОЕ кирпича N-K59: две армии одного типа в пределах
    /// `gc_ai_MergeArmyDist = 3` связей зон сливаются в ОДНУ, и все бойцы
    /// донора оказываются в ней.
    #[test]
    fn two_nearby_armies_merge_into_one() {
        let mut w = bot_world_big();
        let a: Vec<UnitId> = (0..2)
            .map(|k| w.spawn(0, 0, Map::tile_center(8 + k, 8)))
            .collect();
        let b: Vec<UnitId> = (0..2)
            .map(|k| w.spawn(0, 0, Map::tile_center(12 + k, 8)))
            .collect();
        let arm_a = army_with_zone(&mut w, &a, Map::tile_center(8, 8));
        let arm_b = army_with_zone(&mut w, &b, Map::tile_center(12, 8));
        w.player_mut(0).ai.armies.push(arm_a);
        w.player_mut(0).ai.armies.push(arm_b);
        super::military(&mut w, 0);
        let armies = &w.player(0).ai.armies;
        assert_eq!(armies.len(), 1, "две армии стали одной");
        let m = &armies[0];
        assert_eq!(m.members.len(), 4, "все четверо в слитой армии");
        for id in a.iter().chain(b.iter()) {
            assert!(m.members.contains(id), "боец {id:?} не потерялся");
        }
        // `setPos = true` (`WAI:2307`) — слитая армия получает приказ.
        for id in &m.members {
            let crate::world::Order::Move { attack, .. } = w.unit(*id).expect("жив").order
            else {
                panic!("приказ движения")
            };
            assert!(!attack, "слияние идёт `move_mode_default` (`WAI:2186`)");
        }
        assert!(m.top_zone.is_some(), "`fTopZone` обновлён приказом");
    }

    /// `fSpec` донора обязан совпасть (`WAI:2299`). У нас `fSpec` читается как
    /// тип армии: `_ai_GetUnitArmySpec` (`AIL:104-120`) выводит его из
    /// `usage`, по которому собирается и тип.
    #[test]
    fn armies_of_different_types_do_not_merge() {
        let mut w = bot_world_big();
        let a: Vec<UnitId> = (0..2)
            .map(|k| w.spawn(0, 0, Map::tile_center(8 + k, 8)))
            .collect();
        let b: Vec<UnitId> = (0..2)
            .map(|k| w.spawn(0, 0, Map::tile_center(12 + k, 8)))
            .collect();
        let arm_a = army_with_zone(&mut w, &a, Map::tile_center(8, 8));
        let mut arm_b = army_with_zone(&mut w, &b, Map::tile_center(12, 8));
        arm_b.army_type = 1;
        w.player_mut(0).ai.armies.push(arm_a);
        w.player_mut(0).ai.armies.push(arm_b);
        super::military(&mut w, 0);
        assert_eq!(
            w.player(0).ai.armies.len(),
            2,
            "разный `fSpec` — слияния нет"
        );
    }

    /// `fTopZone >= 0` (`WAI:2287`, `:2300`): армия, которой ещё НЕ ДАВАЛИ
    /// приказа, в слиянии не участвует. У оригинала свежая `TArmy` начинает с
    /// `fTopZone := -1` (`classes.script:1212`), у нас это [`None`].
    #[test]
    fn an_army_without_an_order_does_not_merge() {
        let mut w = bot_world_big();
        let a: Vec<UnitId> = (0..2)
            .map(|k| w.spawn(0, 0, Map::tile_center(8 + k, 8)))
            .collect();
        let b: Vec<UnitId> = (0..2)
            .map(|k| w.spawn(0, 0, Map::tile_center(12 + k, 8)))
            .collect();
        let arm_a = army_with_zone(&mut w, &a, Map::tile_center(8, 8));
        let mut arm_b = army_with_zone(&mut w, &b, Map::tile_center(12, 8));
        arm_b.top_zone = None;
        w.player_mut(0).ai.armies.push(arm_a);
        w.player_mut(0).ai.armies.push(arm_b);
        super::military(&mut w, 0);
        assert_eq!(
            w.player(0).ai.armies.len(),
            2,
            "без приказа зоны нет — сливаться не с чем"
        );
    }

    /// Далёкая армия не сливается: `TopologyGetZonesGraphDist > 3`
    /// (`WAI:2302-2305`).
    #[test]
    fn a_far_army_does_not_merge() {
        let mut w = bot_world_big();
        let a: Vec<UnitId> = (0..2)
            .map(|k| w.spawn(0, 0, Map::tile_center(4 + k, 4)))
            .collect();
        let b: Vec<UnitId> = (0..2)
            .map(|k| w.spawn(0, 0, Map::tile_center(90 + k, 90)))
            .collect();
        let za = w.zone_at(Map::tile_center(4, 4)).expect("зона");
        let zb = w.zone_at(Map::tile_center(90, 90)).expect("зона");
        assert!(
            w.zones().graph_dist(za, zb, -1) > super::army::MERGE_ARMY_DIST,
            "сцена: между армиями больше трёх связей"
        );
        let arm_a = army_with_zone(&mut w, &a, Map::tile_center(4, 4));
        let arm_b = army_with_zone(&mut w, &b, Map::tile_center(90, 90));
        w.player_mut(0).ai.armies.push(arm_a);
        w.player_mut(0).ai.armies.push(arm_b);
        super::military(&mut w, 0);
        assert_eq!(
            w.player(0).ai.armies.len(),
            2,
            "слишком далеко — не слились"
        );
    }

    /// Позиция слитой армии — ВЗВЕШЕННЫЙ ЧИСЛОМ ЮНИТОВ центр
    /// (`_ai_GetArmyCentralPosAndDir`, `AIL:590-591`, `:601-602`), а не среднее
    /// по ОТРЯДАМ. Мутант «вес у всех по единице» краснит тест.
    #[test]
    fn the_merged_position_is_weighted_by_headcount() {
        let mut w = bot_world_big();
        // Отряд из ТРЁХ слева и ОДИН свободный справа — два элемента
        // разного размера, именно на них вес и виден.
        let ids: Vec<UnitId> = (0..3)
            .map(|k| w.spawn(0, 0, Map::tile_center(8, 8 + k)))
            .collect();
        for id in &ids {
            w.unit_mut(*id).expect("жив").squad = Some(3);
        }
        let lone = w.spawn(0, 0, Map::tile_center(20, 9));
        let mut all = ids.clone();
        all.push(lone);
        let (pos, dir) = super::army_central_pos_and_dir(&w, &all);
        // (8.5*3 + 20.5)/4 = 11.5, а не (8.5+20.5)/2 = 14.5.
        assert_eq!(
            pos.x,
            Fx::from_num(23) / 2,
            "центр взвешен ЧИСЛОМ БОЙЦОВ, а не числом элементов"
        );
        // Фронта ни у одного настоящего отряда нет (отряд 3 не собран) —
        // работает ветка вырождения (1, 0) (`AIL:612-615`).
        assert_eq!(
            dir,
            V2::new(Fx::ONE, Fx::ZERO),
            "вырожденный фронт — (1, 0)"
        );
    }

    // ---- N-K78: армия дошла до врага и подходит В РЕЖИМЕ АТАКИ ----

    /// Кластер-заготовка для тестов [`crate::army::check_army_bitva`]:
    /// одна клетка кавалерии в регионе 0.
    fn cav_cluster(min_x: i32, max_x: i32, min_y: i32, max_y: i32) -> Cluster {
        Cluster {
            cavalry: 1,
            land_count: 1,
            min_x,
            max_x,
            min_y,
            max_y,
            region: 0,
            ..Default::default()
        }
    }

    /// Порог `gc_ai_ArmyBattleDist` сравнивается СТРОГО (`minDist < batDist`,
    /// `WAI:454`): ровно на пороге боя ещё нет.
    #[test]
    fn the_battle_distance_is_a_strict_threshold() {
        let pos = Map::tile_center(20, 20);
        let far = [cav_cluster(10, 10, 5, 5)];
        // Расстояние ровно 5 ячеек: sx ≈ 5.125, кластер по x левее на 5.
        let d = crate::army::dist_to_cluster(pos, 0, &far[0]);
        assert!(
            d > Fx::from_num(4) && d < Fx::from_num(6),
            "сцена: кластер около пяти ячеек, а порог — четыре"
        );
        assert_eq!(
            super::army::check_army_bitva(pos, 0, false, false, true, d, &far),
            None,
            "ровно на пороге боя ещё нет"
        );
        assert!(
            super::army::check_army_bitva(pos, 0, false, false, true, d + Fx::DELTA, &far)
                .is_some(),
            "на волосок ближе — уже бой"
        );
        assert_eq!(
            super::army::check_army_bitva(
                pos,
                0,
                false,
                false,
                true,
                Fx::from_num(crate::army::ARMY_BATTLE_DIST),
                &far
            ),
            None,
            "штатный порог 4 ячейки этот кластер не достаёт"
        );
    }

    /// `downto` (`WAI:432`) + строгое `<` (`WAI:445`): при РАВНОМ расстоянии
    /// побеждает кластер со СТАРШИМ индексом. Мутант «обход от нуля вверх»
    /// краснит тест.
    #[test]
    fn equal_distance_goes_to_the_last_cluster() {
        // sx = sy = 5.125 (тайл 20). Кластеры зеркальны по осям: первый
        // ловит `sx` полосой и отстоит по `y`, второй — наоборот.
        let pos = Map::tile_center(20, 20);
        let clusters = [cav_cluster(0, 10, 0, 0), cav_cluster(0, 0, 0, 10)];
        let a = crate::army::dist_to_cluster(pos, 0, &clusters[0]);
        let b = crate::army::dist_to_cluster(pos, 0, &clusters[1]);
        assert_eq!(a, b, "сцена: расстояния равны");
        let got = super::army::check_army_bitva(pos, 0, false, false, true, a + Fx::ONE, &clusters)
            .expect("бой есть");
        assert_eq!(
            got,
            crate::army::cluster_center(&clusters[1]),
            "при равенстве побеждает СТАРШИЙ индекс — обход с конца"
        );
    }

    /// Два фильтра `_ai_CheckArmyBitva`: армия из ОДНИХ пушек в бой не идёт
    /// (`WAI:419`), а кластер без пехоты/стрелков/конницы не повод, пока в
    /// армии нет артиллерии (`WAI:436-437`).
    #[test]
    fn the_composition_filters_of_check_army_bitva() {
        let pos = Map::tile_center(20, 20);
        let near = [cav_cluster(5, 5, 5, 5)];
        let d = Fx::from_num(crate::army::ARMY_BATTLE_DIST);
        assert!(
            super::army::check_army_bitva(pos, 0, false, false, true, d, &near).is_some(),
            "сцена: кластер в пределах боевой дистанции"
        );
        assert_eq!(
            super::army::check_army_bitva(pos, 0, true, true, true, d, &near),
            None,
            "армия из одной артиллерии в бой не разворачивается (`WAI:419`)"
        );
        let mut cannons = near[0].clone();
        cannons.cavalry = 0;
        cannons.cannons = 1;
        let cannons = [cannons];
        assert_eq!(
            super::army::check_army_bitva(pos, 0, false, false, false, d, &cannons),
            None,
            "`checkArt = false` — пушки врага не повод для боя"
        );
        assert!(
            super::army::check_army_bitva(pos, 0, false, false, true, d, &cannons).is_some(),
            "`checkArt = true` — повод (наш вызов, `WAI:4114`)"
        );
        let mut ships = near[0].clone();
        ships.cavalry = 0;
        ships.ships = 1;
        assert_eq!(
            super::army::check_army_bitva(pos, 0, false, false, true, d, &[ships]),
            None,
            "флот в списке родов войск `WAI:436-437` не значится"
        );
    }

    /// ГЛАВНОЕ кирпича N-K78: армия, дошедшая до врага, не встаёт, а идёт на
    /// ЦЕНТР его кластера В РЕЖИМЕ АТАКИ (`WAI:4114-4117` → `_ai_ArmyBitva`
    /// → `_ai_ArmyBitvaLinkExt(setPos = true)` → `WAI:1091`).
    ///
    /// Мутант «убрать шаг 2» краснит тест дважды: приказ становится маршевым
    /// (`attack = false`) и уходит не в кластер, а в центр соседней зоны.
    #[test]
    fn an_army_that_reached_the_enemy_approaches_in_attack_mode() {
        let mut w = bot_world_big();
        let ids: Vec<UnitId> = (0..2)
            .map(|k| w.spawn(0, 0, Map::tile_center(8 + k, 8)))
            .collect();
        // Враг в двух с половиной ячейках — ближе `gc_ai_ArmyBattleDist = 4`.
        w.spawn(1, 0, Map::tile_center(16, 16));
        let center = super::center_of_mass(&w, &ids);
        let clusters = crate::army::enemy_clusters(&mut w, 0);
        assert_eq!(clusters.len(), 1, "сцена: один кластер врага");
        let goal_want = crate::army::cluster_center(&clusters[0]);
        assert!(
            crate::army::dist_to_cluster(center, 0, &clusters[0])
                < Fx::from_num(crate::army::ARMY_BATTLE_DIST),
            "сцена: враг уже в боевой дистанции"
        );
        w.player_mut(0).ai.armies.push(super::Army {
            members: ids.clone(),
            army_type: 0,
            target: None,
            capture_target: None,
            top_zone: None,
        });
        super::military(&mut w, 0);
        for id in &ids {
            let crate::world::Order::Move { goal, attack, .. } = w.unit(*id).expect("жив").order
            else {
                panic!("приказ движения")
            };
            assert!(
                attack,
                "подход к врагу идёт `move_mode_attack` (`WAI:1091`)"
            );
            // Клетка строя разводит двоих на полтайла от точки приказа.
            assert!(
                (goal - goal_want).len() < Fx::from_num(2),
                "цель — ЦЕНТР кластера врага (`WAI:459`), а не шаг по зонам: {goal:?}"
            );
        }
        assert_eq!(
            w.player(0).ai.armies[0].target,
            Some(goal_want),
            "точка приказа армии запомнена"
        );
    }

    /// `TObj(pObj).bsearchenemy := True` всем бойцам (`WAI:1176`) — отдельная
    /// строка `_ai_ArmyBitva`, приказ движения этого флага не ставит
    /// (в отличие от атаки, `player.script:1405`). Мутант «убрать цикл»
    /// краснит тест.
    #[test]
    fn the_approach_turns_search_enemy_back_on() {
        let mut w = bot_world_big();
        let ids: Vec<UnitId> = (0..2)
            .map(|k| w.spawn(0, 0, Map::tile_center(8 + k, 8)))
            .collect();
        w.spawn(1, 0, Map::tile_center(16, 16));
        for id in &ids {
            w.unit_mut(*id).expect("жив").search_enemy = false;
        }
        w.player_mut(0).ai.armies.push(super::Army {
            members: ids.clone(),
            army_type: 0,
            target: None,
            capture_target: None,
            top_zone: None,
        });
        super::military(&mut w, 0);
        for id in &ids {
            assert!(
                w.unit(*id).expect("жив").search_enemy,
                "`bsearchenemy := True` (`WAI:1167-1178`)"
            );
        }
    }

    /// Контрпример к «шаг 2 съел марш»: тот же мир, но враг ДАЛЕКО — работает
    /// прежняя ветка марша, и она по-прежнему без агрессии.
    #[test]
    fn a_far_enemy_still_gets_a_plain_march() {
        let mut w = bot_world_big();
        let ids: Vec<UnitId> = (0..2)
            .map(|k| w.spawn(0, 0, Map::tile_center(8 + k, 8)))
            .collect();
        w.spawn(1, 0, Map::tile_center(88, 8));
        let center = super::center_of_mass(&w, &ids);
        let clusters = crate::army::enemy_clusters(&mut w, 0);
        assert!(
            crate::army::dist_to_cluster(center, 0, &clusters[0])
                > Fx::from_num(crate::army::ARMY_BATTLE_DIST),
            "сцена: враг дальше боевой дистанции"
        );
        w.player_mut(0).ai.armies.push(super::Army {
            members: ids.clone(),
            army_type: 0,
            target: None,
            capture_target: None,
            top_zone: None,
        });
        super::military(&mut w, 0);
        let crate::world::Order::Move { goal, attack, .. } = w.unit(ids[0]).expect("жив").order
        else {
            panic!("приказ движения")
        };
        assert!(!attack, "марш по графу зон — БЕЗ агрессии (`WAI:2687`)");
        assert_ne!(
            goal,
            crate::army::cluster_center(&clusters[0]),
            "и это шаг по зонам, а не подход к кластеру"
        );
    }

    /// Марш к далёкому врагу идёт `move_mode_default`, то есть БЕЗ агрессии
    /// (кирпич N-K77): армия по дороге не ввязывается во всё подряд.
    ///
    /// Соседняя ветка режимы уже различала правильно (атака при `mode = 0`,
    /// `WAI:1079`; отход и захват — `default`), и на её фоне марш выделялся.
    #[test]
    fn the_march_to_a_far_cluster_is_not_an_attack_move() {
        let mut w = bot_world_big();
        let ids: Vec<UnitId> = (0..2)
            .map(|k| w.spawn(0, 0, crate::map::Map::tile_center(8 + k, 8)))
            .collect();
        // Враг далеко: боевой связки нет, работает ветка «иду на кластер».
        w.spawn(1, 0, crate::map::Map::tile_center(88, 8));
        w.player_mut(0).ai.armies.push(super::Army {
            members: ids.clone(),
            army_type: 0,
            target: None,
            capture_target: None,
            top_zone: None,
        });
        super::military(&mut w, 0);
        for id in &ids {
            let crate::world::Order::Move { attack, .. } = w.unit(*id).expect("жив").order
            else {
                panic!("приказ движения")
            };
            assert!(!attack, "марш по графу зон — БЕЗ агрессии (`WAI:3494`)");
        }
    }

    /// ГЕЙТ «стою в опасности» (`WAI:2661-2669`, порог ОДИН): армия под огнём
    /// башни не идёт на врага, а уходит в безопасную зону — даже когда путь
    /// к цели есть.
    #[test]
    fn an_army_under_fire_retreats_instead_of_marching() {
        let mut w = tower_ai_world();
        // Армия — в ячейке башни (опасность 500), враг — далеко, путь есть.
        let ids: Vec<UnitId> = (0..2)
            .map(|k| w.spawn(0, 0, crate::map::Map::tile_center(14 + k, 14)))
            .collect();
        w.spawn(1, 0, crate::map::Map::tile_center(80, 80));
        let start = super::center_of_mass(&w, &ids);
        let tower = crate::map::Map::tile_center(12, 12);
        // Сцена: опасность своей позиции выше ОБОИХ порогов.
        let elements = super::army_elements(&w, &ids).len();
        assert!(
            super::army_danger_here(&w, 0, elements, start) > Fx::from_num(1),
            "сцена: армия стои́т под огнём"
        );
        w.player_mut(0).ai.armies.push(super::Army {
            members: ids.clone(),
            army_type: 0,
            target: None,
            capture_target: None,
            top_zone: None,
        });
        super::military(&mut w, 0);
        let crate::world::Order::Move { goal, attack, .. } = w.unit(ids[0]).expect("жив").order
        else {
            panic!("приказ движения")
        };
        assert!(!attack, "отход идёт без агрессии (`WAI:2032`)");
        assert!(
            (goal - tower).len() > (start - tower).len(),
            "ушли ОТ башни, а не к врагу"
        );
        assert!(
            goal.x < crate::map::Map::tile_center(80, 80).x,
            "и это точно не марш на врага"
        );
    }

    /// ГЕЙТ «иду в опасность» (`WAI:2678-2680`, порог ДВА): если ЦЕЛЕВАЯ зона
    /// под огнём, армия просто НЕ ИДЁТ — отхода здесь нет (`exit`).
    ///
    /// Сцена строится в два шага: сперва узнаём точку шага, потом ставим
    /// башню ровно в неё. На сам шаг башня не влияет — он считается по графу
    /// зон.
    #[test]
    fn a_dangerous_next_zone_cancels_the_march() {
        let mut w = bot_world_big();
        let ids: Vec<UnitId> = (0..2)
            .map(|k| w.spawn(0, 0, crate::map::Map::tile_center(8 + k, 8)))
            .collect();
        let enemy = w.spawn(1, 0, crate::map::Map::tile_center(88, 8));
        let _ = enemy;
        let center = super::center_of_mass(&w, &ids);
        let target = crate::map::Map::tile_center(88, 8);
        let super::ZoneStep::Go(step) = super::next_zone_step(&mut w, center, target) else {
            panic!("шаг есть")
        };
        // Башня ВРАГА ровно в точке шага.
        add_enemy_tower(&mut w, step);
        let elements = super::army_elements(&w, &ids).len();
        assert!(
            super::army_danger_here(&w, 0, elements, center) <= Fx::from_num(1),
            "сцена: САМА армия вне огня, иначе сработал бы гейт «стою»"
        );
        assert!(
            super::army::army_danger(&w, 0, elements, center, step) > Fx::from_num(2),
            "сцена: целевая зона под огнём"
        );
        w.player_mut(0).ai.armies.push(super::Army {
            members: ids.clone(),
            army_type: 0,
            target: None,
            capture_target: None,
            top_zone: None,
        });
        super::military(&mut w, 0);
        assert!(
            matches!(
                w.unit(ids[0]).expect("жив").order,
                crate::world::Order::Idle
            ),
            "приказа нет вовсе: в опасную зону не идут"
        );
    }

    /// Вражеская башня в точке `at` (радиус 4 тайла = 1 ячейка, пауза 1 с).
    fn add_enemy_tower(w: &mut World, at: V2) {
        let mut bc = crate::building::BuildingClass::simple(
            "eurtow",
            1000,
            crate::building::Footprint::rect(2, 2),
        );
        bc.usage = crate::zones::USAGE_TOWER;
        bc.price = [0; crate::class::NUM_RESOURCES];
        bc.weapon = Some(crate::class::WeaponClass {
            damage: 10,
            pause_ticks: 20,
            range_max: Fx::from_num(4),
            ..Default::default()
        });
        w.building_classes = vec![bc];
        w.set_resources(1, [10_000; crate::class::NUM_RESOURCES]);
        let id = crate::construction::construct_at(w, 1, 0, at, &[], true).expect("башня встала");
        w.buildings[id.index as usize].built = true;
    }

    /// `_ai_SendToMostSafePosition` (`WAI:1990-2036`): армия уходит в связанную
    /// зону с МЕНЬШЕЙ опасностью, приказ идёт в её центр и БЕЗ агрессии
    /// (`move_mode_default`, `WAI:2032`).
    #[test]
    fn the_army_retreats_to_a_safer_zone() {
        let mut w = tower_ai_world();
        // Армия стои́т В ЯЧЕЙКЕ башни (обе точки дают ячейку (3,3)).
        let ids: Vec<UnitId> = (0..2)
            .map(|k| w.spawn(0, 0, crate::map::Map::tile_center(14 + k, 14)))
            .collect();
        let start = super::center_of_mass(&w, &ids);
        let mut arm = test_army(&ids);
        let goal = super::send_to_most_safe_position(&mut w, &mut arm).expect("есть куда уйти");
        // Приказ — в ЦЕНТР зоны.
        let zone = w.zone_at(goal).expect("точка в зоне");
        assert_eq!(w.zones().center_of(zone), Some(goal));
        // И он дальше от башни, чем было.
        let tower = crate::map::Map::tile_center(12, 12);
        assert!(
            (goal - tower).len() > (start - tower).len(),
            "ушли ОТ башни, а не к ней"
        );
        for id in &ids {
            let crate::world::Order::Move { attack, .. } = w.unit(*id).expect("жив").order
            else {
                panic!("приказ движения")
            };
            assert!(!attack, "отход без агрессии");
        }
    }

    /// Опасности нет — отходить некуда: все связанные зоны равны нулю, а
    /// сравнение СТРОГОЕ (`dan < minDan`, `WAI:2017`).
    #[test]
    fn without_danger_nobody_retreats() {
        let mut w = bot_world_big();
        let ids: Vec<UnitId> = (0..2)
            .map(|k| w.spawn(0, 0, crate::map::Map::tile_center(8 + k, 8)))
            .collect();
        let mut arm = test_army(&ids);
        assert_eq!(super::send_to_most_safe_position(&mut w, &mut arm), None);
    }

    /// Мир под отход: бот, вражеская башня у (12,12) и карта, где зон много.
    fn tower_ai_world() -> World {
        let mut bc = crate::building::BuildingClass::simple(
            "eurtow",
            1000,
            crate::building::Footprint::rect(2, 2),
        );
        bc.usage = crate::zones::USAGE_TOWER;
        bc.price = [0; crate::class::NUM_RESOURCES];
        bc.weapon = Some(crate::class::WeaponClass {
            damage: 10,
            pause_ticks: 20,
            range_max: Fx::from_num(4),
            ..Default::default()
        });
        let mut w = World::new(3, Map::open(96, 96), vec![combat_class("cav", 22, 50)]);
        w.building_classes = vec![bc];
        w.start_match(&[0, 1]);
        w.player_mut(0).bot = true;
        w.set_resources(1, [10_000; crate::class::NUM_RESOURCES]);
        let id = crate::construction::construct_at(
            &mut w,
            1,
            0,
            crate::map::Map::tile_center(12, 12),
            &[],
            true,
        )
        .expect("башня встала");
        w.buildings[id.index as usize].built = true;
        w
    }

    /// Марш армии идёт ПО ГРАФУ ЗОН (кирпич N-K47): цель приказа — ЦЕНТР
    /// следующей зоны (`WAI:2499-2500`), а не точка кластера, и она ближе
    /// цели.
    #[test]
    fn the_army_marches_zone_by_zone() {
        let mut w = bot_world_big();
        let me = crate::map::Map::tile_center(6, 6);
        let far = crate::map::Map::tile_center(90, 6);
        let super::ZoneStep::Go(step) = super::next_zone_step(&mut w, me, far) else {
            panic!("шаг есть")
        };
        // Шаг — центр КАКОЙ-ТО зоны, и он между мной и целью.
        let zone = w.zone_at(step).expect("точка внутри зоны");
        assert_eq!(w.zones().center_of(zone), Some(step), "приказ в центр зоны");
        assert!(step.x > me.x, "шаг в сторону цели");
        assert!(step.x < far.x, "но не до самой цели");
    }

    /// Цель в МОЕЙ зоне — приказа нет вовсе (`nextZone = myZone`,
    /// `WAI:2496`): армия стои́т, а не идёт напрямик.
    #[test]
    fn a_target_in_my_own_zone_gives_no_march_order() {
        let mut w = bot_world_big();
        let me = crate::map::Map::tile_center(6, 6);
        let here = crate::map::Map::tile_center(7, 7);
        assert_eq!(
            w.zone_at(me),
            w.zone_at(here),
            "сцена: обе точки в одной зоне"
        );
        assert!(
            matches!(
                super::next_zone_step(&mut w, me, here),
                super::ZoneStep::Stay
            ),
            "цель в своей зоне — приказа нет"
        );
    }

    /// Армия из СВОБОДНЫХ бойцов (сегодняшний ИИ отрядов не собирает) — это
    /// ОДИН элемент решётки, значит приказы обязаны совпасть с прежним путём
    /// «все в точку» ДО ПОСЛЕДНЕЙ координаты. Регрессионный сторож на время,
    /// пока `_ai_CreateMinimalArmy` (N-K38) не приехал.
    #[test]
    fn a_crowd_army_orders_exactly_as_before() {
        let goal = crate::map::Map::tile_center(40, 40);
        let spawn = |w: &mut World| -> Vec<UnitId> {
            (0..4)
                .map(|k| w.spawn(0, 0, crate::map::Map::tile_center(10 + k, 10)))
                .collect()
        };
        let mut old = bot_world();
        let ids = spawn(&mut old);
        old.ai_order_move(&ids, goal, false);

        let mut new = bot_world();
        let ids2 = spawn(&mut new);
        assert_eq!(ids, ids2, "сцены одинаковые");
        super::order_army(&mut new, &ids2, goal, false);

        for id in &ids {
            assert_eq!(
                old.unit(*id).expect("жив").order,
                new.unit(*id).expect("жив").order,
                "решётка из одного элемента обязана совпасть со старым путём"
            );
        }
    }

    /// Разбиение армии на элементы (`AIL:623`, `fSquadList`): каждый отряд —
    /// свой элемент, все свободные — ОДИН общий, порядок отрядов
    /// детерминирован первым появлением в списке армии.
    #[test]
    fn army_elements_split_squads_and_keep_loose_together() {
        let mut w = bot_world();
        let ids: Vec<UnitId> = (0..6)
            .map(|k| w.spawn(0, 0, crate::map::Map::tile_center(10 + k, 10)))
            .collect();
        // 0 и 3 — отряд 7; 1 — отряд 2; 2, 4, 5 — свободные.
        w.unit_mut(ids[0]).expect("жив").squad = Some(7);
        w.unit_mut(ids[3]).expect("жив").squad = Some(7);
        w.unit_mut(ids[1]).expect("жив").squad = Some(2);
        let el = super::army_elements(&w, &ids);
        assert_eq!(
            el,
            vec![
                vec![ids[0], ids[3]],
                vec![ids[1]],
                vec![ids[2], ids[4], ids[5]],
            ],
            "два отряда по первому появлению и свободные одним куском"
        );
        // Без отрядов — ровно один элемент (сегодняшний ИИ).
        let mut plain = bot_world();
        let p: Vec<UnitId> = (0..3)
            .map(|k| plain.spawn(0, 0, crate::map::Map::tile_center(10 + k, 10)))
            .collect();
        assert_eq!(super::army_elements(&plain, &p), vec![p.clone()]);
    }

    /// «Характер» и `avUnits` — СОСТОЯНИЕ: едут в снапшоте и меняют state-hash
    /// (правило ядра «всё состояние — в World»).
    #[test]
    fn character_flags_are_state() {
        let plain = bot_world();
        let mut w = bot_world();
        w.player_mut(0).ai.set_flag(bot_flag::HUSSAR, true);
        assert_ne!(
            crate::snapshot::state_hash(&w),
            crate::snapshot::state_hash(&plain),
            "бит bFlags не попал в state-hash"
        );
        let bytes = crate::snapshot::save(&w).unwrap();
        let back = crate::snapshot::load(&bytes).unwrap();
        assert!(back.player(0).ai().flag(bot_flag::HUSSAR));
        assert!(!back.player(0).ai().flag(bot_flag::CUIRASSIERS));

        let mut w = bot_world();
        w.player_mut(0).ai.take_unit(21, 17);
        assert_ne!(
            crate::snapshot::state_hash(&w),
            crate::snapshot::state_hash(&plain),
            "avUnits не попал в state-hash"
        );
    }

    /// `avUnits[cid][id]` (`classes.script:2595`): по умолчанию доступно ВСЁ
    /// (`classes.script:2676-2678`), занятый офицерским отрядом прототип
    /// выпадает (`WAI:3641`), сброс возвращает всех (`WAI:3760-3762`).
    #[test]
    fn av_units_default_all_available() {
        let mut ai = AiState::default();
        assert!(ai.unit_available(0, 0));
        assert!(ai.unit_available(21, 17));
        ai.take_unit(21, 17);
        ai.take_unit(21, 3);
        assert!(!ai.unit_available(21, 17));
        assert!(!ai.unit_available(21, 3));
        assert!(ai.unit_available(21, 4), "сосед по нации не задет");
        assert!(ai.unit_available(0, 17), "другая нация не задета");
        // Порядок хранения — детерминированный (отсортированный) список.
        assert_eq!(ai.units_taken, vec![(21u8, 3u16), (21, 17)]);
        ai.take_unit(21, 17);
        assert_eq!(ai.units_taken.len(), 2, "повтор не удваивает запись");
        ai.release_all_units();
        assert!(ai.unit_available(21, 17));
    }

    #[test]
    fn is_land_combat_excludes_peasant_and_ships() {
        assert!(super::is_land_combat(22)); // hardhorse
        assert!(super::is_land_combat(20)); // lightinfantry
        assert!(super::is_land_combat(10)); // cannon
        assert!(!super::is_land_combat(23)); // peasant
        assert!(!super::is_land_combat(25)); // frigate
        assert!(!super::is_land_combat(3)); // center (none)
    }

    /// §5.2: при достаточном числе бойцов ИИ формирует РОВНО ОДНУ армию за
    /// заход и шлёт её к врагу. Порог hardhorse = 16.
    #[test]
    fn forms_army_and_sends_to_enemy() {
        let mut w = bot_world();
        // 16 своих конников у левого края.
        for i in 0..16 {
            let p = V2::new(Fx::from_num(3), Fx::from_num(3 + i));
            w.spawn(0, 0, p);
        }
        // Вражеский кластер справа (>=16 юнитов не нужно, один сойдёт).
        for i in 0..3 {
            let p = V2::new(Fx::from_num(50), Fx::from_num(30 + i));
            w.spawn(1, 0, p);
        }
        // Заход ИИ игрока 0 на тике 0 (0 % 48 == 0).
        run(&mut w);
        let ai = w.player(0).ai();
        assert_eq!(ai.armies.len(), 1, "ровно одна армия за заход");
        assert_eq!(ai.armies[0].members.len(), 16);
        assert!(ai.armies[0].target.is_some(), "армия получила цель");
        // Цель — справа (в сторону врага).
        let t = ai.armies[0].target.unwrap();
        assert!(t.x > Fx::from_num(30), "цель в стороне врага: {t:?}");
    }

    /// `_ai_ArmyBitvaLinkExt` (WAI:996-1098), спека `capture-ally-army.md`
    /// §3.8: армия, у бойцов которой цель — ЗАХВАТЫВАЕМЫЙ объект и ни у кого
    /// нет приказа `attackobj`, идёт в ЦЕНТР МАСС целей **без агрессии**
    /// (`move_mode_default`, `:1084-1085`). Появление приказа `attackobj` хотя
    /// бы у одного бойца переключает армию в режим атаки (`mode := 0`,
    /// `:1039`).
    #[test]
    fn army_walks_to_capturable_targets_without_aggression() {
        // [0] = конник (не захватывается), [1] = крестьянин (bcapture).
        let mut classes = vec![combat_class("cav", 22, 50), combat_class("pea", 23, 1)];
        classes[1].bcapture = true;
        let mut w = World::new(7, Map::open(64, 64), classes);
        w.start_match(&[0, 1]);
        let a = w.spawn(0, 0, V2::new(Fx::from_num(10), Fx::from_num(10)));
        let b = w.spawn(0, 0, V2::new(Fx::from_num(12), Fx::from_num(10)));
        // Две вражеские жертвы: центр масс — ровно между ними.
        let p1 = w.spawn(1, 1, V2::new(Fx::from_num(20), Fx::from_num(10)));
        let p2 = w.spawn(1, 1, V2::new(Fx::from_num(30), Fx::from_num(20)));
        for (id, trg) in [(a, p1), (b, p2)] {
            w.units[id.index as usize].chase = Some(crate::world::Target::Unit(trg));
        }
        let (goal, attack, capture) = super::army_battle_link(&w, &[a, b]).expect("цели найдены");
        assert_eq!(
            goal,
            V2::new(Fx::from_num(25), Fx::from_num(15)),
            "центр масс"
        );
        assert!(!attack, "захват идёт БЕЗ агрессии (move_mode_default)");
        // `enHnd` (`WAI:1049`) — цель ПЕРВОГО бойца без приказа `attackobj`.
        assert_eq!(
            capture,
            Some(crate::world::Target::Unit(p1)),
            "цель захвата запомнена (`_unit_SetArmyOrderTarget`, WAI:1084)"
        );

        // Тот же расклад, но одному бойцу выдан приказ атаковать — вся армия
        // переходит в режим атаки.
        w.units[a.index as usize].order = crate::world::Order::Attack {
            target: crate::world::Target::Unit(p1),
            lock: true,
        };
        let (_, attack, capture) = super::army_battle_link(&w, &[a, b]).expect("цели найдены");
        assert!(attack, "приказ attackobj → move_mode_attack");
        assert_eq!(
            capture, None,
            "в режиме атаки цель захвата обнуляется (`WAI:1078`)"
        );

        // И ПОРЯДОК важен: если захват попался РАНЬШЕ приказа `attackobj`,
        // `enHnd` уже записан (`WAI:1049`), а ветка `mode = 0` обязана его
        // обнулить (`_unit_SetArmyOrderTarget(pArmy, 0)`, `WAI:1078`).
        w.units[a.index as usize].order = crate::world::Order::Idle;
        w.units[b.index as usize].order = crate::world::Order::Attack {
            target: crate::world::Target::Unit(p2),
            lock: true,
        };
        let (_, attack, capture) = super::army_battle_link(&w, &[a, b]).expect("цели найдены");
        assert!(attack, "приказ у второго — армия всё равно атакует");
        assert_eq!(
            capture, None,
            "устаревший enHnd первого бойца обязан быть снят"
        );

        // Целей нет вовсе — решать нечего, работает ветка «идти на кластер».
        for id in [a, b] {
            w.units[id.index as usize].chase = None;
            w.units[id.index as usize].order = crate::world::Order::Idle;
        }
        assert!(super::army_battle_link(&w, &[a, b]).is_none());
    }

    /// Ниже порога (15 < 16) — армия не формируется.
    #[test]
    fn below_threshold_no_army() {
        let mut w = bot_world();
        for i in 0..15 {
            w.spawn(0, 0, V2::new(Fx::from_num(3), Fx::from_num(3 + i)));
        }
        w.spawn(1, 0, V2::new(Fx::from_num(50), Fx::from_num(30)));
        run(&mut w);
        assert!(w.player(0).ai().armies.is_empty());
    }

    /// Не-бот ИИ не запускает: армий нет даже при полном составе.
    #[test]
    fn non_bot_does_nothing() {
        let mut w = bot_world();
        w.player_mut(0).bot = false;
        for i in 0..16 {
            w.spawn(0, 0, V2::new(Fx::from_num(3), Fx::from_num(3 + i)));
        }
        run(&mut w);
        assert!(w.player(0).ai().armies.is_empty());
    }

    /// Детерминизм: два одинаковых мира после прогона ИИ дают одинаковый
    /// state-hash (двойной прогон одинаков).
    #[test]
    fn ai_is_deterministic() {
        let build = || {
            let mut w = bot_world();
            for i in 0..20 {
                w.spawn(0, 0, V2::new(Fx::from_num(3), Fx::from_num(3 + i)));
            }
            for i in 0..5 {
                w.spawn(1, 0, V2::new(Fx::from_num(50), Fx::from_num(30 + i)));
            }
            w
        };
        let mut a = build();
        let mut b = build();
        for _ in 0..200 {
            a.step(&[]);
            b.step(&[]);
        }
        assert_eq!(
            crate::snapshot::state_hash(&a),
            crate::snapshot::state_hash(&b),
            "двойной прогон ИИ разошёлся"
        );
        assert!(
            !a.player(0).ai().armies.is_empty(),
            "армия должна была собраться"
        );
    }

    /// Голден-сценарии ботов НЕ содержат: заход ИИ недостижим, AiState пуст на
    /// ПРОТЯЖЕНИИ всего прогона (доказательство «ветки ИИ в голденах мертвы»,
    /// дополняющее совпадение отпечатка `--fingerprint`).
    #[test]
    fn golden_scenario_has_no_ai() {
        let replay = crate::scenario::battle(40, 300, 12345);
        let w = replay.run_with(|_tick, world| {
            for i in 0..MAX_PLAYERS {
                let p = world.player(i as u8);
                assert!(!p.is_bot(), "в голдене не должно быть ботов");
                assert!(p.ai().armies.is_empty(), "AiState обязан быть пуст");
            }
        });
        // И после прогона — тоже пусто.
        for i in 0..MAX_PLAYERS {
            assert!(w.player(i as u8).ai().armies.is_empty());
        }
    }

    /// `army_too_strong` (задел): >3 отрядов и сильнее сильнейшего кластера.
    #[test]
    fn army_too_strong_formula() {
        assert!(super::army_too_strong(100, 4, 50));
        assert!(!super::army_too_strong(100, 3, 50));
        assert!(!super::army_too_strong(40, 4, 50));
    }

    /// Задел: `nearest_land_cluster` игнорирует кластер в другом регионе.
    #[test]
    fn nearest_ignores_unreachable() {
        let c = Cluster {
            min_x: 5,
            max_x: 5,
            min_y: 5,
            max_y: 5,
            land_count: 3,
            region: 1,
            regions: vec![1],
            ..Default::default()
        };
        // регион армии 0 != 1 → недостижимо.
        assert!(army::nearest_land_cluster(V2::ZERO, 0, std::slice::from_ref(&c)).is_none());
        // регион 1 совпал → достижимо.
        let got = army::nearest_land_cluster(V2::ZERO, 1, std::slice::from_ref(&c));
        assert!(got.is_some());
        assert!(got.unwrap().1 < max_dist());
    }
}
