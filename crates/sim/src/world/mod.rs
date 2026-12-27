//! Состояние мира и детерминированный шаг симуляции.
//!
//! Хранение — SoA-подобный Vec с тумбстоунами: порядок итерации стабилен,
//! идентификатор = (index, generation) — защита от переиспользования слота.

//!
//! Файл держит только то, что связывает мир воедино: поля [`World`],
//! конструктор и [`World::step`]. Механики разнесены по подмодулям —
//! [`types`] (сущности), [`options`] (настройки партии и игроки),
//! [`units`], [`nodes`], [`buildings`], [`apply`] (разбор команд) и
//! [`issue`] (выдача приказов). Дробление механическое (N-T2), поведение
//! то же; подмодули — дети `world`, поэтому приватные поля им видны.

use crate::building::{self, Building, BuildingClass, BuildingId, PlaceError};
use crate::class::{UnitClass, NUM_RESOURCES};
use crate::command::Command;
use crate::construction;
use crate::economy::{self, GatherPhase, ResourceNode};
use crate::flowfield::FlowCache;
use crate::formation::{self, FormationKind};
use crate::fx::{Fx, V2};
use crate::grid::Grid;
use crate::map::Map;
use crate::player::PlayerState;
use crate::production;
use crate::rng::Rng;
use crate::squad::{self, Squad};
use crate::{combat, movement};
use serde::{Deserialize, Serialize};

pub mod apply;
pub mod buildings;
pub mod issue;
pub mod nodes;
pub mod options;
pub mod types;
pub mod units;

pub use types::{NodeId, Order, Scratch, Stance, Target, Unit, UnitId};

/// Имя фазы тика для [`World::step_observed`]. Замер живёт снаружи ядра,
/// поэтому фаза — просто стабильная метка, а не структура со временем.
pub type Phase = &'static str;

/// Максимум игроков (слотов ресурсов); owner за пределами — спавн
/// игнорируется. Двенадцать — как у оригинала, и число несут три строки:
/// `gc_MaxPlayerCount = 12` (dmscript.global:97), массив слотов
/// `gPlayer : array [0..gc_MaxPlayerCount-1] of TPlayer`
/// (classes.script:7657) и `gc_player_mercenaryind = gc_MaxPlayerCount-1`
/// (dmscript.global:776) — тот самый слот 11, «игрок-наёмник», куда уходят
/// взбунтовавшиеся наёмники. Играющих из двенадцати восемь
/// (`gc_MaxNonSpectatorsCount = 8`, dmscript.global:98), остальные —
/// спектаторы. Те же адреса — в docs/spec/match-frame.md:27,29,31.
///
/// Ссылка `arrStartPos : array [0..7]` (dogenerate.inc:484-490) сюда НЕ
/// годится: она про восемь СТАРТОВЫХ ПОЗИЦИЙ, которые генератор расставляет
/// по карте, и доказывает восемь, а не двенадцать.
///
/// Решение владельца 2026-08-07 (docs/design/codebase-map.md §8.2);
/// «свой-чужой» и союзы — отдельный пакет Ф3, здесь только размер.
pub const MAX_PLAYERS: usize = 12;

/// Рамка партии — та часть `gMap.gamestage` (dmscript.global:254-257),
/// которая наблюдаема в ядре. Полный набор оригинала — `none`/
/// `waitingloading`/`started`/`finished`, причём `finished` не присваивается
/// ни разу (спека `match-frame-victory.md` §8.1): ожидание загрузки и
/// «главное меню» — состояния КЛИЕНТА, симуляции в них просто нет.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MatchStage {
    /// Партия не объявлена: редактор, песочница, встроенный сценарий.
    /// Соответствует `gamemode = editor` оригинала, где тик живости игрока
    /// не исполняется вовсе (гейт progress.inc:54), а `_misc_CheckEndGame`
    /// выходит на первой строке, потому что `gMap.players[i].bexists` не
    /// выставлен никому (initmap.inc:26-68). Рамки матча нет — значит нет ни
    /// поражений, ни добивания.
    #[default]
    Sandbox,
    /// `gc_map_gamestage_started` — партия идёт, живость считается.
    Running,
    /// Итог посчитан: `_misc_CheckEndGame` нашёл одну команду среди живых.
    ///
    /// **Симуляцию это НЕ останавливает.** У оригинала итог матча ставит игру
    /// на паузу только в ОФФЛАЙНЕ и только средствами GUI
    /// (`SetProgressingPauseMode(True)` из `doprogress.inc:555-556`), а в
    /// сети партия продолжается (спека §5.1). Приказы, найм и доход после
    /// `Over` работают как прежде; армия проигравшего продолжает таять.
    Over,
}

/// Сложность живого игрока по умолчанию — `normal` (1). Решение владельца
/// 2026-08-12: живому игроку порог голода 12/32768 (спека §9.5, §4.6).
fn default_difficulty() -> i8 {
    1
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct World {
    pub tick: u64,
    pub rng: Rng,
    pub map: Map,
    pub classes: Vec<UnitClass>,
    /// Классы зданий (индекс = `Command::PlaceBuilding.class`).
    pub building_classes: Vec<BuildingClass>,
    /// Каталог типов снаряда (`gWeapons`, weapon.script:314-391). Статика
    /// мира, как [`World::classes`]: одинакова у всех узлов, но живёт в
    /// [`World`], потому что на неё ссылаются поля состояния (снаряды в
    /// полёте и слоты оружия классов). См. [`crate::weapon`].
    #[serde(default = "crate::weapon::catalog")]
    pub weapons: Vec<crate::weapon::WeaponType>,
    pub units: Vec<Unit>,
    /// Снаряды в полёте — ПОЛНОЦЕННОЕ состояние: в снапшоте и в state-hash
    /// (CLAUDE.md, п. 4). Слот освобождается после взрыва (free-list).
    #[serde(default)]
    pub projectiles: Vec<crate::projectile::Projectile>,
    /// Разрывы за последний тик в порядке обработки. Слоты снарядов к
    /// концу тика уже могут быть освобождены и использованы повторно.
    pub projectile_impacts: Vec<crate::projectile::ProjectileImpact>,
    /// Выпуски из бойниц за последний тик, в порядке обработки зданий.
    pub blockhouse_shots: Vec<crate::building_combat::BlockhouseShot>,
    /// По одному SHOTTOWER за залп башни или португальского порта.
    pub tower_shots: Vec<crate::building_combat::TowerShot>,
    /// Кольцо отложенных точек урона `randomsimulate` (`gProjSimulatePoints`,
    /// classes.script:4369-4381; кирпич N-K96). ПОЛНОЦЕННОЕ состояние: точка
    /// бьёт через 6…13 тиков после взрыва родителя, значит без неё снапшот
    /// потерял бы урон, — в снапшоте и в state-hash. См.
    /// [`crate::projectile::SimulatePoints`].
    #[serde(default)]
    pub simulate_points: crate::projectile::SimulatePoints,
    /// Здания; слот освобождается после сноса (free-list, как у юнитов).
    pub buildings: Vec<Building>,
    /// Достроенные порты в порядке добавления владельцу (unit.script:3731,
    /// 3768, 3798, 3824). Порядок влияет на выбор при равных расстояниях.
    pub(crate) ports: Vec<BuildingId>,
    /// Достроенные башни в порядке регистрации (unit.script:3746, 3778,
    /// 3798, 3824). При выборе цели важен порядок даже после переиспользования слота.
    pub(crate) towers: Vec<BuildingId>,
    /// Кластеры стен (`gWallSystem`, classes.script:3232-3410) — ломаные,
    /// разложенные по клеткам. ПОЛНОЦЕННОЕ состояние: от них зависят и ворота
    /// (`_misc_GetGateBaseSprite` смотрит соседей ПО КЛАСТЕРУ, а не по карте),
    /// и перенаправление строителей «ёлочкой», значит они обязаны быть в
    /// снапшоте и state-hash. Кластеры НЕ схлопываются: снесённый сегмент
    /// оставляет клетку с пустым хендлом (спека §7.3).
    #[serde(default)]
    pub walls: Vec<crate::wall::WallCluster>,
    /// `gbool_gui_gatefinished` (player.script:1587): в ЭТОМ тике достроились
    /// ворота, значит смерть сегментов стены в нём — не потеря, а часть
    /// апгрейда. Оригинал глушит по этому флагу три отклика у трёх умирающих
    /// сегментов: звук `gc_snd_ind_deathbld` (ontagstates.inc:84), строку лога
    /// «здание уничтожено» (miscext2.script:4253) и взрыв `_unit_DoExplosion`
    /// для `hardwall` (unit.script:11429). Флаг живёт ровно один кадр GUI
    /// (`gbool_gui_gatefinished := False`, doprogress.inc:1737) — у нас ровно
    /// один тик: [`World::step`] гасит его первой строкой. Клиент читает его
    /// после `step`, чтобы не слать в ленту «У Вас потери» за снесённые
    /// апгрейдом сегменты (спека `walls.md` §12.4).
    #[serde(default)]
    pub gate_finished: bool,
    /// Монотонный счётчик достроек ворот — НАШ канал доставки того же события
    /// наблюдателю, а не сущность оригинала (в скриптах есть ровно один
    /// `gbool_gui_gatefinished`, семь вхождений на всю `data/`). Растёт на
    /// единицу там же, где взводится [`World::gate_finished`], — первой
    /// строкой [`crate::wall::construct_gates`] (player.script:1587), — и не
    /// гаснет никогда.
    ///
    /// Зачем: у оригинала флаг и его читатели живут в ОДНОМ кадре GUI, а у нас
    /// ядро тикает в своём потоке и клиент сравнивает КОПИИ мира с частотой
    /// кадра, пропуская тики (буфер темпа, догон `budget = 2`, состояние
    /// `CatchingUp`). Однотиковый булев в такой доставке теряется: кадр видит
    /// мир без трёх съеденных апгрейдом сегментов, уже не зная, что их съел
    /// апгрейд, и шлёт три ложных «У Вас потери». Счётчик переживает любой
    /// пропуск — наблюдателю довольно сравнить его значение в двух
    /// сравниваемых копиях мира (`client::logic::worldfx::gate_frame`).
    /// Наблюдаемое поведение остаётся ровно оригинальным, чинится только наш
    /// способ доставки (спека `docs/spec/N-C55.md` §7, вариант A).
    #[serde(default)]
    pub gate_events: u64,
    /// Объекты ресурсов (деревья, камень, еда) — цели приказа Gather.
    ///
    /// Правишь `alive`/`grid_cell` прямо в списке, мимо API рождения и
    /// удаления, — зови [`World::touch_nodes`]: сторож решётки следит только
    /// за длиной [`World::nodes`] и такой записи не заметит.
    pub nodes: Vec<ResourceNode>,
    /// ДЕКОР земли — подорожник, ромашка, кустик, папоротник
    /// ([`crate::decor`]). Ни коллизии, ни ресурса: список набирается
    /// генератором карты и дальше не меняется ни одной фазой тика. Живёт в
    /// мире затем, чтобы одинаково доехать до всех клиентов.
    #[serde(default)]
    pub decor: Vec<crate::decor::DecorObject>,
    /// Строевые отряды; слоты не переиспользуются (alive=false — тумбстоун).
    pub squads: Vec<Squad>,
    /// ТРАТИМАЯ казна игроков [food, wood, stone, gold, iron, coal] по owner —
    /// это `gPlayer[pl].res` оригинала: все проверки «хватает ли» читают
    /// именно её (`misc.script:766-792`, `unit.script:5711-5716`), а догоняет
    /// она накопитель `setres` раз в
    /// [`crate::treasury::WRITE_RES_PERIOD_TICKS`] (`writeres.inc:87-91`).
    /// Часть состояния — в снапшоте и state-hash.
    resources: [[i64; NUM_RESOURCES]; MAX_PLAYERS],
    /// НАКОПИТЕЛЬ казны — `gPlayer[pl].setres` оригинала (`classes.script:3680`).
    /// Приход идёт сюда и только сюда (`res.script:43`), расход — сюда И в
    /// `resources` сразу (`res.script:44-45`). Отсюда наблюдаемое: добытое
    /// становится тратимым с задержкой, потраченное списывается мгновенно
    /// (§3.6 спеки `frame-cycle.md`). Третьей копии (`lanres`) у нас нет: она
    /// чисто сетевая (`writeres.inc:83`) и поведения не несёт.
    setres: [[i64; NUM_RESOURCES]; MAX_PLAYERS],
    /// Состояние игроков: эффективность добычи, живучесть поля, накопитель
    /// дохода шахт, дерево апгрейдов (`gPlayer[pl]` оригинала).
    /// См. [`crate::player::PlayerState`].
    players: [PlayerState; MAX_PLAYERS],
    /// Курс рынка — ОДИН НА ВСЮ ПАРТИЮ: `gEconomy` индексируется типом
    /// ресурса, не игроком (dmscript.global:2058), поэтому поле лежит здесь,
    /// а не в [`PlayerState`]. См. [`crate::market`].
    #[serde(default)]
    economy: crate::market::Economy,
    /// Справочник апгрейдов нации — статика мира, как [`World::classes`]:
    /// индекс = идентификатор в [`Command::Upgrade`]. Отсортирован по sid.
    pub upgrade_defs: Vec<crate::upgrade::UpgradeDef>,
    /// Параметры эффектов, параллельно [`World::upgrade_defs`] по индексу
    /// (обе таблицы сортируются по (sid, cid)). Пусто — эффекты без целей:
    /// так собран мир в тестах, которым дерево нужно только ради заказа.
    #[serde(default)]
    pub upgrade_effects: Vec<crate::upgrade::UpgradeEffect>,
    /// Опция карты «лимит населения» — `gMap.settings.additional.limit`
    /// оригинала: целое 0..8, по умолчанию 0 = «без лимита»
    /// (gui/menu.inc/initmapsettings.inc:27). Ненулевая опция режет потолок
    /// КАЖДОГО игрока: `Min(farm, gc_mapsettings_limit_N)`
    /// (doprogressorders.inc:143-151). Настроек карты в ядре больше нет, но
    /// эта влияет на симуляцию, поэтому живёт в [`World`] — значит в снапшоте
    /// и state-hash. Значения — [`crate::population::MAP_LIMITS`].
    population_limit: u8,
    /// Опция карты «монгольфьеры» — `gMap.settings.additional.balloon`
    /// (classes.script:61): `gc_mapsettings_balloon_default/no/with` = 0/1/2
    /// (dmscript.global:1047-1049). Настройка МАТЧА того же рода, что
    /// [`World::population_limit`]: `no` запрещает апгрейд шара всем игрокам,
    /// `with` выдаёт его всем даром (player.script:2640-2660) — без неё
    /// переигровка пошла бы по другому дереву апгрейдов, значит опция обязана
    /// быть в снапшоте и state-hash. Константы — [`crate::upgrade::balloon`].
    #[serde(default)]
    balloon_option: u8,
    /// Сложность живого игрока (`gPlayer[i].difficulty`, -1..4) — от неё
    /// зависит порог голодной смерти (50/12/5 из 32768 для hard/normal/easy) и
    /// порог бунта наёмника (спека `consume-famine.md` §4.6). Решение владельца
    /// 2026-08-12: живому игроку — `normal` (1), онлайн-ветку двойного броска
    /// НЕ заводим (она развела бы lockstep). Настройка МАТЧА: влияет на поток
    /// [`crate::rng::Rng`], значит едет в реплее и лежит в снапшоте.
    #[serde(default = "default_difficulty")]
    difficulty: i8,
    /// Опции генератора карты, УЖЕ разыгранные ([`crate::start::MapOptions`]):
    /// сезон, тип карты, вид рельефа, плотность залежей. Симуляция их не
    /// читает — они работают до первого тика, у генератора карты, — но лежат
    /// здесь, чтобы разыгранное «Случайно» попало в снапшот и state-hash
    /// (узел, бросивший иначе, обязан разойтись громко) и чтобы сетевой
    /// клиент узнавал сезон из мира, а не из чужого экрана лобби.
    #[serde(default)]
    map_options: crate::start::MapOptions,
    /// Опция матча `gProfile.bFamine` (profile.script:39) — включён ли ГОЛОД.
    /// В оригинале это константа `True`, но по решению владельца 2026-08-12 у
    /// нас это ОПЦИЯ матча (World + Replay + MatchSetup), заведённая по образцу
    /// лимита населения и шара. Гейтит ТОЛЬКО голодные смерти (`nothing.inc:450`);
    /// само списание содержания и бунт наёмников от неё не зависят.
    #[serde(default)]
    famine_option: bool,
    /// Опция карты «мирное время» — `gMap.settings.additional.peacetime`,
    /// КОД 0..11 (0 = без мирного времени). Хранится кодом, как
    /// [`World::population_limit`] и [`World::balloon_option`], а в тики
    /// разворачивается на месте проверки ([`World::peace_mode`],
    /// [`crate::peacetime`]). Настройка МАТЧА: живёт в снапшоте и state-hash.
    #[serde(default)]
    peacetime_option: u8,
    /// Карта владения ячейками скан-сетки (`gScanGrid[..].owner`,
    /// `FillOwnerMap`, dogenerate.inc:1370-1428) — территории МИРНОГО ВРЕМЕНИ.
    /// Заполняется один раз при подъёме партии ([`crate::start::deploy`]) из
    /// стартовых точек и дальше не меняется, но это состояние симуляции:
    /// от неё зависят и выбор цели, и применение урона, значит она обязана
    /// быть в снапшоте и state-hash (CLAUDE.md, п. 4). См. [`crate::territory`].
    #[serde(default)]
    territory: crate::territory::Territory,
    /// Опция карты `cannons` — `gMap.settings.additional.cannons` (0 «как есть»,
    /// 1 «без пушек/башен/стен», 2 «дорогие пушки ×10», dmscript.global:1050-1052).
    /// Ядром читается только ветка `2` (цена артиллерии ×
    /// `gc_gameplay_expensivecannonskoef = 10`, player.script:2730); запрет `1`
    /// требует `bproduceenabled`, который в ядре не заведён (долг, §6 разбора).
    #[serde(default)]
    cannons_option: u8,
    /// Опция карты `marketdip` — `gMap.settings.additional.marketdip` (0/1/2/3
    /// запреты рынка/дипцентра, 4 «дорогие наёмники ×3», dmscript.global:1067-1072).
    /// Ядром читается только ветка `4` (цена наёмника ×
    /// `gc_gameplay_expensivemercskoef = 3`, player.script:2760); запреты 1/2/3
    /// требуют `bproduceenabled` — тот же долг, что у `cannons = 1`.
    #[serde(default)]
    marketdip_option: u8,
    /// `additional.capture`, dmscript.global:1072–1075. Фильтр проверки,
    /// независимый от захватываемости класса и личных таймеров объектов.
    #[serde(default)]
    capture_option: u8,
    /// ПЕСОЧНИЦА РЕДАКТОРА: расстановка из палитры БЕСПЛАТНА.
    ///
    /// В оригинале объект из палитры рождается через `WriteNew`
    /// (`gui/menu.inc/onmousemove.inc:81-133`), а `_unit_CanApplyCostByID` /
    /// `ApplyCost` в этой ветке не зовутся вовсе — ни у юнита, ни у здания
    /// (спека `docs/spec/editor-parity.md` §5, §10 п. 10). У нас же
    /// [`Command::Spawn`] и [`Command::PlaceBuilding`] платили ту же цену, что
    /// очередь найма, и редактор быстро упирался в нули.
    ///
    /// Флаг живёт в [`World`], значит едет в снапшоте и в state-hash (CLAUDE.md
    /// п. 4): от него зависит РАСХОД ресурсов, то есть последующая симуляция.
    /// Ставит его один вход — [`crate::start::deploy`] по
    /// [`crate::start::MatchStart::sandbox`]; настоящая партия оставляет `false`.
    ///
    /// Это не то же самое, что [`MatchStage::Sandbox`]: там речь про рамку
    /// партии (объявлена ли она), и в этом состоянии живёт ВЕСЬ корпус золотых
    /// реплеев, которым платность найма менять нельзя.
    #[serde(default)]
    sandbox: bool,
    /// Рамка партии (`gMap.gamestage`): объявлен ли матч и посчитан ли итог.
    /// Часть состояния — в снапшоте и state-hash, потому что от неё зависит,
    /// исполняется ли фаза [`crate::victory`]. См. [`MatchStage`].
    #[serde(default)]
    stage: MatchStage,
    /// Буферы зон (`TTopZone.danger/attract/centerDist`, [`crate::zones`]) —
    /// СОСТОЯНИЕ ИИ, а не производное: от них зависит, где бот ставит здание и
    /// куда ведёт армию, значит они обязаны быть в снапшоте и state-hash
    /// (CLAUDE.md п. 4). Сам граф зон — производное (`Scratch::zones`).
    /// У мира без ботов список пуст: пересчёт зовётся только из
    /// [`crate::ai::run`].
    #[serde(default)]
    zone_state: crate::zones::ZoneState,
    /// Руины умерших зданий (`sim.ruins`, кирпич N-R1-d): клетки футпринта
    /// освобождает не смерть, а `DeathStage2` через 60 с (шахта — 120 с,
    /// недострой — 30 с). ПОЛНОЦЕННОЕ состояние: от него зависят и
    /// проходимость, и возможность застроить место, значит оно обязано быть в
    /// снапшоте и state-hash (CLAUDE.md, п. 4). См. [`crate::ruins`].
    #[serde(default)]
    pub(crate) ruins: Vec<crate::ruins::Ruin>,
    /// Свободные слоты (индексы мёртвых юнитов) — детерминированный free-list.
    free: Vec<u32>,
    /// То же для зданий.
    free_buildings: Vec<u32>,
    /// То же для снарядов.
    #[serde(default)]
    pub(crate) free_projectiles: Vec<u32>,
    /// То же для объектов ресурсов.
    pub(crate) free_nodes: Vec<u32>,
    // Scratch сериализует только ключи полей суши и воды в порядке LRU.
    pub(crate) scratch: Scratch,
}

impl World {
    /// Мир без стартовых ресурсов (все нули) — прямые `spawn` бесплатны,
    /// а `Command::Spawn` требует ресурсов: см. [`World::set_resources`].
    ///
    /// Стороны расставлены как в лобби по умолчанию: у всех слотов команда 0,
    /// то есть каждый сам за себя и все попарно враги
    /// (`_map_ResetMapPlayer` обнуляет `TMapPlayer` целиком, map.script:120-121,
    /// и в обычном скирмише команды так и остаются нулями). Командный матч
    /// объявляет [`World::set_teams`].
    /// Копия мира БЕЗ производных буферов — для наблюдателей: рендера и UI
    /// клиента, которые читают мир, но не тикают его (кирпич N-P4).
    ///
    /// Состояние на месте всё. Производные буферы `scratch`
    /// (решётки, поля потока, топология) восстанавливаются сами, зато
    /// копировать его дорого — одна карта регионов топологии на карте 640×640
    /// весит 3.2 МБ, и платить это на каждый снимок незачем.
    ///
    /// Требует `&mut self` только чтобы одолжить `scratch` на время копии:
    /// сам мир не меняется.
    pub fn view_clone(&mut self) -> World {
        let scratch = core::mem::take(&mut self.scratch);
        let mut copy = self.clone();
        self.scratch = scratch;
        // Вместе с ключами полей сохраняем счётчики игроков. Это две
        // сотни байт, зато наблюдатель перестаёт считать население и
        // артиллерию полным проходом по юнитам на каждом кадре (кирпич N-P5).
        // Копия юнитов та же, значит и счётчики те же.
        copy.scratch = self.scratch.for_observer();
        copy
    }

    /// То же, но В ГОТОВЫЙ буфер: `clone_from` переиспользует ёмкость
    /// векторов приёмника, поэтому копия мира перестаёт быть аллокацией на
    /// три мегабайта и становится обычным `memcpy`. Наблюдатель (клиент,
    /// N-P4) отдаёт отработанную копию обратно и получает её же назад.
    pub fn view_clone_into(&mut self, dst: &mut World) {
        let scratch = core::mem::take(&mut self.scratch);
        dst.clone_from(self);
        self.scratch = scratch;
        dst.scratch = self.scratch.for_observer();
    }

    pub fn new(seed: u64, map: Map, classes: Vec<UnitClass>) -> Self {
        let mut w = World {
            tick: 0,
            rng: Rng::new(seed),
            map,
            classes,
            building_classes: Vec::new(),
            weapons: crate::weapon::catalog(),
            units: Vec::new(),
            projectiles: Vec::new(),
            projectile_impacts: Vec::new(),
            blockhouse_shots: Vec::new(),
            tower_shots: Vec::new(),
            simulate_points: crate::projectile::SimulatePoints::default(),
            buildings: Vec::new(),
            ports: Vec::new(),
            towers: Vec::new(),
            walls: Vec::new(),
            gate_finished: false,
            gate_events: 0,
            nodes: Vec::new(),
            decor: Vec::new(),
            squads: Vec::new(),
            resources: [[0; NUM_RESOURCES]; MAX_PLAYERS],
            setres: [[0; NUM_RESOURCES]; MAX_PLAYERS],
            players: std::array::from_fn(|_| PlayerState::default()),
            economy: crate::market::Economy::default(),
            upgrade_defs: Vec::new(),
            upgrade_effects: Vec::new(),
            population_limit: 0,
            balloon_option: crate::upgrade::balloon::DEFAULT,
            difficulty: default_difficulty(),
            map_options: crate::start::MapOptions::default(),
            famine_option: false,
            peacetime_option: 0,
            territory: crate::territory::Territory::default(),
            cannons_option: 0,
            marketdip_option: 0,
            capture_option: 0,
            sandbox: false,
            // Мир рождается ПЕСОЧНИЦЕЙ: рамку матча объявляет
            // [`World::start_match`], как в оригинале её объявляет генератор
            // карты (initmapgen.inc:102, 266-267).
            stage: MatchStage::Sandbox,
            zone_state: crate::zones::ZoneState::default(),
            ruins: Vec::new(),
            free: Vec::new(),
            free_buildings: Vec::new(),
            free_projectiles: Vec::new(),
            free_nodes: Vec::new(),
            scratch: Scratch::default(),
        };
        w.set_teams(&[]);
        w
    }

    /// Классы зданий (сценарий/лобби, до первого тика).
    pub fn with_building_classes(mut self, classes: Vec<BuildingClass>) -> Self {
        self.building_classes = classes;
        self
    }

    /// Справочник апгрейдов (сценарий/лобби, до первого тика). Список
    /// сортируется по (sid, cid): индекс — идентификатор в командах, и он
    /// обязан быть одинаковым у всех узлов.
    pub fn with_upgrades(mut self, mut defs: Vec<crate::upgrade::UpgradeDef>) -> Self {
        defs.sort_by(|a, b| (a.sid.as_str(), a.cid).cmp(&(b.sid.as_str(), b.cid)));
        self.upgrade_defs = defs;
        self
    }

    /// Параметры эффектов (цели, виды урона) — сортируются тем же ключом, что
    /// и [`World::with_upgrades`], поэтому индексы совпадают.
    pub fn with_upgrade_effects(mut self, mut effects: Vec<crate::upgrade::UpgradeEffect>) -> Self {
        effects.sort_by(|a, b| (a.sid.as_str(), a.cid).cmp(&(b.sid.as_str(), b.cid)));
        self.upgrade_effects = effects;
        self
    }

    /// Один детерминированный тик. Порядок фиксирован (см. docs/design/
    /// m1-core.md): теги состояния → команды → решётка → отряды(pre) → цели →
    /// движение → СТОЛКНОВЕНИЯ → атака → снаряды → бой зданий → РУИНЫ →
    /// ЗАХВАТ → экономика (добыча, поля) → стройка → шахты → апгрейды →
    /// найм → доход → курс рынка → отряды(post: hold/aggressive/роспуск).
    ///
    /// Захват стоит сразу за боем: он не смотрит на hp, но обязан идти по уже
    /// применённым смертям (мёртвого не захватывают), а его `_unit_Stop`
    /// должен отменить приказ до фаз экономики и стройки.
    ///
    /// Рамка матча (`victory::run`) — предпоследняя фаза: живость игрока
    /// обязана меряться по осевшему состоянию тика, а конец матча — по уже
    /// посчитанной живости (docs/design/ya7-victory.md §3). Замыкает тик
    /// семплирование графиков статистики (`stats::run`): точка обязана
    /// увидеть и добивание проигравшего, и найм этого тика
    /// (docs/design/statistics.md §4).
    ///
    /// Доход шахт стоит ПОСЛЕ всех фаз, которые могут изменить число сидящих
    /// внутри: в оригинале `_player_ProcessResourceIncome` вызывается из
    /// прогресс-тика игрока (units/global.inc/progress.inc:145-148), то есть
    /// тоже по факту уже случившихся входов и выходов.
    ///
    /// Курс рынка (`_res_ProcessEconomy`, res.script:270-309) идёт следом за
    /// доходом: множитель скорости считается по суммарному ПРИРОСТУ ресурсов
    /// всех игроков за тик (res.script:261), значит все начисления должны уже
    /// случиться. Сами сделки исполняются раньше — в фазе команд, как и всё
    /// остальное, что игрок приказывает.
    pub fn step(&mut self, commands: &[Command]) {
        self.step_observed(commands, &mut |_| {});
    }

    /// Тот же тик, но с колбэком на границе каждой фазы — замерялка времени
    /// живёт СНАРУЖИ ядра (железное правило 3: `std::time` в `crates/sim`
    /// запрещён). Колбэк ничего не мутирует и в состояние не входит, поэтому
    /// `step` и `step_observed` дают побитово одинаковый мир.
    ///
    /// Имена фаз стабильны: по ним раннер складывает разбивку тика
    /// (`headless-runner --bench --phases`, `docs/design/perf-plan.md` §2.4).
    pub fn step_observed(&mut self, commands: &[Command], obs: &mut dyn FnMut(Phase)) {
        // Мгновенные разрывы возможны до фазы движения снарядов.
        self.projectile_impacts.clear();
        self.blockhouse_shots.clear();
        self.tower_shots.clear();
        // `gbool_gui_gatefinished := False` в конце кадра GUI
        // (doprogress.inc:1737): флаг живёт ровно один тик и гасится ДО того,
        // как апгрейд ворот может поставить его снова.
        self.gate_finished = false;
        // Производные счётчики игроков (кирпич N-P5): мир из снапшота или
        // свежесобранный приходит с пустым `Scratch`, и кэш собирается здесь —
        // один проход по юнитам за всю жизнь мира, дальше только дельты.
        self.ensure_player_counts();
        // Тег состояния ПРЕДЫДУЩЕГО тика (`GetGameObjectMyPrevStatesTag`,
        // units/unit.inc/ontagstates.inc:204). Снимается ПЕРВОЙ фазой, до
        // команд: приказ атаки берёт оружие в руки в том же такте, в котором
        // юнит входит в состояние `attackN`, и «предыдущим» обязан остаться
        // тег ДО приказа (кирпич N-K31).
        combat::latch_state_tags(self);
        obs("state_tags");
        for cmd in commands {
            self.apply(cmd);
        }
        obs("commands");
        let mut grid = std::mem::take(&mut self.scratch.grid);
        grid.rebuild(&self.map, &self.units);
        self.scratch.grid = grid;
        obs("grid");
        self.rebuild_node_grid();
        obs("node_grid");
        // Каданс стейт-машины ОБЪЕКТА (кирпичи N-K63/N-K64): накопитель
        // миллисекунд каждого юнита и здания и число тактов, которые объект
        // делает в этом тике мира. Стои́т ПЕРВОЙ из содержательных фаз, потому
        // что её результат читают гейты `progresstick mod N` — `movement`
        // (mod 3), `rally` (mod 31), `upkeep::rolls` (каждый такт). Сам
        // `progress_tick` двигает `cadence::commit` в конце тика: в оригинале
        // инкремент — последний оператор тела такта, а гейты читают копию,
        // снятую в его начале (`units/building.inc/nothing.inc:12`, `:492`).
        crate::cadence::run(self);
        obs("cadence");
        squad::pre(self);
        obs("squad_pre");
        combat::acquire(self);
        obs("acquire");
        // Сопровождение охраны (`gc_obj_order_type_guard`, miscext.script:
        // 491-579). Стои́т МЕЖДУ выбором цели и движением, как у оригинала:
        // диспетчер приказов (`_misc_DoProgressOrders`) ставит охраннику
        // целевую точку, а движок движет его уже после — то есть в этом же
        // тике (`progress.inc`). Погоня за врагом при этом главнее:
        // `movement::run` разбирает `chase` раньше приказа.
        crate::guard::run(self);
        obs("guard");
        // Коридор выхода из ворот (`gc_obj_order_type_leavebuilding`). Стои́т
        // ДО движения: новорождённого `movement::run` не видит вовсе
        // (`is_playable` на нём ложна), а идти сквозь контур своего здания
        // ему надо — точки врезаны в трек напрямую, занятость в этой ветке
        // не проверяется (`progress/progress.inc/nothing.inc:219-266`).
        // Флаг `walking` (тег `gc_statetag_move_walk`) в коридоре принадлежит
        // ЭТОЙ фазе: расталкивание движения его у юнита `is_being_born` не
        // трогает (кирпич N-K101), иначе выставленный здесь флаг гасился бы
        // тем же тиком и выходящий скользил бы в стойке.
        crate::birth::run(self);
        obs("birth");
        // «Корабль не на воде ищет воду» (`unit.inc/nothing.inc:566-584`).
        // Место — последний блок такта юнита, прямо над диспетчером приказов
        // (`_misc_DoProgressOrders`, `:585`): выданный здесь приказ движение
        // исполняет в ЭТОМ же тике.
        crate::naval::run(self);
        // Диспетчер приказов сразу после проверки воды (unit.inc/nothing.inc:585).
        crate::fishing::run(self);
        obs("naval");
        let mut rejected_builders = movement::run(self);
        obs("movement");
        // Атака при столкновении (`_misc_Collided`, miscext.script:1237-1290,
        // кирпич N-R1-b): позиции и флаг `walking` уже осели, приказ атаки
        // вклинивается ПЕРЕД текущим, разбирает его `acquire` следующего тика.
        crate::collide::run(self);
        obs("collide");
        combat::attack(self);
        obs("attack");
        crate::projectile::run(self);
        obs("projectile");
        crate::building_combat::run(self);
        obs("building_combat");
        // Стадии руин (`DeathStage1`/`DeathStage2`, кирпич N-R1-d): в
        // оригинале это отложенные состояния стейт-машины САМОГО здания,
        // поэтому фаза стои́т вплотную к его тику. Здесь и только здесь
        // освобождаются клетки под покойником.
        crate::ruins::run(self);
        obs("ruins");
        crate::capture::run(self);
        obs("capture");
        economy::run(self, &rejected_builders);
        obs("economy");
        crate::field::run(self);
        obs("field");
        construction::run(self, &mut rejected_builders);
        obs("construction");
        crate::mine::run(self);
        obs("mine");
        // Десант (кирпич N-K81b): таймеры парома, посадка, выгрузка по
        // аппарели. Те же ветки диспетчера, что у шахты (`gotomine,
        // gototransport :`, miscext.script:361), поэтому стои́т вплотную к ней.
        crate::transport::run(self, &rejected_builders);
        obs("transport");
        crate::upgrade::run(self);
        obs("upgrade");
        production::run(self);
        obs("production");
        // Сдвиг временной точки сбора и накопление `standtime`. Строго ПОСЛЕ
        // найма: у оригинала блок `nothing.inc:441` идёт следом за
        // `ExecuteState('DoProgressOrders')` (`:438`), то есть новобранец
        // этого тика уходит по `rallytmp`, посчитанной раньше.
        crate::rally::run(self);
        obs("rally");
        crate::mine::process_income(self);
        obs("mine_income");
        // Содержание армии (`_player_ProcessResourceConsume`): списание и флаги
        // голода/бунта СРАЗУ после дохода (progress.inc:146-147), броски по
        // юнитам — после обновления флагов, но ДО рынка (курс читает суммы
        // ресурсов уже после списания, спека §7.1).
        crate::upkeep::run(self);
        obs("upkeep");
        crate::upkeep::rolls(self);
        obs("upkeep_rolls");
        crate::market::run(self);
        obs("market");
        squad::post(self);
        obs("squad_post");
        // Заход ИИ (`sim.ai-skirmish`): раз в 48 тиков за бота, врастяжку по
        // слоту. У миров без ботов — мгновенный выход (голдены идут по-старому).
        // Стои́т после боя и содержания: ИИ решает по УЖЕ осевшему состоянию
        // тика, а его приказы движения/найма исполняются со следующего тика.
        crate::ai::run(self);
        obs("ai");
        crate::victory::run(self);
        obs("victory");
        // Догон тратимой казны накопителем (`WriteRes`, `writeres.inc:87-91`).
        // Место — как в глобальном такте оригинала: после конца перемирия
        // (`progress/progress.inc/nothing.inc:658-695`) и ДО семплирования
        // графиков (`:716-743`), сам вызов — `:697-702` (спека
        // `frame-cycle.md` §3.2, пункты 17-19). Значит добытое в этом тике
        // становится тратимым не раньше конца тика, а на нечётных тиках —
        // только в следующем: период `WriteRes` = 2 тика.
        crate::treasury::run(self);
        obs("write_res");
        crate::stats::run(self);
        obs("stats");
        // Инкремент `arg_obj.progresstick` — ПОСЛЕДНЕЕ действие тела такта
        // (`building.inc/nothing.inc:492`, `unit.inc/nothing.inc:588`), и у
        // нас тело такта — весь тик мира, поэтому инкремент стои́т здесь.
        crate::cadence::commit(self);
        obs("cadence_commit");
        self.tick += 1;
    }
}
