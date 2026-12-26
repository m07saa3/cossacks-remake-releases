//! Эконом-бутстрап бота — первые минуты партии (`sim.ai-skirmish` §5.2-5.3,
//! §5.5 строка 1, §5.6; кирпич N-K15).
//!
//! Сокращения ссылок те же, что в спеке `docs/spec/ai-skirmish.md`:
//! `EAI` = `data/scripts/units/global.inc/progresseconomicai.inc`,
//! `AIL` = `data/scripts/lib/ai.script`, `G` = `data/scripts/dmscript.global`.
//!
//! # Что здесь есть
//!
//! * **Первый заход — только инициализация** (`EAI:3910-3919`): центр = центроид
//!   ВИДИМЫХ крестьян (`_ai_FindCenter`, `EAI:1573-1603`), фиксируется на всю
//!   партию; `inittime`. Никаких действий.
//! * **Пересборка состояния каждый заход** (`_ai_EnumUnits`, `EAI:1605-1949`) в
//!   локальный [`Enum`]: крестьяне, свободные крестьяне, счётчик зданий по
//!   `airole` (только достроенные, `EAI:1702`), `onFood/onWood/onStone`
//!   (`_ai_CalculateCurrentResourceCollection`, `EAI:680-705`).
//! * **Эры** `era_food`/`era_wood` (`G:484-485`): переключение по факту
//!   ДОСТРОЕННОЙ мельницы (`EAI:2685-2686`).
//! * **Лестница застройки** (`_ai_BuildHouses`, `EAI:2677-3003`; кирпичи
//!   N-K32, N-K33): чистая часть — [`ladder_wants`], гейты ресурсов и доступа
//!   — [`building_gate`]. Перенесены строки 1-16 и 18: мельница, ратуша,
//!   рынок, дом Турции/Алжира, ШАХТЫ, кузница, казармы XVII, ратуши ×5/×6,
//!   стойла, академия, дипцентр, артдепо, храм, склады по `(onWood+onStone)
//!   div 25`, дома по запасу лимита ферм и артдепо по запасу железа.
//!   Строки башен (17) и порта (19) — долг, разбор
//!   `docs/design/nk32-ai-ladder.md`.
//! * **Шахты** (`_ai_TryMine`, `EAI:1122-1275`; кирпич N-K33): шахтные строки
//!   лестницы идут не в очередь идей, а сразу в [`try_mine`] — котлован
//!   ставится на ближайшую годную залежь ([`closest_ore`],
//!   `_ai_GetClosestOrePlaceWithRes`) в этом же заходе, `min/maxpeasants = 5`.
//!   Место занято своими — [`push_away_from_ore`]. Гейт всех строк —
//!   [`build_mines_gate`] (`_ai_BuildMines`, `EAI:350-356`), а он требует
//!   апгрейда `food140`, ради которого перенесена одна строка
//!   [`crate::ai_upg::make_upgrades`].
//! * **Еда бота — поле у мельницы** (`_ai_SendFreePeasantsToGainFood`,
//!   `EAI:707-804`; кирпич N-K33): цель по еде даёт строка еды таблицы
//!   [`resbalance`] (`_ai_ResourcesDistributionScript`, `EAI:2000-2081`),
//!   недостача добирается свободными крестьянами на СОЗРЕВШУЮ клетку в
//!   радиусе 30 от первой мельницы, а при голоде и при непокрытой недостаче —
//!   отъёмом работающих на дереве и камне в радиусе 25 ([`reassign_to_food`],
//!   4 крестьянина на дереве и камне остаются всегда).
//! * **Стартовый разгон крестьян** (`EAI:3172-3184`): при `peasants < 25` и
//!   `TimeFromStart < 4` мин заказать `needpeasants` (1 при еде < 700, иначе
//!   `ратуш*2`).
//! * **Очередь идей LIFO** (`_ai_ProcessIdeas`, `EAI:3274`): идеи разбираются
//!   от конца к началу, здания уходят в 12 слотов стройплощадок (`G:464`),
//!   юниты — в производство (`_ai_ProduceUnits`, `EAI:3242-3266`).
//! * **Стройплощадка** (`_ai_GetConstructionSite`, `EAI:3357-3479`): до 11
//!   попыток со случайным сдвигом в квадрате `attemptstostand + numTries`,
//!   `+10` к радиусу за заход; при успехе — котлован через
//!   [`crate::construction`] и расчёт `min/maxpeasants` (`EAI:3444-3457`).
//! * **Зов крестьян** (`_ai_CallPeasantsToBuildProject`, `EAI:3481-3517`) —
//!   только из СВОБОДНЫХ; контроль стройки (`EAI:3519-3533`).
//! * **Место под ратушу и склад** (`_ai_FindBestPlaceForStorehouse`,
//!   `EAI:440-541`; кирпич N-K22): точка идеи ролей `center`/`store` — центр
//!   лучшей ячейки res-grid, взвешенной по числу работников и запасу
//!   леса/камня, с отбрасыванием ячеек ближе `gc_ai_MinStoreHouseDist = 9` к
//!   существующему складу и порогом `factor > 12`. Места не нашлось — точка
//!   остаётся центроидом (`EAI:3307-3311`).
//! * **Апгрейды башен** (`_ai_ProgressTowersUpgrades`, `EAI:3636-3686`;
//!   кирпич N-K54) — шаг 11 захода: каждой своей башне следующий
//!   индивидуальный уровень, потолок по сложности 2/3/4/5/5 и жёсткая
//!   двойка без `stone200`.
//! * **Ремонт зданий** (`_ai_RepairHouses`, `EAI:3700-3781`; кирпич N-K53) —
//!   шаг 13 захода: на побитое здание ближе 150 тайлов сгоняются дровосеки и
//!   каменотёсы в радиусе 25 от него, а если там пусто — от центра бота.
//! * **Раскладка крестьян** (`_ai_GainResourcesByPeasants`, `EAI:968-991`;
//!   кирпич N-K36) — целиком: еда по строке таблицы, затем ПРОПОРЦИИ дерева и
//!   камня (`EAI:979-986`, не больше 10 в ветку), затем хвост «ещё двое на
//!   дерево» (`EAI:987-988`). Цель — ячейка res-grid по
//!   `_ai_FindResourceToExtract` (`EAI:806-950`).
//!
//! # Чего здесь НЕТ (долг, перечислено честно)
//!
//! * `_ai_ResourcesDistributionScript` (`EAI:1951-2083`) перенесена ЧАСТИЧНО:
//!   есть строка ЕДЫ и ПРОПОРЦИИ дерева и камня ([`resbalance`], кирпич
//!   N-K36), нет целевых уровней шахт (`resbalance[gold|iron|coal]`,
//!   `EAI:1956-1958`, `EAI:2039-2041`, `EAI:2052-2054`, `EAI:2059-2061`,
//!   `EAI:2071-2073`) — они нужны неперенесённой `_ai_ProgressMinesUpgrades`.
//! * **Экспедиция за дальней залежью** (`dist > 30`, `EAI:1166-1205` +
//!   `_ai_ProgressMineBuilders`, `WAI:3143-3348`) — залежь дальше 30 тайлов от
//!   центра бот не осваивает вовсе; разбор и цена —
//!   `docs/design/nk33-ai-mines-fields.md`.
//! * `_ai_FillMines` (`EAI:1303-1354`) и `_ai_ProgressMinesUpgrades`
//!   (`EAI:1035-1060`) — шахта строится, но крестьянами не добивается и
//!   уровнями не качается.
//! * `_ai_MakeUpgrades` (`EAI:2383-2675`) кроме строки `food140`. Посев
//!   (`_ai_DoSeedWheat`, `EAI:3896-3902`) перенесён — [`crate::field::auto_seed`],
//!   раз в 60 с и всем игрокам сразу, а не только боту.
//! * ОТКАЗ от идеи, когда место склада не нашлось (`EAI:3308-3310`): склад при
//!   уже имеющемся складе и ратуша при `centers > 2` и броске `random > 0.1`
//!   должны выбрасывать идею. У нас идея всегда исполняется в центроид — это
//!   тот же долг, что был до кирпича N-K22 (разбор —
//!   `docs/design/nk22-ai-storehouse.md` §4).
//! * Строки лестницы: башни (`EAI:2926-2932`, нет флага
//!   `aidata.bprogressWar`), порт и корабли (`EAI:2966-3002`, водная карта);
//!   речь о СТРОЙКЕ башен — их апгрейды перенесены (N-K54).
//!   (Повторный посев `_ai_DoSeedWheat` (`EAI:3688-3698`) перенесён —
//!   [`crate::field::auto_seed`]; торговля на рынке — кирпич N-K35, [`crate::ai_trade`],
//!   ремонт — кирпичом N-K53, [`repair_houses`].)
//! * Гейт `not objbase.bproduceenabled` у дипцентра (`EAI:2813`): флага
//!   `bproduceenabled` в ядре нет вовсе (шапка [`crate::access`]), поэтому
//!   стойла-артдепо-храм ждут РЕАЛЬНО построенного дипцентра.
//! * Подтягивание УЖЕ РАБОТАЮЩИХ крестьян спиралью на стройку
//!   (`AIL:1879-1950`): зовём только свободных.
//! * Не перенесена одна проверка стройплощадки — «точка выхода здания не на
//!   территории врага» (`EAI:3429`). Зонные проверки (`centerDist` против
//!   `maxTryDist`, `_player_GetTopologyZoneDanger < 1`) появились вместе с
//!   графом зон ([`crate::zones`], кирпич N-K27).
//! * Порог `standtime` у свободного крестьянина (`EAI:1697`) перенесён:
//!   [`FREE_STAND_TICKS`] и [`FREE_STAND_TICKS_EARLY`]. Само поле —
//!   [`crate::world::Unit::stand_time`], растёт в [`crate::rally`].

use crate::ai::{bot_flag, Idea, Project, MAX_CONSTRUCTION_SITES};
use crate::building::BuildingId;
use crate::economy::{RES_FOOD, RES_STONE, RES_WOOD};
use crate::fx::{fx_sqrt, Fx, V2};
use crate::world::{Order, UnitId, World};
use data::nation::ai_role;
use std::collections::BTreeMap;

/// `gc_ai_dist_mines_expansion` (`G:506`) — дальше этого залежь боту не нужна.
const MINE_EXPANSION_DIST: i32 = 85;
/// Порог экспедиции (`EAI:1166`): ближе — обычная стройка, дальше — армия
/// поселенцев (не перенесена, см. шапку).
const MINE_SETTLERS_DIST: i32 = 30;
/// `minpeasants = maxpeasants = 5` у шахты (`EAI:1231-1235`).
const MINE_PEASANTS: usize = 5;
/// Радиус расталкивания своих у занятой залежи (`EAI:1241`).
const MINE_PUSH_RADIUS: i32 = 3;
/// `gc_epsilon + 0.5` (`G:814`) — ближе этого к залежи здание уже стоит.
const ORE_BUSY_NUM: i64 = 501;
/// `gc_unit_runawaydist` (`G:199`) — потолок шага отхода, сотыми долями.
const RUNAWAY_DIST_NUM: i64 = 350;
/// `gc_objectEpsilonDist*3` (`G:817`) — пол шага отхода, сотыми долями.
const RUNAWAY_MIN_NUM: i64 = 75;
/// Радиус сбора полей вокруг мельницы (`EAI:731`).
const FOOD_FIELD_RADIUS: i32 = 30;
/// Радиус отъёма работающих крестьян на еду (`EAI:750`, `EAI:777`).
const FOOD_REASSIGN_RADIUS: i32 = 25;
/// «4 крестьянина всегда остаются на дереве и камне» (`EAI:795-798`).
const FOOD_KEEP_ON_WOOD_STONE: usize = 4;

/// `gc_ai_era_food` (`G:484`).
pub const ERA_FOOD: u8 = 0;
/// `gc_ai_era_wood` (`G:485`).
pub const ERA_WOOD: u8 = 1;

/// `gc_obj_usage_peasant` (`G:330`).
const USAGE_PEASANT: i64 = 23;
/// `gc_obj_usage_farm` (`G:309`) — у фермы своя пара `min/maxpeasants`.
const USAGE_FARM: i64 = 2;

/// `gc_resgrid_size = 4` тайла (`G:63`).
const RES_CELL: i32 = 4;

/// Радиус сканирования res-grid под лес/камень: 40 ячеек вне сценария
/// (`EAI:830-834`).
const SCAN_DIST_CELLS: i32 = 40;

/// Тиков в игровой минуте при 20 Гц — для `_ai_GetTimeFromStart` (`EAI:341`,
/// оно считает МИНУТЫ).
const TICKS_PER_MINUTE: u64 = 20 * 60;

/// Порог простоя свободного крестьянина: `standtime > 0.5` секунды
/// (`EAI:1697`). У нас `standtime` — ТИКИ ([`crate::rally`]), поэтому
/// «строго больше 10».
const FREE_STAND_TICKS: u16 = crate::TICK_RATE as u16 / 2;

/// Тот же порог в первые полторы минуты партии У ЧЕЛОВЕКА: `standtime > 3`
/// (`bfreepeasantlongidle`, `EAI:1666` и `EAI:1697`). У бота длинного порога
/// нет вовсе — он стоит только на слоте, за которым сидит игрок.
const FREE_STAND_TICKS_EARLY: u16 = 3 * crate::TICK_RATE as u16;

/// `GetGameTime < 90` (`EAI:1666`) — время ПАРТИИ, а не время от инициализации
/// советника (`_ai_GetTimeFromStart`, `EAI:341`, считает иначе).
const EARLY_GAME_TICKS: u64 = 90 * crate::TICK_RATE as u64;

// ---- константы `_ai_FindBestPlaceForStorehouse` (`EAI:440-541`) ----------

/// `gc_ai_MinStoreHouseDist = 9` (`G:482`) — ячейка годится, только если
/// БЛИЖАЙШИЙ существующий склад/ратуша дальше этого (`EAI:499`, `EAI:511`).
const MIN_STOREHOUSE_DIST: i32 = 9;

/// `cminfactor = 12` (`EAI:444`) — порог веса ячейки, строго больше
/// (`EAI:517`).
const MIN_FACTOR: i32 = 12;

/// `cmindst = 8` (`EAI:445`) — база, от которой считается прибавка за
/// удалённость (`EAI:513`).
const DST_BASE: i32 = 8;

/// `crescountWeight = 4` (`EAI:446`) — делитель запаса ресурса в весе
/// (`EAI:516`).
const RESCOUNT_WEIGHT: i32 = 4;

/// `cdstWeight = 3` (`EAI:447`) — шаг лестницы удалённости и её потолок
/// `cdstWeight*3 = 9` (`EAI:514-515`).
const DST_WEIGHT: i32 = 3;

/// `cworkerCount = 20` (`EAI:448`) — числитель прибавки «ячейка в зоне моего
/// центра» (`EAI:483`).
const WORKER_BONUS_NUM: i32 = 20;

/// Вычитаемое той же прибавки: `floor(20/(pathdist*4+1) - 10)` (`EAI:483`).
const WORKER_BONUS_SUB: i32 = 10;

/// `gc_MaxInt` (`G:11`) — «бесконечно далеко»: `pathdist` ячейки, у которой
/// зоны нет вовсе (`EAI:478`).
const MAX_INT: i32 = i32::MAX;

/// «Домов в проектах меньше трёх» — единственное правило `_ai_TryUnit` для
/// роли `gc_ai_unit_house` (`EAI:1379`): цель 400 из лестницы (`EAI:2862`)
/// сама по себе ничего не ограничивает.
const MAX_HOUSE_PROJECTS: i32 = 3;

/// Состояние, которое оригинал пересобирает каждый заход в `_ai_EnumUnits`
/// (`EAI:1605-1949`). У нас оно ЛОКАЛЬНОЕ: это чистая производная от [`World`],
/// в снапшоте ей делать нечего (правило «всё состояние — в World» касается
/// того, что влияет на будущее, а не кэша одного захода).
pub(crate) struct Enum {
    /// `peasantlist` (`EAI:1698`).
    peasants: Vec<UnitId>,
    /// `freepeasant` (`EAI:1699`) — расходуемый за заход список.
    free: Vec<UnitId>,
    /// `unitsamount[cid][airole]` (`EAI:1689`); здания — только ДОСТРОЕННЫЕ.
    ///
    /// Вывод не из `EAI:1702`: инкремент `EAI:1689` стои́т ВЫШЕ этой проверки
    /// и от `bbuilt` не зависит. Правда — во второй ветке состояния,
    /// `gc_statetag_essential_birth` (`EAI:1842-1857`): там объект в
    /// «рождении», то есть недостроенный, и счётчик растёт только под
    /// `if (not bbuilding)` (`EAI:1851-1854`). Значит недостроенное ЗДАНИЕ в
    /// `unitsamount` не попадает вовсе, а недостроенный ЮНИТ (в очереди
    /// найма) — попадает.
    roles: [i32; 55],
    /// `towers` (`EAI:1712`) — ДОСТРОЕННЫЕ башни игрока, в порядке ОБРАТНОМ
    /// появлению: тот же одинарный разворот, что у `mills` и `damaged`
    /// (набор в нисходящем проходе `EAI:1668`, чтение с начала списка,
    /// `EAI:3645`). Порядок наблюдаем: апгрейд каждой башни СРАЗУ списывает
    /// деньги, и при нехватке казны их получают первые в списке.
    towers: Vec<BuildingId>,
    /// `damagedBuildings` (`EAI:1718-1719`) — ДОСТРОЕННЫЕ здания игрока с
    /// `hp < maxhp`, кроме роли «дом» (`EAI:1716`). Порядок ОБРАТНЫЙ
    /// появлению по той же причине, что у `mills`: набор идёт нисходящим
    /// проходом (`EAI:1668`), а `_ai_RepairHouses` читает список С НАЧАЛА
    /// (`EAI:3706`) — значит чинится сперва самое новое здание.
    damaged: Vec<BuildingId>,
    /// `milllist` (`EAI:1714`) — позиции ДОСТРОЕННЫХ мельниц в порядке
    /// ОБРАТНОМ появлению: список набирается нисходящим проходом по объектам
    /// игрока (`EAI:1668`), а `_ai_SendFreePeasantsToGainFood` читает
    /// `milllist.Get(0)` (`EAI:719`) — то есть поля собираются вокруг самой
    /// НОВОЙ мельницы. Разворот один, гасить его нечем (ср. `stores`).
    mills: Vec<V2>,
    /// `storelist` — позиции «складов» бота. Оригинал кладёт туда ТРИ разных
    /// вида записи: достроенную ратушу (`EAI:1710`), достроенный склад
    /// (`EAI:1713`) и НЕДОСТРОЕННЫЙ склад (`EAI:1874`); недостроенная ратуша
    /// в список НЕ попадает.
    ///
    /// Порядок ЗНАЧИМ (с кирпича N-K67): недостижимый склад роняет всю ячейку
    /// ресурсов, и до какого склада дойдёт дело, решает отсев по прямой
    /// (`EAI:491-493`). Оригинал разворачивает список ДВАЖДЫ — набор идёт
    /// внутри `for i := GetPlayerGameObjectsCountByHandle(plHnd)-1 downto 0`
    /// (`EAI:1668`), чтение — `for k := storecount-1 downto 0` (`EAI:487`), —
    /// и развороты гасят друг друга: осмотр по ВОЗРАСТАНИЮ индекса объекта.
    /// Наш `Vec` собран по возрастанию, поэтому
    /// [`find_best_place_for_storehouse`] читает его ПРЯМЫМ обходом.
    stores: Vec<V2>,
    on_food: i32,
    on_wood: i32,
    on_stone: i32,
}

impl Enum {
    pub(crate) fn count(&self, role: u8) -> i32 {
        self.roles.get(role as usize).copied().unwrap_or(0)
    }
}

/// Знаменатель броска «характера»: `random` оригинала — Float на `[0, 1)`, а
/// все восемь порогов процедуры кратны `0.1`, поэтому целый бросок
/// `r = floor(random · 100)` из `[0, 100)` даёт РОВНО те же вероятности:
/// `random < 0.3` ⟺ `r < 30`, `random > 0.9` ⟺ `r >= 90` (кроме точки
/// `random = 0.9` ровно, мера которой ноль).
/// СВЯЗАНА С ЛИТЕРАЛАМИ порогов в [`develop_flags`] (`90/60/30/50/40/60/30/60`):
/// менять масштаб без пересчёта литералов нельзя — пороги молча разъедутся.
const DEVELOP_ROLL_SCALE: u64 = 100;

/// Пороговая часть `_ai_SetupDevelopingStrategy` (`EAI:3785-3805`) — отдельно
/// от ГПСЧ, чтобы тест мог пройти по границам всех пяти бросков.
///
/// `rolls[i]` — i-й бросок подряд, целое из `[0, DEVELOP_ROLL_SCALE)`.
/// Возвращает маску [`crate::ai::bot_flag`]. Флаг ставится ТОЛЬКО в `true`
/// (кроме первых ДВУХ бросков, `EAI:3787` и `EAI:3790`, — у оригинала они
/// присваивают результат сравнения), а стартовое состояние `bFlags` — весь
/// `false` (`classes.script:2673-2674`), поэтому маска строится с нуля:
/// присвоение `false` в чистую маску — нооп, поведение тождественно.
pub(crate) fn develop_flags(cid: u8, rolls: [u64; 5]) -> u16 {
    let mut f: u16 = 0;
    // Бросок 1 (`EAI:3786-3787`): `bFlags[economic_exp] := (rnd > 0.9)`.
    // Флаг МЁРТВЫЙ (не читается нигде), но бросок обязателен: он двигает
    // поток ГПСЧ перед четырьмя живыми.
    if rolls[0] >= 90 {
        f |= 1 << bot_flag::ECONOMIC_EXP;
    }
    // Бросок 2 (`EAI:3789-3790`): `bFlags[uniq_inf17] := (rnd > 0.6)`.
    if rolls[1] >= 60 {
        f |= 1 << bot_flag::UNIQ_INF17;
    }
    // Бросок 3 (`EAI:3792-3795`): `< 0.3` — уникальная конница XVII, иначе
    // `< 0.5` — драгуны; при `>= 0.5` не ставится ничего.
    if rolls[2] < 30 {
        f |= 1 << bot_flag::UNIQ_CAV17;
    } else if rolls[2] < 50 {
        f |= 1 << bot_flag::DRAG_CAV17;
    }
    // Бросок 4 (`EAI:3797-3800`): `< 0.4` — уникальная пехота XVIII, иначе
    // `< 0.6` И ТОЛЬКО Шотландия (`cid_sco = 21`, `EAI:28`) — гренадёры.
    if rolls[3] < 40 {
        f |= 1 << bot_flag::UNIQ_INF18;
    } else if cid == CID_SCO && rolls[3] < 60 {
        f |= 1 << bot_flag::GRENADIER;
    }
    // Бросок 5 (`EAI:3802-3805`): `< 0.3` — гусары, иначе `< 0.6` — кирасиры.
    if rolls[4] < 30 {
        f |= 1 << bot_flag::HUSSAR;
    } else if rolls[4] < 60 {
        f |= 1 << bot_flag::CUIRASSIERS;
    }
    f
}

/// `_ai_SetupDevelopingStrategy` (`EAI:3783-3805`) — «характер» бота на всю
/// партию. Вызывается РОВНО ОДИН раз, из инициализирующего захода
/// (`EAI:3917`).
///
/// Пять бросков идут строго ПОДРЯД и в исходном порядке: порядок — часть
/// детерминизма (спека `ai-skirmish.md` §9 п. 2 «5 бросков идут строго
/// подряд»), при перестановке «характеры» разойдутся. Источник случайности —
/// [`World::rng`], как требует правило ядра.
pub(crate) fn setup_developing_strategy(w: &mut World, bot: u8) {
    let cid = w.player(bot).nation;
    let mut rolls = [0u64; 5];
    for r in rolls.iter_mut() {
        *r = w.rng.range(DEVELOP_ROLL_SCALE);
    }
    let flags = develop_flags(cid, rolls);
    let ai = &mut w.player_mut(bot).ai;
    // Заход инициализирующий: остальные биты маски (`trade_coal_once`) тут
    // ещё нулевые, «характер» — единственный писатель.
    debug_assert_eq!(ai.flags, 0);
    ai.flags |= flags;
}

/// Заход экономики (`EAI:3829-3921`), срез. Порядок шагов — как в оригинале.
pub(crate) fn pass(w: &mut World, bot: u8) {
    // Первый заход в партии — только инициализация (`EAI:3910-3919`).
    if !w.player(bot).ai().center_found {
        let center = find_center(w, bot);
        {
            let ai = &mut w.player_mut(bot).ai;
            ai.center_found = true;
            ai.center = center;
        }
        // `_ai_InitInitialLists` (`AIL:428-466`) у нас не хранится: таблица
        // ролей `aiunit[cid][airole]` пересобирается каждый заход
        // ([`role_table`]), `avUnits` живёт дополнением в [`crate::ai::AiState`],
        // `developmentera[*] := 0` — это `AiState::era` по умолчанию.
        setup_developing_strategy(w, bot);
        let tick = w.tick;
        w.player_mut(bot).ai.init_tick = tick;
        return;
    }

    let mut st = enumerate(w, bot);
    let cid = w.player(bot).nation;
    let roles = role_table(w, cid);

    // Шаг 5 захода (`EAI:3862`): `_ai_ResourcesDistributionScript` считается ДО
    // `_ai_BuildHouses`, а эру переключает именно `_ai_BuildHouses`
    // (`EAI:2685`). Значит на заходе, где достроилась мельница, таблица ещё
    // читается по эре ЕДЫ и остаётся нулевой — отсюда порядок здесь.
    let balance = resbalance(w, bot, &st);

    // `_ai_MainConstructionIdeasScript` (`EAI:3165-3193`) для единственной
    // нации игрока: несколько `controllednations` — долг (спека §8).
    let mut ideas: Vec<Idea> = Vec::new();
    build_houses(w, bot, &roles, &st, &mut ideas);
    crate::ai_upg::make_upgrades(w, bot, &roles, &st, &mut ideas);
    // `_ai_RequestUnitsProduction` — военный срез ai.rs (без гейта `food140`,
    // расхождение записано там же).
    crate::ai::hire_army(w, bot);
    peasant_boost(w, bot, &roles, &st, &mut ideas);
    // Рынок (`EAI:3187-3193`): хвост той же процедуры идей, ДО их разбора
    // (`_ai_ProcessIdeas`, `EAI:3869`).
    if crate::ai_trade::trade_gate(
        st.count(ai_role::MARKET),
        w.map_options().millions(),
        time_from_start(w, bot),
    ) {
        crate::ai_trade::do_trade(w, bot, &roles, &st);
    }
    // Сброс стартовых «миллионов» (`EAI:3195-3212`) — отдельная ветка СРАЗУ
    // за вызовом торговли, до конца процедуры идей (`EAI:3215`).
    if crate::ai_trade::millions_gate(
        nation_is_europe(cid),
        w.map_options().millions(),
        time_from_start(w, bot),
        st.count(ai_role::MARKET),
    ) {
        crate::ai_trade::do_millions_dump(w, bot);
    }

    process_ideas(w, bot, &roles, &st, ideas);
    // Позванные на стройку крестьяне ВЫХОДЯТ из `freepeasant`
    // (`_misc_CopyIntListRange(..., bRemove = true)`, `EAI:3495`), поэтому
    // раскладка ниже их уже не видит: иначе приказ добычи затёр бы приказ
    // стройки в том же заходе.
    process_construction(w, bot, &mut st);
    let damaged = std::mem::take(&mut st.damaged);
    let towers = std::mem::take(&mut st.towers);
    gain_resources_by_peasants(w, bot, st, balance);
    // Шаг 11 захода (`EAI:3893-3894`) — после раскладки крестьян (`EAI:3878`)
    // и до ремонта (`EAI:3907`).
    progress_towers_upgrades(w, bot, &towers);
    // Шаг 13 захода (`EAI:3905-3907`) — последний. Список побитых зданий снят
    // с `st` заранее: раскладка забирает `st` целиком.
    repair_houses(w, bot, &damaged);
}

// ---- инициализация -------------------------------------------------------

/// `_ai_FindCenter` (`EAI:1573-1603`): среднее арифметическое позиций ВСЕХ
/// видимых крестьян игрока; крестьян нет — точка (0,0), ровно как в оригинале
/// (`count = 0` оставляет нули).
///
/// Тумана в ядре нет (решение владельца «туман в клиент»), поэтому
/// `GetGameObjectVisibleByHandle` здесь всегда истина.
fn find_center(w: &World, bot: u8) -> V2 {
    let mut sum = V2::ZERO;
    let mut n = 0i64;
    for u in &w.units {
        if !u.is_playable() || u.owner != bot {
            continue;
        }
        if w.classes[u.class as usize].usage != USAGE_PEASANT {
            continue;
        }
        sum = sum + u.pos;
        n += 1;
    }
    if n == 0 {
        return V2::ZERO;
    }
    V2::new(sum.x / n, sum.y / n)
}

// ---- пересборка состояния ------------------------------------------------

/// `airole` члена нации по индексу класса-здания и класса-юнита. Таблица
/// `aiunit[cid][airole]` оригинала (`AIL:428-466`) — обратное отображение.
pub(crate) struct RoleTable {
    /// `airole → индекс класса ЗДАНИЯ`.
    building: Vec<(u8, u16)>,
    /// `airole → индекс класса ЮНИТА`.
    unit: Vec<(u8, u16)>,
}

impl RoleTable {
    pub(crate) fn building_of(&self, role: u8) -> Option<u16> {
        self.building
            .iter()
            .find(|(r, _)| *r == role)
            .map(|(_, c)| *c)
    }
    pub(crate) fn unit_of(&self, role: u8) -> Option<u16> {
        self.unit.iter().find(|(r, _)| *r == role).map(|(_, c)| *c)
    }
    fn role_of_building(&self, class: u16) -> u8 {
        self.building
            .iter()
            .find(|(_, c)| *c == class)
            .map_or(ai_role::NONE, |(r, _)| *r)
    }
    fn role_of_unit(&self, class: u16) -> u8 {
        self.unit
            .iter()
            .find(|(_, c)| *c == class)
            .map_or(ai_role::NONE, |(r, _)| *r)
    }
}

/// `aiunit[cid][airole]` (`_ai_InitInitialLists`, `AIL:437-444`).
///
/// **Побеждает ПОСЛЕДНИЙ**: оригинал идёт по всему ростеру в порядке id и
/// присваивает `aiunit[i][airole] := j` без проверки занятости (`AIL:440-443`),
/// то есть каждый следующий член с той же ролью ЗАТИРАЕТ предыдущего. Сегодня
/// у ролей нашего среза (мельница, ратуша, рынок, крестьянин) член ровно один,
/// но на строках 2-19 лестницы роли дублируются, и правило начнёт быть видно.
///
/// У оригинала таблица считается один раз и живёт в `TAiData`; у нас она
/// чистая производная от `data::nation` и состоянием не является.
pub(crate) fn role_table(w: &World, cid: u8) -> RoleTable {
    let nation = data::nation::build(cid);
    let mut building: Vec<(u8, u16)> = Vec::new();
    let mut unit: Vec<(u8, u16)> = Vec::new();
    let put =
        |v: &mut Vec<(u8, u16)>, role: u8, class: u16| match v.iter_mut().find(|(r, _)| *r == role)
        {
            Some(slot) => slot.1 = class,
            None => v.push((role, class)),
        };
    for m in nation.members.iter().skip(1) {
        if m.airole == ai_role::NONE {
            continue;
        }
        if let Some(bi) = crate::classgen::building_index_for(&w.building_classes, cid, &m.sid) {
            put(&mut building, m.airole, bi);
            continue;
        }
        if let Some(ui) = crate::classgen::class_index(&w.classes, &m.sid) {
            put(&mut unit, m.airole, ui);
        }
    }
    RoleTable { building, unit }
}

/// `_ai_EnumUnits` + `_ai_CalculateCurrentResourceCollection` (срез).
pub(crate) fn enumerate(w: &World, bot: u8) -> Enum {
    let cid = w.player(bot).nation;
    let roles = role_table(w, cid);
    // `bfreepeasantlongidle := not bai and (GetGameTime<90)` (`EAI:1666`):
    // первые 90 секунд партии крестьянин ЧЕЛОВЕКА должен простоять три
    // секунды, а не полсекунды. У бота — всегда полсекунды.
    let long_idle = !w.player(bot).is_bot() && w.tick < EARLY_GAME_TICKS;
    let stand_need = if long_idle {
        FREE_STAND_TICKS_EARLY
    } else {
        FREE_STAND_TICKS
    };
    let mut st = Enum {
        peasants: Vec::new(),
        free: Vec::new(),
        roles: [0; 55],
        towers: Vec::new(),
        damaged: Vec::new(),
        mills: Vec::new(),
        stores: Vec::new(),
        on_food: 0,
        on_wood: 0,
        on_stone: 0,
    };
    for (i, u) in w.units.iter().enumerate() {
        if !u.is_playable() || u.owner != bot {
            continue;
        }
        let role = roles.role_of_unit(u.class);
        if role != ai_role::NONE {
            st.roles[role as usize] += 1;
        }
        if w.classes[u.class as usize].usage != USAGE_PEASANT || u.is_inside() {
            continue;
        }
        let id = UnitId {
            index: i as u32,
            generation: u.generation,
        };
        st.peasants.push(id);
        match u.order {
            // `_ai_CalculateCurrentResourceCollection` (`EAI:684-697`): считается
            // ПЕРВЫЙ приказ и его вид ресурса.
            Order::Gather { kind, .. } => match kind {
                RES_FOOD => st.on_food += 1,
                RES_WOOD => st.on_wood += 1,
                RES_STONE => st.on_stone += 1,
                _ => {}
            },
            // «Крестьянин свободен» (`EAI:1697-1698`): `orders[0] = none`, не в
            // отряде и простоял дольше порога. Приказ ЛЮБОГО вида (движение,
            // добыча, стройка, охрана) из списка выводит — этим и только этим
            // оригинал отличает «сам освободился» от «игрок его занял».
            Order::Idle if u.squad.is_none() && u.stand_time > stand_need => st.free.push(id),
            _ => {}
        }
    }
    // ПОРЯДОК `freepeasant` (кирпич N-K36). Список набирается внутри
    // `for i := GetPlayerGameObjectsCountByHandle(plHnd)-1 downto 0`
    // (`EAI:1668`, добавление — `EAI:1698`), а расходуется С НАЧАЛА:
    // `_misc_CopyIntListRange(dst, freepeasant, 0, count, true)`
    // (`EAI:955`, `misc.script:1921-1924`) забирает первые `count` и удаляет
    // их. Разворот здесь ОДИН, значит оригинал раздаёт работу крестьянам с
    // НАИБОЛЬШИМ индексом объекта — переворачиваем и мы.
    //
    // ДОПУЩЕНИЕ то же, что в `find_best_place_for_storehouse`: порядок
    // `GetGameObjectHandleByIndex` = порядок появления (наш порядок
    // `w.units`); из скриптов он не выводится.
    st.free.reverse();
    for (bi, b) in w.buildings.iter().enumerate() {
        if !b.alive || b.owner != bot {
            continue;
        }
        let role = roles.role_of_building(b.class);
        if !b.built {
            // Недострой: в `unitsamount` он не считается (`EAI:1702`), но
            // недостроенный СКЛАД уже занимает место — `storelist.Add`
            // в ветке `unbuildhouses` (`EAI:1873-1874`). Недостроенная ратуша
            // там не упомянута, поэтому её и у нас нет.
            if role == ai_role::STORE {
                st.stores.push(b.pos());
            }
            continue;
        }
        // Здания: только ДОСТРОЕННЫЕ (`EAI:1842-1857`, разбор — у поля
        // [`Enum::roles`]).
        if role != ai_role::NONE {
            st.roles[role as usize] += 1;
        }
        // `storelist` достроенных: ратуша (`EAI:1710`) и склад (`EAI:1713`).
        if role == ai_role::CENTER || role == ai_role::STORE {
            st.stores.push(b.pos());
        }
        // `milllist` (`EAI:1714`).
        if role == ai_role::MILL {
            st.mills.push(b.pos());
        }
        // `towers` (`EAI:1712`).
        if role == ai_role::TOWER {
            st.towers.push(BuildingId {
                index: bi as u32,
                generation: b.generation,
            });
        }
        // `damagedBuildings` (`EAI:1716-1719`): не «дом» и побит. Роль NONE
        // (здание не из таблицы нации) под `airole <> house` подходит и в
        // список попадает — как в оригинале.
        //
        // ТОНКОСТЬ на будущее: оригинал сравнивает `hp` с ПЕР-ИГРОКОВЫМ
        // `objbase[cid][id].maxhp` (`EAI:1718`), у нас — с классовым.
        // Пер-игроковой прочности зданий в ядре нет вовсе, поэтому сейчас это
        // одно и то же; появятся апгрейды прочности — вспомнить это место.
        if role != ai_role::HOUSE && b.hp < w.building_classes[b.class as usize].maxhp {
            st.damaged.push(BuildingId {
                index: bi as u32,
                generation: b.generation,
            });
        }
    }
    // ПОРЯДОК `milllist` — та же композиция, что у `freepeasant` выше
    // (находка судьи по N-K36). Список набирается в нисходящем проходе
    // (`EAI:1714` внутри `EAI:1668`), а `_ai_SendFreePeasantsToGainFood`
    // читает `milllist.Get(0)` (`EAI:719`) — значит поля бот сеет вокруг
    // мельницы с НАИБОЛЬШИМ индексом объекта, то есть самой НОВОЙ.
    // `storelist` разворачивать не надо: у него разворот двойной (N-K67).
    st.mills.reverse();
    // `damagedBuildings` — тот же одинарный разворот: набор в нисходящем
    // проходе (`EAI:1719` внутри `EAI:1668`), чтение с начала списка
    // (`EAI:3706`, `for i := 0 to count-1`).
    st.damaged.reverse();
    // `towers` — и здесь тот же счёт разворотов: `EAI:1712` внутри `EAI:1668`
    // против `EAI:3645` `for i := 0 to count-1`.
    st.towers.reverse();
    st
}

// ---- лестница застройки --------------------------------------------------

// ---- нации (`EAI:7-30`) --------------------------------------------------

/// `cid_aus` (`EAI:7`).
pub(crate) const CID_AUS: u8 = 0;
/// `cid_fra` (`EAI:8`).
pub(crate) const CID_FRA: u8 = 1;
/// `cid_eng` (`EAI:9`).
pub(crate) const CID_ENG: u8 = 2;
/// `cid_rus` (`EAI:11`).
pub(crate) const CID_RUS: u8 = 4;
/// `cid_pru` (`EAI:15`).
pub(crate) const CID_PRU: u8 = 8;
/// `cid_den` (`EAI:21`).
pub(crate) const CID_DEN: u8 = 14;
/// `cid_ukr` (`EAI:12`).
pub(crate) const CID_UKR: u8 = 5;
/// `cid_tur` (`EAI:17`).
pub(crate) const CID_TUR: u8 = 10;
/// `cid_alg` (`EAI:18`).
pub(crate) const CID_ALG: u8 = 11;
/// `cid_pol` (`EAI:13`).
pub(crate) const CID_POL: u8 = 6;

/// `cid_sco` (`EAI:28`).
pub(crate) const CID_SCO: u8 = 21;

/// `_ai_NationIsEurope` (`EAI:313-316`): Европа — все, кроме Украины, Турции,
/// Алжира и Шотландии.
pub(crate) fn nation_is_europe(cid: u8) -> bool {
    !matches!(cid, CID_UKR | CID_TUR | CID_ALG | CID_SCO)
}

/// `_ai_BuildBarracks17` (`EAI:329-332`): «нация казарм XVII» — Украина,
/// Россия, Турция, Алжир.
fn build_barracks17(cid: u8) -> bool {
    matches!(cid, CID_UKR | CID_RUS | CID_TUR | CID_ALG)
}

/// Всё, что `_ai_BuildHouses` (`EAI:2677-3003`) читает из мира. Вынесено в
/// структуру, чтобы саму лестницу ([`ladder_wants`]) можно было проверять
/// юнит-тестом без мира: гейтов в ней два десятка, и собирать под каждый
/// партию — дороже, чем сама механика.
#[derive(Clone, Debug)]
struct Ladder {
    /// `cid` нации бота.
    cid: u8,
    /// `aidata.developmentera[cid]` (`G:484-485`).
    era: u8,
    /// `unitsamount[cid][airole]` — здания только ДОСТРОЕННЫЕ (`EAI:1702`).
    /// У нас одна нация на игрока, поэтому `_ai_GetUnitCountAnyFaction`
    /// (`EAI:96-102`, сумма по всем `cid`) совпадает с `_ai_GetUnitCount`.
    counts: [i32; 55],
    on_wood: i32,
    on_stone: i32,
    /// `gMap.settings.gen.resourcestart = ai_st_res_millions` (`EAI:34`).
    millions: bool,
    /// «Нормальные» — `ai_st_res_normal` (`EAI:32`), гейт дома Турции/Алжира.
    normal_res: bool,
    /// `bIsWaterMap` (`EAI:55`, `_misc_IsWaterMap` misc.script:5464-5467).
    water: bool,
    /// `_unit_CanApplyCountCostByID(cid, aiunit[center], plind, 1)`
    /// (`EAI:2755`) — БУЛЕВО, поэтому `not` перед ним настоящий (спека §3.6
    /// про тождественный `not` касается только ЧИСЕЛ).
    can_afford_center: bool,
    /// `_ai_GetTimeFromStart` (`EAI:339-342`) — целые минуты.
    minutes: u64,
    /// `farmlimit - gPlayer.counter.farmused` (`EAI:2845-2861`).
    farm_headroom: i64,
    /// `gPlayer[plind].bfamine` (`EAI:2920`).
    famine: bool,
    /// `gPlayer[plind].res[gc_resource_type_iron]` (`EAI:2935-2964`).
    iron: i64,
    /// `gPlayer[plind].res[gc_resource_type_gold]` (`EAI:2719`).
    gold: i64,
    /// `gPlayer[plind].res[gc_resource_type_coal]` (`EAI:2731`).
    coal: i64,
    /// `onFood` — крестьян с приказом добычи ЕДЫ (`EAI:2712`).
    on_food: i32,
    /// `_ai_BuildMines` (`EAI:350-356`) — гейт всех шахтных строк.
    build_mines: bool,
}

impl Ladder {
    fn count(&self, role: u8) -> i32 {
        self.counts.get(role as usize).copied().unwrap_or(0)
    }
}

impl Default for Ladder {
    /// «Австрия, эра дерева, ничего не построено, казна пуста» — база для
    /// юнит-тестов лестницы: каждый тест ставит только те поля, которые
    /// гейтит его строка.
    fn default() -> Self {
        Ladder {
            cid: 0,
            era: ERA_WOOD,
            counts: [0; 55],
            on_wood: 0,
            on_stone: 0,
            millions: false,
            normal_res: false,
            water: false,
            can_afford_center: true,
            minutes: 0,
            farm_headroom: i64::MAX,
            famine: false,
            iron: 0,
            gold: 0,
            coal: 0,
            on_food: 0,
            build_mines: false,
        }
    }
}

/// `_ai_BuildMines` (`EAI:350-356`) — «пора копать».
///
/// ```text
/// Result := (millions and TimeFromStart > 10)
///        or (not millions and food140 and onFood > 11
///            and (onWood+onStone) > reqCount and onWood > 0 and onStone > 0)
/// ```
///
/// `reqCount` объявлен и не инициализирован (`EAI:353`), то есть 0;
/// закомментированная строка выше показывает замысел `(TimeFromStart div 3)+10`.
/// Переносим ФАКТИЧЕСКОЕ поведение — при `onWood > 0 and onStone > 0` условие
/// `(onWood+onStone) > 0` уже выполнено, так что оно ничего не решает.
///
/// Блок выше — ПАРАФРАЗ, а не цитата: в самом `EAI:354-355` нет ни одного
/// `not`. Там `gMap.settings.gen.resourcestart = ai_st_res_millions` в первой
/// половине и `<> ai_st_res_millions` во второй, а апгрейд спрашивается прямым
/// вызовом `_ai_UpgradeIsDoneById`. То есть ловушка §3.6 («`not` перед числом
/// тождествен») этой функции не касается вовсе.
fn build_mines_gate(millions: bool, minutes: u64, food140: bool, st: &Enum) -> bool {
    if millions {
        return minutes > 10;
    }
    food140 && st.on_food > 11 && st.on_wood > 0 && st.on_stone > 0
}

/// `_ai_BuildHouses` (`EAI:2677-3003`) — ЧИСТАЯ часть: последовательность
/// вызовов `_ai_TryUnit(role, count)` в порядке оригинала. Ресурсы, доступ и
/// «сколько уже есть» проверяет [`try_building`], а не она.
///
/// Помним про LIFO `_ai_ProcessIdeas` (`EAI:3273`): чем НИЖЕ строка, тем
/// раньше её идея уйдёт в работу.
///
/// Чего в списке нет и почему:
///
/// * **башни** (`EAI:2926-2932`) — гейт `aidata.bprogressWar`, флага военной
///   половины у нас нет;
/// * **порт и корабли** (`EAI:2966-3002`) — только водная карта.
fn ladder_wants(l: &Ladder) -> Vec<(u8, i32)> {
    use ai_role::{
        ACADEMI, ARTDEPO, BA17, BA18, CENTER, DIPCENTER, HOUSE, MARKET, MILL, MINECOAL, MINEGOLD,
        MINEIRON, PORT, SMITH, STABLE, STORE, TEMPLE,
    };
    let mut out: Vec<(u8, i32)> = Vec::new();
    // `EAI:2679-2682`: «Миллионы» просят склад ещё до эр.
    if l.millions {
        out.push((STORE, 1));
    }
    let centers = l.count(CENTER);
    if l.era == ERA_FOOD {
        // `EAI:2687-2695`
        if l.count(MILL) == 0 {
            out.push((MILL, 1));
        }
        out.push((CENTER, if centers == 0 { 1 } else { 2 }));
        return out;
    }

    // Строка 1 (`EAI:2698-2704`). Мельница дублируется буквально: счётчик
    // проектов от добавления идеи не растёт (`_ai_CheckIdeaIsAlreadyInProgress`
    // смотрит ТОЛЬКО стройплощадки, `EAI:1079-1088`), поэтому обе идеи проходят.
    out.push((MILL, 1));
    out.push((CENTER, if centers == 0 { 1 } else { 2 }));
    out.push((MARKET, 1));
    out.push((MILL, 1));

    // Строка 2: дом Турции и Алжира (`EAI:2707-2710`).
    if (l.cid == CID_TUR || l.cid == CID_ALG)
        && l.normal_res
        && l.count(SMITH) >= 1
        && l.count(STORE) >= 1
        && l.count(MARKET) >= 1
        && l.count(BA17) >= 1
        && l.count(HOUSE) == 0
    {
        out.push((HOUSE, 1));
    }

    // Строка 3: первые шахты (`EAI:2712-2716`). Украина сюда не ходит — у неё
    // своя строка 5.
    if l.on_food > 20 && centers >= 2 && l.cid != CID_UKR && l.build_mines {
        out.push((MINEGOLD, 2));
        out.push((MINEIRON, 1));
    }

    // Строка 4 (`EAI:2717-2738`). ЧЕТЫРЕ `not` (`EAI:2719`, `2728`, `2730`,
    // `2735`), и все перед ЧИСЛОМ (`res[gold]`, `res[iron]`, `res[coal]`,
    // снова `res[iron]`), то есть тождественны (спека §3.6): МАЛО золота —
    // просят БОЛЬШЕ шахт, это и есть смысл ветки.
    if l.count(BA17) >= 1 && l.build_mines {
        if l.gold < 400 && nation_is_europe(l.cid) {
            out.push((MINEGOLD, 2));
        } else {
            // И богатая ветка (`EAI:2727`), и не-Европа (`EAI:2725`) просят 1.
            out.push((MINEGOLD, 1));
        }
        if l.iron < 300 {
            out.push((MINEIRON, 1));
        }
        if l.coal < 300 {
            if l.count(MINEIRON) >= 1 {
                out.push((MINECOAL, 1));
            } else if l.iron < 1000 {
                // Угольная шахта без железной не строится: пока нет железной,
                // просят ещё железную (`EAI:2735-2736`).
                out.push((MINEIRON, 1));
            }
        }
    }

    // Строка 5: Украина (`EAI:2740-2745`).
    if l.cid == CID_UKR && l.on_wood + l.on_food + l.on_stone > 45 && l.build_mines {
        out.push((MINEGOLD, 1));
        out.push((MINEIRON, 1));
        out.push((MINECOAL, 1));
    }

    // Строка 6: кузница (`EAI:2747`).
    out.push((SMITH, 1));

    // Строка 7: казармы XVII (`EAI:2748-2759`). У оригинала двойку дают ДВЕ
    // разные ветки — «две ратуши» (`EAI:2752`) и «на ратушу не хватает»
    // (`EAI:2755-2756`, настоящее отрицание булева `_unit_CanApplyCountCostByID`,
    // а не тождественный `not` спеки §3.6); здесь они слиты, потому что
    // результат один.
    out.push((
        BA17,
        if centers >= 3 {
            3
        } else if centers >= 2 || !l.can_afford_center {
            2
        } else {
            1
        },
    ));

    // Строка 8 (`EAI:2761-2762`).
    if centers >= 2 {
        out.push((CENTER, 5));
    }

    // Строка 9 (`EAI:2764-2794`).
    if build_barracks17(l.cid) && centers >= 2 {
        if l.water && l.count(PORT) == 0 {
            out.push((BA17, 3));
        } else if l.cid == CID_RUS && l.millions {
            // `EAI:2770-2772`: условие записано «Россия НЕ на миллионах ИЛИ
            // не Россия → 8», значит шестёрка достаётся ровно России на
            // миллионах.
            out.push((BA17, 6));
        } else {
            out.push((BA17, 8));
        }
        if matches!(l.cid, CID_UKR | CID_TUR | CID_ALG) && l.count(BA17) >= 2 {
            out.push((STABLE, 5));
        }
    }
    // `EAI:2778-2779`
    if matches!(l.cid, CID_UKR | CID_ALG | CID_TUR) && centers >= 2 {
        out.push((CENTER, 5));
    }
    // `EAI:2781-2794`
    if l.cid == CID_SCO {
        if l.count(BA18) >= 3 && !l.millions {
            out.push((CENTER, 6));
        }
        if l.count(BA18) >= 2 {
            out.push((BA17, 3));
        }
    } else if l.count(BA18) >= 5 {
        out.push((BA17, 3));
        if !l.millions {
            out.push((CENTER, 6));
        }
    }

    // Строка 10: академия (`EAI:2796-2800`). Две ветки оригинала отличаются
    // только порогом казарм: 2 всем, 3 Украине и России.
    let ba17 = l.count(BA17);
    let need_ba17 = if l.cid == CID_UKR || l.cid == CID_RUS {
        3
    } else {
        2
    };
    if ba17 >= need_ba17 && centers >= 2 {
        out.push((ACADEMI, 1));
    }

    // Строка 11 (`EAI:2802-2828`).
    let unlocked = ba17 >= 2 && centers >= 2 && l.count(ACADEMI) > 0;
    if l.water && unlocked {
        // `EAI:2802-2806`
        out.push((STABLE, 1));
        out.push((ARTDEPO, 1));
    }
    if unlocked {
        if !l.water || l.count(PORT) > 0 {
            out.push((DIPCENTER, 1));
        }
        // `EAI:2813`: второй сомножитель — `not objbase.bproduceenabled`,
        // которого в ядре нет вовсе (см. шапку [`crate::access`]), поэтому
        // ветка открывается только УЖЕ СТОЯЩИМ дипцентром.
        if l.count(DIPCENTER) > 0 {
            out.push((STABLE, 1));
            if l.cid != CID_RUS && nation_is_europe(l.cid) {
                out.push((STABLE, 4));
            } else if l.cid == CID_RUS {
                out.push((STABLE, 3));
            }
            out.push((ARTDEPO, 2));
            if !l.water || l.count(PORT) > 0 {
                out.push((TEMPLE, 1));
            }
        }
    }
    // `EAI:2827-2828`
    if matches!(l.cid, CID_UKR | CID_TUR | CID_ALG) && ba17 >= 2 && l.count(STABLE) >= 2 {
        out.push((ARTDEPO, 2));
    }

    // Строка 12: склады (`EAI:2830-2843`). `ordered_storehouse_count`
    // (`EAI:36`) — переменная ОДНОГО захода скрипта, а `_ai_BuildHouses`
    // за заход зовётся по разу на управляемую нацию; у нас нация одна,
    // поэтому гейт `= 0` выполняется всегда. Ветку `not bai` (`EAI:2832`)
    // не переносим: `bai` у бота истина по определению.
    let curnumstore = l.count(STORE);
    let numstore = 25.min((l.on_wood + l.on_stone) / 25);
    if numstore > 0 {
        if curnumstore < numstore {
            out.push((STORE, curnumstore + 1));
        }
    } else {
        out.push((STORE, 1));
    }

    // Строка 13: дома (`EAI:2845-2862`). Цель 400 при правиле «в проектах
    // < 3» (`EAI:1379`) означает «держать до трёх строек домов сразу».
    if l.minutes > 3 && centers > 0 && l.farm_headroom < 20 {
        out.push((HOUSE, 400));
    }

    // Строка 14: шахты «в полную силу» (`EAI:2865-2889`) — ветка `bai`.
    // Человеческая ветка (`EAI:2890-2915`, советник, `resourcemines`) не наша.
    if centers >= 3 && l.build_mines {
        let (g, i, c) = if l.count(STABLE) > 1 {
            (7, 6, 6)
        } else {
            (5, 4, 4)
        };
        out.push((MINEGOLD, g));
        out.push((MINEIRON, i));
        out.push((MINECOAL, c));
    } else if l.count(ACADEMI) > 0 && l.on_wood + l.on_stone > 25 && l.build_mines {
        // `else if` оригинала (`EAI:2882-2883`) висит на ВСЁМ первом условии: три
        // ратуши при закрытом гейте шахт сюда всё равно проваливаются, но и
        // здесь гейт спрашивается второй раз, так что толку от этого нет.
        out.push((MINEGOLD, 3));
        out.push((MINEIRON, 3));
        out.push((MINECOAL, 3));
    }

    // Строка 15 (`EAI:2917-2918`).
    if l.count(ARTDEPO) > 0 {
        out.push((MILL, 2));
    }

    // Строка 16: голод (`EAI:2920-2924`).
    if l.famine {
        out.push((MARKET, 1));
        out.push((STORE, 1));
    }

    // Строка 17 — башни (`EAI:2926-2932`), см. шапку.

    // Строка 18: артдепо по запасу железа (`EAI:2935-2964`). `not <число>` —
    // тождественное чтение (спека §3.6), поэтому каскад растёт с богатством.
    let artdepo = l.count(ARTDEPO);
    if l.cid == CID_UKR {
        if artdepo >= 2 {
            if l.iron > 8_200 {
                out.push((ARTDEPO, 3));
            }
            if l.iron > 10_000 {
                out.push((ARTDEPO, 4));
            }
        }
    } else if l.iron > 200_000 && artdepo >= 7 {
        out.push((ARTDEPO, 8));
    } else if l.iron > 150_000 && artdepo >= 6 {
        out.push((ARTDEPO, 7));
    } else if l.iron > 100_000 && artdepo >= 5 {
        out.push((ARTDEPO, 6));
    } else if l.iron > 50_000 && artdepo >= 4 {
        out.push((ARTDEPO, 5));
    } else if l.iron > 20_000 {
        out.push((ARTDEPO, 4));
    } else if l.iron > 9_000 {
        out.push((ARTDEPO, 3));
    }

    // Строка 19 — порт и корабли (`EAI:2966-3002`), см. шапку.
    out
}

/// `_ai_BuildHouses` (`EAI:2677-3003`): собрать контекст, переключить эру и
/// прогнать [`ladder_wants`] через `_ai_TryUnit`.
fn build_houses(w: &mut World, bot: u8, roles: &RoleTable, st: &Enum, ideas: &mut Vec<Idea>) {
    // Эра переключается по ДОСТРОЕННОЙ мельнице и назад не возвращается
    // (`EAI:2685-2686`).
    if st.count(ai_role::MILL) > 0 {
        w.player_mut(bot).ai.era = ERA_WOOD;
    }
    let opts = w.map_options();
    // `_unit_CanApplyCountCostByID(..., 1)` для ратуши (`EAI:2755`) — с
    // надбавкой бота (+300 еды, +25 золота); у ратуши еда и золото нулевые,
    // поэтому на ней надбавка ничего не меняет (кирпич N-K62).
    let can_afford_center = match roles.building_of(ai_role::CENTER) {
        Some(class) => {
            let cost = crate::construction::building_cost(w, bot, class);
            w.can_apply_cost(bot, &cost)
        }
        // Ратуши у нации нет — `aiunit[cid][center] = -1`, и
        // `_unit_CanApplyCountCostByID` до вызова не доходит: `_ai_TryUnit`
        // выходит по `id = -1` (`EAI:1369`). Ветка недостижима у всех наций
        // ростера, но честнее считать «не по карману».
        None => false,
    };
    let l = Ladder {
        cid: w.player(bot).nation,
        era: w.player(bot).ai().era,
        counts: st.roles,
        on_wood: st.on_wood,
        on_stone: st.on_stone,
        millions: opts.millions(),
        normal_res: opts.resource_start == crate::start::RESOURCE_START_NORMAL,
        water: opts.water_map(),
        can_afford_center,
        minutes: time_from_start(w, bot),
        farm_headroom: crate::population::cap(w, bot) - crate::population::used(w, bot),
        famine: w.player(bot).famine(),
        iron: w.resources(bot)[crate::economy::RES_IRON as usize],
        gold: w.resources(bot)[crate::economy::RES_GOLD as usize],
        coal: w.resources(bot)[crate::economy::RES_COAL as usize],
        on_food: st.on_food,
        build_mines: build_mines_gate(
            opts.millions(),
            time_from_start(w, bot),
            crate::ai_upg::upgrade_done(w, bot, crate::ai_upg::upg::FOOD140),
            st,
        ),
    };
    for (role, count) in ladder_wants(&l) {
        // `_ai_TryUnit` (`EAI:1382-1387`): роли шахт из общего гейта уходят не
        // в очередь идей, а СРАЗУ в `_ai_TryMine` — котлован на залежи ставится
        // в этом же заходе.
        if is_mine_role(role) {
            try_mine(w, bot, roles, st, role, count);
        } else {
            try_building(w, bot, roles, st, ideas, role, count);
        }
    }
}

/// `gc_ai_unit_minegold|mineiron|minecoal` (`EAI:1382-1383`).
fn is_mine_role(role: u8) -> bool {
    role == ai_role::MINEGOLD || role == ai_role::MINEIRON || role == ai_role::MINECOAL
}

/// `_ai_GetResByMineAiRole` — вид ресурса под шахтной ролью.
fn res_of_mine_role(role: u8) -> u8 {
    match role {
        ai_role::MINEIRON => crate::economy::RES_IRON,
        ai_role::MINECOAL => crate::economy::RES_COAL,
        _ => crate::economy::RES_GOLD,
    }
}

/// Общий гейт `_ai_TryUnit`, ветка ЗДАНИЯ (`EAI:1366-1390`): цена по карману,
/// доступ разрешён и «имеющихся + в проектах < count». У дома
/// (`gc_ai_unit_house`) правило другое — «в проектах < 3» (`EAI:1379`), без
/// оглядки на `count` и на уже построенное.
///
/// Возвращает класс здания, если гейт пройден. Дальше оригинал расходится:
/// обычная роль кладёт ИДЕЮ, шахтная зовёт `_ai_TryMine` (`EAI:1382-1387`).
fn building_gate(
    w: &mut World,
    bot: u8,
    roles: &RoleTable,
    st: &Enum,
    role: u8,
    count: i32,
) -> Option<u16> {
    if count == 0 {
        return None;
    }
    let class = roles.building_of(role)?;
    // `_unit_CanApplyCostByID` (`EAI:1377`) — деньги проверяются ЗДЕСЬ, а
    // платятся при закладке котлована. Цена у бота ЗАВЫШЕНА на +300 еды и
    // +25 золота ([`World::can_apply_cost`], unit.script:5704-5710).
    let cost = crate::construction::building_cost(w, bot, class);
    if !w.can_apply_cost(bot, &cost) {
        return None;
    }
    if !crate::access::construct_access(w, bot, class).is_ok() {
        return None;
    }
    let in_progress = w
        .player(bot)
        .ai()
        .projects
        .iter()
        .filter(|p| p.class == class)
        .count() as i32;
    let allowed = if role == ai_role::HOUSE {
        in_progress < MAX_HOUSE_PROJECTS
    } else {
        st.count(role) + in_progress < count
    };
    allowed.then_some(class)
}

/// `_ai_TryUnit`, ветка ЗДАНИЯ: гейт пройден — в очередь идей (`EAI:1384-1388`).
pub(crate) fn try_building(
    w: &mut World,
    bot: u8,
    roles: &RoleTable,
    st: &Enum,
    ideas: &mut Vec<Idea>,
    role: u8,
    count: i32,
) {
    let Some(class) = building_gate(w, bot, roles, st, role, count) else {
        return;
    };
    ideas.push(Idea {
        class,
        role,
        count: 0,
        building: true,
    });
}

// ---- шахты (`_ai_TryMine`, `EAI:1122-1275`) -------------------------------

/// `_ai_TryMine` (`EAI:1122-1275`), ветка бота, ближняя половина.
///
/// Гейт `_ai_TryUnit` уже пройден ([`building_gate`]), поэтому здесь остаётся
/// само дело: найти ближайшую годную залежь и заложить на ней котлован.
///
/// Что НЕ перенесено и почему:
///
/// * `inProgressMines` (`EAI:1126-1155`) — счётчик армий с приказом
///   `gc_ai_armyorder_buildmine`. Экспедиций у нас нет (ниже), значит счётчик
///   всегда 0, а внутренняя проверка `EAI:1157` тождественна уже пройденному
///   гейту и не дублируется;
/// * **экспедиция за дальней залежью** (`dist > 30`, `EAI:1166-1205`): сбор 5
///   крестьян спиралью в радиусе 50 плюс до 2 свободных воинов,
///   `_ai_CreateMineSettlers` и ведение армии `_ai_ProgressMineBuilders`
///   (`WAI:3143-3348`). Это половина ВОЕННОГО среза — армия, приказ, роспуск,
///   — и в кирпич экономики она не влезает. Цена расхождения: залежь дальше 30
///   тайлов от центра бот не осваивает вовсе, тогда как оригинал за ней идёт.
///   Разбор — `docs/design/nk33-ai-mines-fields.md`.
fn try_mine(w: &mut World, bot: u8, roles: &RoleTable, st: &Enum, role: u8, count: i32) {
    let Some(class) = building_gate(w, bot, roles, st, role, count) else {
        return;
    };
    let Some(ore) = closest_ore(w, bot, res_of_mine_role(role)) else {
        return;
    };
    let pos = w.nodes[ore as usize].pos;
    let center = w.player(bot).ai().center;
    let settlers = Fx::from_num(MINE_SETTLERS_DIST);
    if (pos - center).len_sq() > settlers * settlers {
        // Экспедиция — долг, см. шапку функции.
        return;
    }
    // `_ai_GetFreeBuildingIndex` (`EAI:1214`): свободный слот из 12.
    if w.player(bot).ai().projects.len() >= MAX_CONSTRUCTION_SITES {
        return;
    }
    // Оригинал сначала спрашивает `_misc_CanPlaceBuilding(..., 0, 0.26, 0, -1,
    // True)` по временному призраку (`EAI:1222`) и только потом зовёт
    // `_player_ConstructBuildingList`. У нас обе проверки внутри
    // [`crate::construction::construct_at`]: место — тот же `check_site_wall`
    // (у шахты `envRad = 0`, а `mineRad` не спрашивается вовсе,
    // construction.rs:150-179 — ровно параметры этого вызова), деньги — уже
    // пройденный гейт с надбавкой бота. Значит `None` здесь означает именно
    // «место занято».
    match crate::construction::construct_at(w, bot, class, pos, &[], true) {
        Some(site) => {
            // `SetupBuildingProject(..., centerx, centerz, 0)` (`EAI:1226`):
            // точка проекта — ЦЕНТР бота, котлован при этом уже на залежи.
            // `minpeasants = maxpeasants = 5` (`EAI:1231-1235`).
            w.player_mut(bot).ai.projects.push(Project {
                class,
                role,
                near: center,
                site: Some(site),
                min_peasants: MINE_PEASANTS as u8,
                max_peasants: MINE_PEASANTS as u8,
                peasants_called: false,
                called: 0,
                attempts: 0,
                max_try_dist: -1,
            });
        }
        None => push_away_from_ore(w, bot, pos),
    }
}

/// `_ai_GetClosestOrePlaceWithRes` (`AIL:1954-2008`) — ближайшая залежь нужного
/// вида, годная под шахту.
///
/// Порядок проверок оригинала сохранён: свой остров → нет здания ближе
/// `gc_epsilon+0.5` → расстояние от центра `< gc_ai_dist_mines_expansion` →
/// опасность зоны. Залежь, до которой пути по графу зон нет вовсе, оригинал НЕ
/// отбрасывает (`AIL:1991-1998`: проверка опасности висит под `if flag`) —
/// переносим как есть.
///
/// **Расхождение по порядку**: `orelist` оригинала строится ОДИН раз при
/// инициализации и там же сортируется по расстоянию от центра (`AIL:452-462`);
/// у нас список пересобирается каждый заход. Залежи неподвижны и не исчезают,
/// так что отличается только порядок РАВНЫХ расстояний — у нас он доопределён
/// индексом узла ради детерминизма.
///
/// Из «строится один раз» у оригинала растёт отдельная уборка: гибнущая залежь
/// золота/железа/угля вычёркивает себя из `orelist` ВСЕХ игроков разом
/// (`for i:=gc_MaxPlayerCount-1 downto 0 do gPlayer[i].aidata.orelist.Remove`,
/// `env/ondestroy.inc:39-40`, под условием `itype` gold/iron/coal `:37`).
/// Условие вида — ровно наш [`crate::economy::ResourceNode::is_deposit`].
/// Нам вычёркивать неоткуда: пересборка идёт по флагу `alive`, поэтому снятый
/// с карты узел пропадает у всех игроков в тот же тик — кирпич N-K98. Второй
/// предохранитель оригинала того же смысла — `pres<>nil` в самом
/// `_ai_GetClosestOrePlaceWithRes` (`AIL:1963`), у нас это `NodeId` с
/// поколением: слот, ушедший в free-list, по старому id не достаётся.
///
/// **Не перенесено**: фильтр `GetGameObjectVisibleByHandle` при наборе списка
/// (`AIL:228`). Видимость снимается на четыре секунды между смертью объекта
/// ресурса и его сносом (`env/ontagstates.inc:102`, `:104`), то есть отсекает
/// то же самое, что у нас `alive`.
fn closest_ore(w: &mut World, bot: u8, kind: u8) -> Option<u32> {
    let center = w.player(bot).ai().center;
    let my_island = w.topology().island_at(center);
    let mut list: Vec<(Fx, u32)> = Vec::new();
    for (i, n) in w.nodes.iter().enumerate() {
        if n.alive && n.kind == kind && n.is_deposit() {
            list.push(((n.pos - center).len_sq(), i as u32));
        }
    }
    list.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    let expansion = Fx::from_num(MINE_EXPANSION_DIST);
    let busy = Fx::from_num(ORE_BUSY_NUM) / 1000;
    for (d2, i) in list {
        let pos = w.nodes[i as usize].pos;
        if w.topology().island_at(pos) != my_island {
            continue;
        }
        // Здание ближе `gc_epsilon+0.5` — залежь уже занята (`AIL:1971-1981`).
        if w.buildings
            .iter()
            .any(|b| b.alive && (b.pos() - pos).len_sq() < busy * busy)
        {
            continue;
        }
        if d2 >= expansion * expansion {
            continue;
        }
        let zones = (w.zone_at(center), w.zone_at(pos));
        if let (Some(from), Some(to)) = zones {
            if w.zones().zone_path(from, to).is_some() && w.zone_enemy_danger(bot, to) > Fx::ONE {
                continue;
            }
        }
        return Some(i);
    }
    None
}

/// Ветка «место занято» (`EAI:1239-1253`): всем СВОИМ в радиусе 3 тайла даётся
/// `_unit_DoRunAway(unitHnd, posx, posz)` — бот расталкивает собственную толпу
/// и пробует ту же залежь на следующем заходе.
///
/// Шаг отхода — тело `_unit_DoRunAway` (unit.script:7184-7239):
/// `minattackradius > gc_unit_runawaydist` → шаг `3.5`, иначе
/// `Clamp(minattackradius - dist, 0.75, 3.5)`; у крестьянина `minattackradius`
/// нулевой, поэтому шаг всегда нижний — 0.75 тайла. Точка берётся по прямой ОТ
/// залежи и зажимается в карту (`:7223-7236`).
///
/// **Расхождение**: у оригинала это приказ движения с режимом
/// `gc_obj_order_move_mode_runaway`, а в ядре `runaway` — стойка, которую
/// ставит игрок (`world/types.rs`). Мы даём обычный приказ «идти»: толпа с
/// залежи расходится так же, но стойка юнита не меняется. Проверка
/// `_unit_IsRunAway` («не толкать уже отходящего») по той же причине не
/// перенесена.
fn push_away_from_ore(w: &mut World, bot: u8, ore: V2) {
    let r = Fx::from_num(MINE_PUSH_RADIUS);
    let cap = Fx::from_num(RUNAWAY_DIST_NUM) / 100;
    let floor_step = Fx::from_num(RUNAWAY_MIN_NUM) / 100;
    // Оригинал идёт по радиусному списку ОТ КОНЦА к началу (`EAI:1243`); у нас
    // это обход юнитов по убыванию индекса.
    let mut moves: Vec<(UnitId, V2)> = Vec::new();
    for (i, u) in w.units.iter().enumerate().rev() {
        if !u.is_playable() || u.owner != bot {
            continue;
        }
        let away = u.pos - ore;
        let d2 = away.len_sq();
        if d2 > r * r || d2 == Fx::ZERO {
            continue;
        }
        let min_r = w.classes[u.class as usize].min_attack_radius();
        let step = if min_r > cap {
            cap
        } else {
            (min_r - away.len()).clamp(floor_step, cap)
        };
        moves.push((
            UnitId {
                index: i as u32,
                generation: u.generation,
            },
            u.pos + away.norm().scale(step),
        ));
    }
    let quarter = Fx::ONE / 4;
    let mw = Fx::from_num(w.map.width()) - quarter;
    let mh = Fx::from_num(w.map.height()) - quarter;
    for (id, goal) in moves {
        let goal = V2::new(goal.x.clamp(quarter, mw), goal.y.clamp(quarter, mh));
        w.ai_order_move(&[id], goal, false);
    }
}

// ---- апгрейды -------------------------------------------------------------
//
// `_ai_MakeUpgrades` (`EAI:2383-2675`) и его помощники живут в
// [`crate::ai_upg`] (кирпич N-K34).

/// «Стартовый разгон крестьян» (`EAI:3172-3184`).
///
/// `not <числовое>` читается тождественно (спека §3.6): еды МЕНЬШЕ 700 →
/// нужен 1 крестьянин, иначе `ратуш*2` (при нуле ратуш `_ai_TryUnit` с
/// `count = 0` не делает ничего, `EAI:1369`).
fn peasant_boost(w: &mut World, bot: u8, roles: &RoleTable, st: &Enum, ideas: &mut Vec<Idea>) {
    let peasants = st.count(ai_role::PEASANT);
    if peasants >= 25 || time_from_start(w, bot) >= 4 {
        return;
    }
    let food = w.resources(bot)[RES_FOOD as usize];
    let need = if food < 700 {
        1
    } else {
        st.count(ai_role::CENTER) * 2
    };
    if need == 0 {
        return;
    }
    let Some(class) = roles.unit_of(ai_role::PEASANT) else {
        return;
    };
    // `_ai_TryUnit`, ветка ЮНИТА (`EAI:1405-1417`): `_unit_CanApplyCountCostByID`
    // — цена ВСЕЙ партии. Проверку доступа
    // (`_player_CheckAccessControlRequirements`) здесь не дублируем: у нас она
    // висит на КАЖДОМ здании внутри [`crate::production::produce`]
    // (`access::check_produce_at`), а игроко-уровневой версии в ядре нет.
    // Надбавка бота плоская и прибавляется ПОСЛЕ умножения на count
    // (unit.script:5698-5710), поэтому её накладывает [`World::can_apply_cost`]
    // на уже умноженную цену.
    let cost = crate::production::unit_cost(w, bot, class);
    let total: [i64; crate::class::NUM_RESOURCES] =
        std::array::from_fn(|i| cost[i] * i64::from(need));
    if !w.can_apply_cost(bot, &total) {
        return;
    }
    ideas.push(Idea {
        class,
        role: ai_role::PEASANT,
        count: need,
        building: false,
    });
}

/// `_ai_GetTimeFromStart` (`EAI:339-342`) — целые МИНУТЫ от инициализации.
pub(crate) fn time_from_start(w: &World, bot: u8) -> u64 {
    let init = w.player(bot).ai().init_tick;
    w.tick.saturating_sub(init) / TICKS_PER_MINUTE
}

// ---- место под ратушу и склад --------------------------------------------

/// `_ai_FindBestPlaceForStorehouse` (`EAI:440-541`) — центр лучшей ячейки
/// res-grid под ПЕРВУЮ ратушу и под склады бота.
///
/// Оригинал целиком, порядок сравнений сохранён:
///
/// ```text
/// for i := 0 to countx-1, for j := 0 to county-1               EAI:458-459
/// posX/posZ = (i+0.5)*4, (j+0.5)*4        (центр ячейки)       EAI:461-462
/// _misc_IsCorrectIslandPosition(plInd, posX, posZ)             EAI:463
/// rescount = fResCount[wood] + fResCount[stone]  требуется > 1 EAI:468-469
/// workercount = fWorkerCount[wood] + fWorkerCount[stone]       EAI:472
/// вход: workercount > 0 or (rescount > 4 and storecount <= 5)  EAI:473
/// pathdist = centerDist зоны ячейки (иначе gc_MaxInt)          EAI:476-480
/// если rescount > 4 и storecount <= 5:
///     workercount += Max(0, floor(20/(pathdist*4+1) - 10))     EAI:483
/// требуется workercount > 0                                    EAI:485
/// mindst = min по складам путевой дистанции; dst <= 9 → ячейка вон,
///     и НЕДОСТИЖИМЫЙ склад (dst < 0) — тоже ячейка вон
///                                                              EAI:487-506
/// складов нет вовсе → mindst := pathdist                       EAI:509-510
/// требуется mindst > 9                                         EAI:511
/// deltadst = min(mindst - 8, 9)                                EAI:513-515
/// factor = (workercount + rescount/4) * (1 + round(deltadst) div 3)
///                                                              EAI:516
/// берётся МАКСИМУМ factor при factor > 12                      EAI:517-519
/// ```
///
/// Ничьи достаются ПЕРВОЙ ячейке обхода: сравнение строгое
/// (`factor > maxfactor`, `EAI:519`), а обход идёт `i` снаружи, `j` внутри по
/// возрастанию — у нас это порядок ключей `BTreeMap`.
///
/// # Расхождения (разбор — `docs/design/nk22-ai-storehouse.md`,
/// `docs/design/nk27-zone-graph.md` §4)
///
/// 1. **`pathdist`** — это `TTopZone.centerDist[plInd]` зоны ячейки
///    (`EAI:476-480`, `misc.script:5240-5252`), как в оригинале: с кирпича
///    N-K27 граф зон в ядре есть ([`crate::zones`]). Евклидова подмена, стоявшая
///    здесь до него, снята. Прибавка `EAI:483` считается нацело, потому что
///    `pathdist` целый, а `gc_MaxInt·4` не влезает в Q32.32; наблюдаемо это
///    ровно оригинал — прибавка положительна только при `pathdist = 0`.
/// 2. **Путевая дистанция до склада** (`_unit_GetPathDistanceByCoord`,
///    `EAI:495`) — [`World::path_distance`], то есть длина ломаной по центрам
///    зон (расхождение 6 в шапке [`crate::zones`]). Она не короче прямой,
///    поэтому предварительный отсев по `VectorDistance` (`EAI:491-493`)
///    остаётся корректной экономией вызовов, как в оригинале.
/// 3. **`fResCount`/`fWorkerCount`** — движковые счётчики ячейки. Считаются так
///    же, как в [`best_cell_items`]: ресурсы — живые объекты вида в ячейке,
///    работники — свои крестьяне с приказом добычи дерева/камня, чья ТОЧКА
///    приказа лежит в ячейке.
fn find_best_place_for_storehouse(w: &mut World, bot: u8, st: &Enum) -> Option<V2> {
    let center = w.player(bot).ai().center;
    let my_island = w.topology().island_at(center);
    // Счётчики ячейки: (rescount, workercount). Ключ (i, j) — порядок обхода
    // оригинала (`EAI:458-459`), от него зависит разрешение ничьих.
    let mut cells: BTreeMap<(i32, i32), (i32, i32)> = BTreeMap::new();
    for n in &w.nodes {
        if !n.alive || (n.kind != RES_WOOD && n.kind != RES_STONE) {
            continue;
        }
        let Some(cell) = n.grid_cell else { continue };
        cells.entry(cell).or_insert((0, 0)).0 += 1;
    }
    if cells.is_empty() {
        return None;
    }
    for u in &w.units {
        if !u.is_playable() || u.owner != bot {
            continue;
        }
        let Order::Gather { kind, point, .. } = u.order else {
            continue;
        };
        if kind != RES_WOOD && kind != RES_STONE {
            continue;
        }
        if let Some(c) = cells.get_mut(&cell_of(point)) {
            c.1 += 1;
        }
    }
    let store_count = st.stores.len() as i32;
    let min_dist = Fx::from_num(MIN_STOREHOUSE_DIST);
    let mut best: Option<((i32, i32), Fx)> = None;
    for (&(i, j), &(rescount, workers)) in &cells {
        let pos = cell_center(i, j);
        // `_misc_IsCorrectIslandPosition` (`EAI:463`, `misc.script:2429-2443`):
        // тот же остров, что у центра, и — в мирное время — не чужая ячейка
        // скан-сетки.
        if w.topology().island_at(pos) != my_island || !w.peace_cell_ok(bot, pos) {
            continue;
        }
        if rescount <= 1 {
            continue; // `EAI:469`
        }
        // `EAI:473`
        let bonus_branch = rescount > 4 && store_count <= 5;
        if workers <= 0 && !bonus_branch {
            continue;
        }
        // `EAI:476-480`: `pathdist` — `centerDist[plInd]` буфера ЗОНЫ ячейки,
        // а если зоны (буфера) нет — `gc_MaxInt`. Это ЧИСЛО ШАГОВ по графу
        // зон, и оригинал дальше сравнивает его с дистанциями в мировых
        // единицах как есть (`EAI:509-511`) — переносим буквально.
        let pathdist = match w.zone_at(pos) {
            Some(z) => match w.zone_center_dist(bot, z) {
                d if d >= 0 => i64::from(d),
                // Зона есть, но до центра бота хода нет: у оригинала это
                // `tpCount-1 = -1` (`misc.script:5251-5252`).
                _ => -1,
            },
            None => i64::from(MAX_INT),
        };
        let mut workercount = workers;
        if bonus_branch {
            // `EAI:483`: `Max(0, floor(20/(pathdist*4+1) - 10))`. Считается
            // нацело — `floor(a/b - c) = div_floor(a - c*b, b)`, — потому что
            // `pathdist` целый, а `gc_MaxInt·4` уже не влезает в Q32.32.
            let denom = pathdist * 4 + 1;
            let raw = if denom == 0 {
                0
            } else {
                div_floor(
                    i64::from(WORKER_BONUS_NUM) - i64::from(WORKER_BONUS_SUB) * denom,
                    denom,
                )
            };
            workercount += raw.clamp(0, i64::from(i32::MAX)) as i32;
        }
        if workercount <= 0 {
            continue; // `EAI:485`
        }
        // `EAI:487-506`: минимум по складам с досрочным выходом «слишком
        // близко». Порядок обхода ЗНАЧИМ (отсев по прямой, `EAI:491-493`,
        // зависит от уже найденного минимума, а недостижимый склад, до
        // которого дело дошло, снимает ячейку), и он — КОМПОЗИЦИЯ ДВУХ
        // разворотов оригинала, которые гасят друг друга:
        //   * `storelist` набирается в `_ai_EnumUnits` внутри
        //     `for i := GetPlayerGameObjectsCountByHandle(plHnd)-1 downto 0`
        //     (`EAI:1668`, добавления — `EAI:1710`, `EAI:1713`,
        //     `EAI:1873-1874`), то есть `storelist[0]` — объект с НАИБОЛЬШИМ
        //     индексом;
        //   * здесь идёт `for k := storecount-1 downto 0` (`EAI:487`).
        // Итого оригинал осматривает склады ПО ВОЗРАСТАНИЮ индекса объекта.
        // Наш `st.stores` собран по возрастанию (обход `for b in &w.buildings`
        // в [`enumerate`]), поэтому здесь обход ПРЯМОЙ, без `rev`.
        //
        // ДОПУЩЕНИЕ: что `GetGameObjectHandleByIndex` перечисляет объекты
        // игрока в порядке появления (наш порядок `w.buildings`), из скриптов
        // не выводится — движковая функция. Разбор — `nk22-ai-storehouse.md` §7.
        let mut mindst: Option<Fx> = None;
        // `bskip` (`EAI:465`, ставится в `EAI:501`) — «ячейку выбросить
        // целиком». Взводится ДВУМЯ поводами: склад ближе порога и склад
        // недостижимый (разбор ниже).
        let mut bskip = false;
        for s in &st.stores {
            // `EAI:491-493`: пока прямая дистанция не лучше найденного
            // минимума, путь не ищется вовсе — это экономия вызовов, а не
            // правило (путь не короче прямой).
            if let Some(m) = mindst {
                if (pos - *s).len() >= m {
                    continue;
                }
            }
            // `_unit_GetPathDistanceByCoord` (`EAI:495`) — настоящая путевая
            // дистанция. Недостижимый склад выбрасывает ВСЮ ЯЧЕЙКУ ресурсов,
            // а не пропускается — решение владельца 2026-08-26 (кирпич N-K67):
            // движок отдаёт неположительное. Единственная явная проверка
            // результата в скриптах того же мнения:
            // `if TopologyGetPathDistance(...) > 0` (`ai.script:2382`).
            //
            // Разбор: при ЛЮБОМ неположительном ответе движка ячейка
            // ресурсов выбрасывается ЦЕЛИКОМ, а не пропускается один
            // склад. Накопитель стартует с −1 (`EAI:466`), сравнение —
            // `if (mindst<0) or (dst<mindst)` (`EAI:496`), присваивание идёт ДО
            // проверки порога (`EAI:498`), а порог — `gc_ai_MinStoreHouseDist =
            // 9` (`global:482`). Подставив `dst = -1`: вход по `mindst<0`,
            // `mindst := -1`, затем `-1 <= 9` → `bskip := True; break`
            // (`EAI:499-502`), и ветка `if (not bskip)` (`EAI:507`) не
            // исполняется. То есть −1 не «ещё не задано», а «выбросить ячейку»,
            // ровно как ноль.
            //
            // Предварительный отсев по `VectorDistance` (`EAI:491-493`) при
            // этом остаётся выше и работает: недостижимый склад, чья ПРЯМАЯ
            // дальше уже найденного минимума, не осматривается вовсе и ячейку
            // не трогает.
            //
            // Следствие: ветка `if (mindst=-1) then mindst := pathDist`
            // (`EAI:509-510`) достижима ТОЛЬКО при пустом списке складов — как
            // только осмотрен хоть один, `mindst` уже не −1.
            let Some(d) = w.path_distance(pos, *s) else {
                // Сентинел −1 проходит `dst < mindst`, ложится в `mindst`
                // (`EAI:498`) и проваливает порог `dst <= 9` (`EAI:499`).
                bskip = true;
                break;
            };
            if mindst.is_none() || d < mindst.unwrap() {
                mindst = Some(d);
                if d <= min_dist {
                    bskip = true; // `bskip := True` (`EAI:499-503`)
                    break;
                }
            }
        }
        if bskip {
            continue; // ветка `if (not bskip)` (`EAI:507`) — ячейка вон
        }
        // Складов нет ВОВСЕ — берётся `pathdist`, то есть ШАГИ ПО ЗОНАМ до
        // центра бота (`EAI:509-510`). Именно «вовсе»: у оригинала эта ветка
        // недостижима, если осмотрен хоть один склад (см. разбор выше).
        let mindst = mindst.unwrap_or_else(|| Fx::from_num(pathdist));
        if mindst <= min_dist {
            continue; // `EAI:511`
        }
        // `EAI:513-515`
        let mut delta = mindst - Fx::from_num(DST_BASE);
        let cap = Fx::from_num(DST_WEIGHT * 3);
        if delta > cap {
            delta = cap;
        }
        // `EAI:516`
        let steps = 1 + round_half_even(delta) / i64::from(DST_WEIGHT);
        let weight =
            Fx::from_num(workercount) + Fx::from_num(rescount) / Fx::from_num(RESCOUNT_WEIGHT);
        let factor = weight * Fx::from_num(steps);
        if factor <= Fx::from_num(MIN_FACTOR) {
            continue; // `EAI:517`
        }
        // Строгое сравнение (`EAI:519`): ничья остаётся за первой ячейкой.
        let better = match best {
            None => true,
            Some((_, m)) => factor > m,
        };
        if better {
            best = Some(((i, j), factor));
        }
    }
    best.map(|((i, j), _)| cell_center(i, j))
}

/// Центр ячейки res-grid: `(i+0.5)*gc_resgrid_size` (`EAI:461-462`,
/// `EAI:537-538`). Сдвиг на полкарты оригинала нам не нужен — угол карты в
/// нуле (см. [`cell_of`]).
fn cell_center(i: i32, j: i32) -> V2 {
    let half = Fx::from_num(RES_CELL) / 2;
    V2::new(
        Fx::from_num(i * RES_CELL) + half,
        Fx::from_num(j * RES_CELL) + half,
    )
}

/// Деление с округлением ВНИЗ (как `floor(a/b)` Паскаля), в том числе при
/// отрицательных числах: `/` в Rust режет к нулю.
fn div_floor(num: i64, den: i64) -> i64 {
    let q = num / den;
    if num % den != 0 && ((num < 0) != (den < 0)) {
        q - 1
    } else {
        q
    }
}

/// `Round` Паскаля — к БЛИЖАЙШЕМУ целому, ровная половина уходит к ЧЁТНОМУ.
///
/// В `_ai_FindBestPlaceForStorehouse` округление наблюдаемо: следом идёт
/// `div 3` (`EAI:516`), и на `deltadst = 2.5` половина к чётному даёт
/// множитель `1 + 2 div 3 = 1`, а «половина вверх» — `1 + 3 div 3 = 2`, то
/// есть вдвое другой `factor`. Поэтому здесь, в отличие от `dstfactor` в
/// [`best_cell_items`], банковское округление воспроизведено буквально.
fn round_half_even(x: Fx) -> i64 {
    let floor = x.floor();
    let frac = x - floor;
    let n = floor.to_num::<i64>();
    let half = Fx::ONE / 2;
    if frac > half || (frac == half && n % 2 != 0) {
        n + 1
    } else {
        n
    }
}

// ---- идеи ----------------------------------------------------------------

/// `_ai_ProcessIdeas` (`EAI:3268-3355`): список разбирается **от конца к
/// началу**, то есть идеи исполняются в обратном порядке появления.
///
/// Здание занимает свободный слот из 12 (`_ai_GetFreeBuildingIndex`,
/// `AIL:2039-2051`); у нас слоты — [`Vec`] с потолком
/// [`MAX_CONSTRUCTION_SITES`], потому что идентичность слота ни на что не
/// влияет.
///
/// Точка идеи (`EAI:3292-3312`): для ролей `center` и `store` сначала спрашивается
/// [`find_best_place_for_storehouse`] и при успехе точка подменяется на центр
/// найденной ячейки res-grid (`EAI:3300-3305`); «места не нашлось» оставляет
/// центроид крестьян. Отказ от идеи в той же ветке (`EAI:3308-3310`: склад при
/// уже имеющемся складе, ратуша при `centers > 2` и броске `random > 0.1`) —
/// долг, см. `docs/design/nk22-ai-storehouse.md`.
fn process_ideas(w: &mut World, bot: u8, roles: &RoleTable, st: &Enum, ideas: Vec<Idea>) {
    let center = w.player(bot).ai().center;
    for idea in ideas.into_iter().rev() {
        if idea.building {
            if w.player(bot).ai().projects.len() >= MAX_CONSTRUCTION_SITES {
                continue;
            }
            // `EAI:3295-3305`: место склада ищется ТОЛЬКО ратуше и складу.
            let near = if idea.role == ai_role::CENTER || idea.role == ai_role::STORE {
                find_best_place_for_storehouse(w, bot, st).unwrap_or(center)
            } else {
                center
            };
            w.player_mut(bot).ai.projects.push(Project {
                class: idea.class,
                role: idea.role,
                near,
                site: None,
                min_peasants: 0,
                max_peasants: 0,
                peasants_called: false,
                called: 0,
                attempts: 0,
                // `maxTryDist := -1` — планка ещё не задана (`EAI:3385`).
                max_try_dist: -1,
            });
        } else {
            produce_units(w, bot, roles, st, idea);
        }
    }
}

/// `_ai_ProduceUnits` (`EAI:3242-3266`).
///
/// Порядок оригинала важен и воспроизведён буквально:
///
/// ```text
/// _ai_SelectBuildingsWithId(buildlink[cid][airole])      // здания-производители
/// из списка УДАЛЯЕТСЯ каждое, у кого orders[0] — КОНЕЧНЫЙ produce   EAI:3252-3254
/// если список пуст — выход                                          EAI:3255
/// inProduce := _ai_GetUnitCountInProduce(...)  // по ОСТАВШИМСЯ     EAI:3258
/// count := count - inProduce                                        EAI:3259
/// заказ, только если count > 0 и inProduce < список.GetCount        EAI:3260
/// _unit_ProduceUnit(список, ..., count)                             EAI:3262
/// ```
///
/// То есть занятое здание выбывает из счёта ЦЕЛИКОМ: при двух ратушах, одна из
/// которых уже что-то нанимает, в свободную уходит ПОЛНЫЙ заказ, а не заказ
/// минус чужая очередь.
fn produce_units(w: &mut World, bot: u8, _roles: &RoleTable, _st: &Enum, idea: Idea) {
    // `_ai_SelectBuildingsWithId` (`EAI:3246`): здания, умеющие нанимать этот
    // класс. Для общих верфей таблицу задаёт нация здания.
    let mut list: Vec<crate::building::BuildingId> = crate::ai::bot_buildings(w, bot)
        .into_iter()
        .filter(|b| {
            w.building(*b).is_some_and(|bl| {
                w.building_classes[bl.class as usize]
                    .production_for(bl.cid)
                    .iter()
                    .any(|p| p.class == idea.class)
            })
        })
        .collect();
    // Занятые (`orders[0]` — конечный `produce`) выбывают (`EAI:3252-3254`).
    list.retain(|b| {
        w.building(*b).is_some_and(|bl| match bl.orders.first() {
            Some(o) => o.is_infinite(),
            None => true,
        })
    });
    if list.is_empty() {
        return;
    }
    // `_ai_GetUnitCountInProduce` (`EAI:3217-3240`) — по ОСТАВШЕМУСЯ списку и
    // по ВСЕМ слотам приказов, только конечные заказы этого класса.
    let in_produce: i32 = list
        .iter()
        .filter_map(|b| w.building(*b))
        .flat_map(|bl| bl.orders.iter())
        .filter(|o| o.class == idea.class && !o.is_infinite())
        .map(|o| o.amount.max(0))
        .sum();
    let count = idea.count - in_produce;
    if count > 0 && in_produce < list.len() as i32 {
        crate::production::produce(w, &list, idea.class, count);
    }
}

// ---- стройплощадки -------------------------------------------------------

/// `_ai_ProcessConstruction` (`EAI:3553-3585`) по всем занятым слотам.
fn process_construction(w: &mut World, bot: u8, st: &mut Enum) {
    let mut i = 0usize;
    while i < w.player(bot).ai().projects.len() {
        // `_ai_RemoveProjectIfInvalid` (`EAI:3535-3551`): котлован исчез —
        // слот освобождается.
        let site = w.player(bot).ai().projects[i].site;
        if let Some(id) = site {
            if w.building(id).is_none() {
                w.player_mut(bot).ai.projects.remove(i);
                continue;
            }
        } else if get_construction_site(w, bot, i, st.free.len()) {
            // `ResetBuildingProject` при `trgHnd = 0` (`EAI:3459-3462`).
            w.player_mut(bot).ai.projects.remove(i);
            continue;
        }
        let Some(site) = w.player(bot).ai().projects[i].site else {
            i += 1;
            continue;
        };
        let p = &w.player(bot).ai().projects[i];
        if (!p.peasants_called || p.called < p.max_peasants) && !st.peasants.is_empty() {
            call_peasants(w, bot, i, site, &mut st.free);
        }
        if w.player(bot).ai().projects[i].peasants_called && control_construction(w, bot, i, site) {
            w.player_mut(bot).ai.projects.remove(i);
            continue;
        }
        i += 1;
    }
}

/// `_ai_GetConstructionSite` (`EAI:3357-3479`): до 11 попыток со случайным
/// сдвигом в квадрате со стороной `2*maxRad`, `maxRad = attemptstostand +
/// numTries`; в конце захода `attemptstostand += 10` с потолком в ширину карты.
///
/// Из проверок оригинала перенесены: границы карты (`EAI:3403`), СУЩЕСТВОВАНИЕ
/// ЗОНЫ и её `centerDist` против `maxTryDist` (`EAI:3400-3413`), остров
/// (`_misc_IsCorrectIslandPosition`, `EAI:3415`), `_misc_CanPlaceBuilding`
/// (`EAI:3434`) — у нас [`World::check_site_wall`] — и `<1` по опасности зоны
/// (`_player_GetTopologyZoneDanger`, там же). Не перенесена только проверка
/// «точка выхода не на территории врага» (`EAI:3429`).
///
/// `maxTryDist` (`TAIBuildingProject.maxTryDist`, [`Project::max_try_dist`]) —
/// храповик удалённости: первая попытка с существующей зоной только ЗАДАЁТ его
/// (`EAI:3410-3411`) и место не занимает, дальше годится точка не дальше
/// `maxTryDist + ceil(2 + maxRad/30)` шагов графа от центра, и принятая точка
/// поднимает планку (`EAI:3417-3418`). Так бот расползается от центра
/// постепенно, а не прыгает через полкарты.
///
/// Возвращает `true`, если проект надо СБРОСИТЬ: место годное, а котлован не
/// встал (`trgHnd = 0` — денег не хватило) — `ResetBuildingProject` и `break`
/// (`EAI:3459-3463`), то есть слот освобождается, а не залипает (спека §8).
fn get_construction_site(w: &mut World, bot: u8, index: usize, free_peasants: usize) -> bool {
    let (class, near, attempts) = {
        let p = &w.player(bot).ai().projects[index];
        (p.class, p.near, p.attempts)
    };
    let center = w.player(bot).ai().center;
    let my_island = w.topology().island_at(center);
    let mut reset = false;
    let map_width = w.map.width() as i32;
    for tries in 0..=10 {
        let max_rad = attempts + tries;
        let pos = random_site(w, near, max_rad);
        if !in_map(w, pos) {
            continue;
        }
        // `EAI:3400-3404`: точка без зоны (`pBuffer = nil`) не рассматривается
        // вовсе — ни в границах, ни на острове её уже не спрашивают.
        let Some(zone) = w.zone_at(pos) else {
            continue;
        };
        // `EAI:3406-3413`: храповик `maxTryDist`. Первая годная точка только
        // задаёт планку и попытку не тратит (у оригинала ветка `else`).
        let dist = w.zone_center_dist(bot, zone);
        let max_dist = w.player(bot).ai().projects[index].max_try_dist;
        if max_dist < 0 {
            w.player_mut(bot).ai.projects[index].max_try_dist = dist;
            continue;
        }
        // `delta = MathCeil(2 + maxRad/30)` (`EAI:3408`) — целочисленный
        // потолок: `2 + ceil(maxRad/30)`, потому что 2 уже целое.
        let delta = 2 + (max_rad + 29) / 30;
        if attempts < map_width && dist > max_dist + delta {
            continue;
        }
        if w.topology().island_at(pos) != my_island {
            continue;
        }
        // Планка поднимается ДО постановки (`EAI:3417-3418`) — у оригинала это
        // происходит сразу после проверки острова, ещё до `canplace`.
        if max_dist < dist {
            w.player_mut(bot).ai.projects[index].max_try_dist = dist;
        }
        // `_player_GetTopologyZoneDanger(plhnd, zone) < 1` (`EAI:3434`):
        // под носом у врага бот не строит.
        if w.zone_enemy_danger(bot, zone) >= Fx::ONE {
            continue;
        }
        // `canplace` оригинала — ТОЛЬКО про место (`EAI:3434`), денег он не
        // спрашивает: их проверяет `_player_ConstructBuildingList` уже внутри.
        if w.check_site_wall(bot, class, pos, &[], &[]).is_err() {
            continue;
        }
        // Место годное: дальше цикл в любом случае кончается (`break`,
        // `EAI:3465`) — либо котлован встал, либо проект сбрасывается.
        match crate::construction::construct_at(w, bot, class, pos, &[], true) {
            Some(site) => {
                let bc = &w.building_classes[class as usize];
                let (min_p, max_p) = builder_quota(
                    bc.usage,
                    bc.builder_points.len(),
                    bc.buildtime,
                    free_peasants,
                );
                let p = &mut w.player_mut(bot).ai.projects[index];
                p.site = Some(site);
                p.min_peasants = min_p;
                p.max_peasants = max_p;
            }
            None => reset = true,
        }
        break;
    }
    if reset {
        return true;
    }
    let width = w.map.width() as i32;
    let p = &mut w.player_mut(bot).ai.projects[index];
    p.attempts = width.min(p.attempts + 10);
    false
}

/// Случайная точка попытки (`EAI:3392-3396`): два броска ГПСЧ подряд,
/// `floor(shift + near) + 0.25` по каждой оси.
fn random_site(w: &mut World, near: V2, max_rad: i32) -> V2 {
    let r = Fx::from_num(max_rad);
    let sx = -r + crate::projectile::random_unit(w) * r * 2;
    let sz = -r + crate::projectile::random_unit(w) * r * 2;
    let quarter = Fx::ONE / 4;
    V2::new(
        (sx + near.x).floor() + quarter,
        (sz + near.y).floor() + quarter,
    )
}

/// Границы карты (`EAI:3403`; у нас угол карты в нуле, у оригинала центр).
fn in_map(w: &World, pos: V2) -> bool {
    pos.x > Fx::ZERO
        && pos.y > Fx::ZERO
        && pos.x < Fx::from_num(w.map.width())
        && pos.y < Fx::from_num(w.map.height())
}

/// `minpeasants`/`maxpeasants` стройки (`EAI:3444-3457`).
fn builder_quota(
    usage: i64,
    builder_points: usize,
    buildtime: u32,
    free_peasants: usize,
) -> (u8, u8) {
    if usage == USAGE_FARM {
        return (2, 3);
    }
    let bcount = builder_points.min(u8::MAX as usize) as u32;
    let min = bcount / 2;
    let max = if buildtime < 1000 && free_peasants < 5 {
        bcount * 2 / 3
    } else {
        bcount
    };
    (min as u8, max as u8)
}

/// `_ai_CallPeasantsToBuildProject` (`EAI:3481-3517`), срез: зовём только
/// СВОБОДНЫХ крестьян. Подтягивание уже работающих спиралью по scan-grid
/// (`AIL:1879-1950`) — долг.
fn call_peasants(w: &mut World, bot: u8, index: usize, site: BuildingId, free: &mut Vec<UnitId>) {
    let (max_p, called) = {
        let p = &w.player(bot).ai().projects[index];
        (i32::from(p.max_peasants), i32::from(p.called))
    };
    let req = max_p - called;
    if req <= 0 || free.is_empty() {
        return;
    }
    let take = (req as usize).min(free.len());
    let list: Vec<UnitId> = free.drain(..take).collect();
    if list.is_empty() {
        return;
    }
    {
        let p = &mut w.player_mut(bot).ai.projects[index];
        p.called = p.called.saturating_add(list.len() as u8);
        p.peasants_called = true;
    }
    crate::construction::order_units_to_build(w, site, &list, true);
}

/// `_ai_ControlConstruction` (`EAI:3519-3533`): достроено — слот свободен
/// (возвращаем `true`); строителей меньше `maxpeasants` — зовём ещё на
/// следующем заходе.
fn control_construction(w: &mut World, bot: u8, index: usize, site: BuildingId) -> bool {
    let Some(b) = w.building(site) else {
        return true;
    };
    if b.built {
        return true;
    }
    let builders = w
        .units
        .iter()
        .filter(|u| u.alive && matches!(u.order, Order::Build { target, .. } if target == site))
        .count() as u32;
    let p = &mut w.player_mut(bot).ai.projects[index];
    if builders < u32::from(p.max_peasants) {
        p.peasants_called = false;
        p.called = builders.min(u32::from(u8::MAX)) as u8;
    }
    false
}

// ---- раскладка крестьян --------------------------------------------------

/// `_ai_GainResourcesByPeasants` (`EAI:968-991`).
///
/// Порядок дословный: сначала еда (`EAI:975-976`), потом — если свободные
/// ещё остались — пропорции дерева и камня (`EAI:977-986`), потом хвост
/// «ровно 2 на дерево» (`EAI:987-988`).
///
/// Ключ пропорций (`EAI:981-982`): цель считается от ОБЩЕГО числа рук,
/// которые можно поставить на пару «дерево+камень» СЕЙЧАС, — это уже
/// работающие плюс все оставшиеся свободные:
///
/// ```text
/// newWood  = (onWood + onStone + free) * resbalance[wood][0]  div 100
/// newStone = (onWood + onStone + free) * resbalance[stone][0] div 100
/// ```
///
/// Оба числа считаются ДО первой отправки, поэтому вторая ветка видит `free`
/// прежней длины и цель по камню не съезжает от того, сколько ушло на дерево.
/// `onWood`/`onStone` — параметры процедуры и по ходу НЕ обновляются
/// (в отличие от `onFood`, который передан по ссылке, `EAI:976`).
///
/// Потолок 10 за ветку (`EAI:984`, `EAI:986`) и 2 в хвосте (`EAI:988`) —
/// оригинальные `Min`; при нулевой таблице (до эры дерева) работает только
/// хвост, как было до кирпича N-K36.
fn gain_resources_by_peasants(w: &mut World, bot: u8, st: Enum, balance: ResBalance) {
    let mut free = st.free;
    let mut on_food = i64::from(st.on_food);
    // `requiredFood := resbalance[food][0] + (farmused div 350)*5`
    // (`EAI:971-974`).
    let required = balance.food + (crate::population::used(w, bot) / 350) * 5;
    if on_food < required || w.player(bot).famine() {
        // Аргумент `count` оригинала — именно НЕДОСТАЧА, а не цель
        // (`EAI:976`); при голоде она бывает и отрицательной.
        let deficit = required - on_food;
        send_free_peasants_to_gain_food(w, bot, &st.mills, deficit, &mut free, &mut on_food);
    }
    // `EAI:977`
    if free.is_empty() {
        return;
    }
    let on_wood = i64::from(st.on_wood);
    let on_stone = i64::from(st.on_stone);
    // `EAI:981-982`: целое деление, все слагаемые неотрицательны.
    let hands = on_wood + on_stone + free.len() as i64;
    let new_wood = hands * balance.wood / 100;
    let new_stone = hands * balance.stone / 100;
    // `EAI:983-984`. `clamp(0, 10)`, а не `min(10)`: отрицательная заявка у
    // оригинала безвредна (`_misc_CopyIntListRange` с `count < 0` не копирует
    // ничего, `misc.script:1921`), а у нас `as usize` от минуса дал бы
    // «взять всех» — гейт выше её и так не пускает, но пусть не пускает
    // дважды.
    if new_wood > on_wood {
        let take = free.len().min((new_wood - on_wood).clamp(0, 10) as usize);
        let list: Vec<UnitId> = free.drain(..take).collect();
        send_free_peasants_to_gain_res(w, bot, &list, RES_WOOD);
    }
    // `EAI:985-986`
    if new_stone > on_stone {
        let take = free.len().min((new_stone - on_stone).clamp(0, 10) as usize);
        let list: Vec<UnitId> = free.drain(..take).collect();
        send_free_peasants_to_gain_res(w, bot, &list, RES_STONE);
    }
    // `EAI:987-988`: остался хвост — двое на дерево.
    if !free.is_empty() {
        let take = free.len().min(2);
        let list: Vec<UnitId> = free.drain(..take).collect();
        send_free_peasants_to_gain_res(w, bot, &list, RES_WOOD);
    }
}

/// Строки `resbalance[food|wood|stone][0]` таблицы
/// `_ai_ResourcesDistributionScript` (`EAI:1951-2083`).
///
/// Вся процедура висит под `developmentera = era_wood` (`EAI:1953`): до
/// достроенной мельницы таблица остаётся нулевой, и бот не назначает ни еды,
/// ни пропорций — работает только хвост «двое на дерево».
///
/// Порядок присваиваний ЗНАЧИМ и сохранён: базовая пара по нации
/// (`EAI:1960-1983`), поправка Руси (`EAI:1984-1988`), строка еды
/// (`EAI:2000-2031`), ветка «три ратуши» (`EAI:2044-2049`), ветка «больше
/// трёх ратуш» (`EAI:2064-2067`) и «Миллионы» последней строкой
/// (`EAI:2076-2081`) — каждая следующая перекрывает предыдущую.
///
/// Уровни шахт (`resbalance[gold|iron|coal][0..2]`, `EAI:1956-1958` и далее)
/// в срез не входят: их единственный читатель `_ai_ProgressMinesUpgrades`
/// (`EAI:1035-1060`) не перенесён.
///
/// `modifier` (`EAI:1993-1998`): единица, если пикинёров произведено больше 20
/// и уровни их атаки и защиты ≥ 3, иначе `1.3`. Ни счётчика произведённых, ни
/// уровней апгрейдов юнита в ядре нет, поэтому берётся ветка «не прокачан» —
/// `1.3`. Это ЗАВЫШАЕТ цель по еде примерно на треть у бота, который в
/// оригинале уже прокачал пикинёра; расхождение записано в
/// `docs/design/nk33-ai-mines-fields.md`.
fn resbalance(w: &World, bot: u8, st: &Enum) -> ResBalance {
    if w.player(bot).ai().era != ERA_WOOD {
        return ResBalance::ZERO;
    }
    let cid = w.player(bot).nation;
    let millions = w.map_options().millions();
    let peasants = st.count(ai_role::PEASANT);
    // ---- пропорции дерева и камня (`EAI:1960-1988`) ----------------------
    // Это ПРОЦЕНТЫ пары «дерево+камень», в сумме всегда 100.
    let (mut wood, mut stone) =
        if cid != CID_UKR && cid != CID_RUS && cid != CID_ALG && cid != CID_TUR {
            (60, 40) // `EAI:1962-1963`
        } else if cid == CID_UKR {
            (80, 20) // `EAI:1969-1970`
        } else if (cid == CID_ALG || cid == CID_TUR)
            && w.map_options().resource_start == crate::start::RESOURCE_START_NORMAL
        {
            (50, 50) // `EAI:1975-1976`
        } else {
            // Русь, а также Турция и Алжир на «Тысячах» и «Миллионах».
            (75, 25) // `EAI:1980-1981`
        };
    // `EAI:1984-1988`: у Руси с четырьмя казармами XVII (кроме «миллионов»)
    // перекос в дерево снимается.
    if cid == CID_RUS && st.count(ai_role::BA17) >= 4 && !millions {
        wood = 60;
        stone = 40;
    }
    // `EAI:2000-2031`: у Руси и Польши своя колонка.
    let table: [(i32, i64); 5] = if cid != CID_RUS && cid != CID_POL {
        [(30, 12), (45, 21), (85, 27), (120, 36), (i32::MAX, 45)]
    } else {
        [(30, 16), (45, 24), (85, 31), (120, 40), (i32::MAX, 49)]
    };
    let base = table
        .iter()
        .find(|(limit, _)| peasants < *limit)
        .map_or(0, |(_, v)| *v);
    // `modifier` (`EAI:1993-1998`): у ЧЕЛОВЕКА единица всегда (`not bai` —
    // вторая половина условия), у бота 1.3 (разбор — в шапке функции).
    let mut food = if w.player(bot).is_bot() {
        round_tenths_half_even(base * 13)
    } else {
        base
    };
    // `EAI:2044-2049`: три ратуши, две казармы17 и не «миллионы». Гейт
    // `peacount > 150` (`EAI:2046`) стои́т ТОЛЬКО над строкой еды —
    // пропорции 50/50 (`EAI:2048-2049`) ставятся и без него.
    if st.count(ai_role::CENTER) >= 3 && st.count(ai_role::BA17) >= 2 && !millions {
        if peasants > 150 {
            food = 65;
        }
        wood = 50;
        stone = 50;
    }
    // `EAI:2064-2067`.
    if st.count(ai_role::CENTER) > 3 && peasants > 250 {
        food = 85;
    }
    // `EAI:2076-2081` — «миллионы» переписывают всё последней строкой.
    if millions {
        food = 60;
        wood = 15;
        stone = 25;
    }
    ResBalance { food, wood, stone }
}

/// Строка таблицы `resbalance` для видов, которые читает раскладка крестьян:
/// `resbalance[food|wood|stone][0]` (`_ai_SetResouceBalance`, `EAI:590-595`).
///
/// Слоты `[1]` и `[2]` (уровни шахт) сюда не входят: их единственный читатель
/// `_ai_ProgressMinesUpgrades` (`EAI:1035-1060`) не перенесён. Для дерева и
/// камня оригинал кладёт туда `-1` (`EAI:1962-1963` и далее) — их не читает
/// никто.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ResBalance {
    /// `resbalance[food][0]` — сколько крестьян держать на еде.
    food: i64,
    /// `resbalance[wood][0]` — ПРОЦЕНТ пары «дерево+камень», а не число.
    wood: i64,
    /// `resbalance[stone][0]` — процент той же пары.
    stone: i64,
}

impl ResBalance {
    /// Таблица до эры дерева (`EAI:1953`) — нулевая: `TAiData.resbalance`
    /// обнуляется вместе со всей структурой (`classes.script:2664-2666`).
    const ZERO: Self = Self {
        food: 0,
        wood: 0,
        stone: 0,
    };
}

/// `round(base*1.3)` из `_ai_ResourcesDistributionScript`, посчитанный в целых:
/// на входе `base*13`, на выходе деление на 10 с паскалевским округлением
/// (половина — к чётному).
///
/// **Неоднозначность оригинала**, о которой честно: `1.3` в двоичном float
/// точно не представима, и знак ошибки зависит от разрядности. Ровно одна
/// клетка таблицы попадает на половину — `45*1.3 = 58.5`: в рациональной
/// арифметике Паскаль округлил бы её к чётному (58), в `double` произведение
/// оказывается чуть БОЛЬШЕ 58.5 и `Round` даёт 59, в `single` — чуть меньше и
/// снова 58. Берём рациональное чтение (58); разница в одного крестьянина на
/// еде у бота со 120+ крестьянами.
fn round_tenths_half_even(n: i64) -> i64 {
    let (q, r) = (n / 10, n % 10);
    if r > 5 || (r == 5 && q % 2 != 0) {
        q + 1
    } else {
        q
    }
}

/// `_ai_SendFreePeasantsToGainFood` (`EAI:707-804`).
///
/// Еда бота — это поле у мельницы: вокруг неё в радиусе 30 собирается
/// окружение ТОЛЬКО вида «еда» (`bincludefood = true`, остальные флаги ложны,
/// `EAI:731`), отбрасывается всё неподнявшееся (`TRes.brised`, то есть
/// несозревшие клетки), и СЛУЧАЙНАЯ цель из остатка получает всех посланных
/// (`EAI:742`).
fn send_free_peasants_to_gain_food(
    w: &mut World,
    bot: u8,
    mills: &[V2],
    count: i64,
    free: &mut Vec<UnitId>,
    on_food: &mut i64,
) {
    let Some(mill) = mills.first().copied() else {
        return;
    };
    // Цикл `EAI:717-725` каждую итерацию берёт `milllist.Get(0)` — то есть
    // ВСЕГДА первую мельницу, а не i-ю. Унаследованная странность: если первая
    // мельница на чужом острове, до остальных дело не доходит.
    let center = w.player(bot).ai().center;
    let my_island = w.topology().island_at(center);
    if w.topology().island_at(mill) != my_island {
        return;
    }
    let Some(target) = pick_raised_food_near(w, mill) else {
        return;
    };
    let take = count.clamp(0, free.len() as i64) as usize;
    let list: Vec<UnitId> = free.drain(..take).collect();
    if !list.is_empty() {
        w.order_gather(&list, target, true);
    }
    *on_food += list.len() as i64;
    // Голод: доотнять работающих не на еде в радиусе 25 от центра, БЕЗ остатка
    // (`EAI:747-773`).
    if w.player(bot).famine() {
        let taken = reassign_to_food(w, bot, target, *on_food, 0);
        *on_food += taken as i64;
    }
    // «Критическая» ветка (`EAI:775-802`): сравнивается обновлённый `onFood`
    // с НЕДОСТАЧЕЙ `count`, а не с целью — так в оригинале. Здесь на дереве и
    // камне всегда остаются 4 крестьянина. Гейт `and (bai)` (`EAI:775`) —
    // ветка БОТОВАЯ: у человека даже при советнике она не работает, поэтому
    // ниже голода мы его крестьян с дерева и камня не снимаем.
    if *on_food < count && w.player(bot).is_bot() {
        reassign_to_food(w, bot, target, *on_food, FOOD_KEEP_ON_WOOD_STONE);
    }
}

// ---- апгрейды башен (`_ai_ProgressTowersUpgrades`, `EAI:3636-3686`) ------

/// Потолок уровня башни по сложности (`EAI:3652-3659`).
///
/// `maxlevel := 6` объявлен ДО `case` (`EAI:3652`), поэтому сложность вне
/// 0..4 оставляет шестёрку. У бота такой не бывает — заход экономики
/// исполняется только у него, — но переносим как есть.
fn tower_max_level(difficulty: i8) -> i32 {
    match difficulty {
        0 => 2, // `gc_player_difficulty_easy` (`G:782`)
        1 => 3, // `gc_player_difficulty_normal` (`G:783`)
        2 => 4, // `gc_player_difficulty_hard` (`G:784`)
        3 => 5, // `gc_player_difficulty_veryhard` (`G:785`)
        4 => 5, // `gc_player_difficulty_impossible` (`G:786`)
        _ => 6,
    }
}

/// sid апгрейда башни уровня `level` (`_ai_GetTowerUpgradeName`,
/// `ai.script:177-182`).
///
/// Имя нации здесь ВСЕГДА общее (`_ai_GetCommonNationName(cid, …, true)`,
/// `ai.script:180`) — в отличие от `_ai_GetUpgradeSID`, где общее имя берётся
/// ровно для `mil.1` и `mil.2` (кирпич N-K34). Поэтому у башен `eurtow.N`,
/// `rustow.N`, `turtow.N` — три ветки на все нации.
///
/// ЧЕТВЁРТАЯ ветка оригинала опущена сознательно: `_ai_GetCommonNationName`
/// (`ai.script:156-162`) отдаёт `'mis'` у нации `mis` (`ai.script:160`), а наш
/// [`data::nation::common_name`] (`nation.rs:355-361`) моделирует
/// `country.script:2646-2652`, где веток три. Выстрелить это не может:
/// `mistow.*` не существует ни в игре, ни у нас — у `cid = 12`
/// ([`data::nation::COUNTRY_IND_MIS`]) в таблице апгрейдов НЕТ НИ ОДНОЙ
/// строки, значит обе стороны на этой ветке не делают ничего. Вопрос закрыт,
/// а не забыт.
fn tower_upgrade_sid(cid: u8, level: i32) -> String {
    format!("{}tow.{level}", data::nation::common_name(cid))
}

/// `_ai_ProgressTowersUpgrades` (`EAI:3636-3686`) — шаг 11 захода
/// (`EAI:3893-3894`).
///
/// Каждой своей башне бот заказывает СЛЕДУЮЩИЙ индивидуальный уровень, пока
/// не упрётся в потолок сложности. Уровни башни — не апгрейд игрока, а
/// апгрейд ОБЪЕКТА (`bindividual`), поэтому очередь у каждой башни своя, а
/// цена списывается сразу при заказе.
///
/// ```text
/// гейт bprogressUpgrades                                    EAI:3638
/// башня не занята апгрейдом (orders[0] <> performupgrade)   EAI:3649
/// maxlevel по сложности: 2/3/4/5/5, иначе 6                 EAI:3652-3659
/// нет апгрейда нации stone200 -> потолок 2                  EAI:3660-3661
/// upglevel < maxlevel -> reqlevel = upglevel+1              EAI:3662-3664
/// sid = <общее имя нации> + 'tow.' + reqlevel               ai.script:177-182
/// доступ и деньги -> _unit_MakeUpgrade                      EAI:3673-3677
/// ```
///
/// # Расхождения
///
/// 1. **`aidata.bprogressUpgrades`** (`EAI:3638`) — поля нет: у оригинала он
///    взводится в `True` при создании `TAiData` (`classes.script:2692`) и
///    снимается только сценарной командой (`miscext2.script:2906-2917`).
///    Сценариев в ядре нет, значит гейт тождественно истинен.
/// 2. **`uniqupg[cid].levelid[reqlevel]`** (`EAI:3667-3671`) — у нас нет
///    предсобранной лестницы: sid строится той же формулой
///    (`ai.script:177-182`) и ищется в общей таблице
///    [`crate::upgrade::def_index`]. Совпадение проверяется тем же способом,
///    что у оригинала — `_country_GetUpgradeIndexByUpgradeID` (`ai.script:201`).
///    В данных уровней ПЯТЬ (`eurtow.1..5`, `crates/data/src/upgrades.txt`),
///    шестой не существует и не запрашивается: потолок сложности ≤ 5, а
///    `reqlevel = upglevel+1 <= 5`.
/// 3. **`level` записи против `reqlevel`**: у `xxxtow.N` поле `level = N+1`,
///    и [`crate::upgrade::make`] проверяет ровно правило панели
///    `level = upglevel + 2` (`unit.script:10269`). Обе дороги дают один и тот
///    же апгрейд — это не два правила, а одно.
/// 4. **Нация берётся от ИГРОКА**, а у оригинала — от ОБЪЕКТА
///    (`TObj(pobj).cid`, `EAI:3660` и `EAI:3665`). Поля нации у здания в ядре
///    нет вовсе (`BuildingClass::cid` — это ключ таблицы «у кого числа иные»,
///    а не нация экземпляра). Разойтись может только ЗАХВАЧЕННАЯ башня чужой
///    нации: у нас ей достанется sid своей нации, `building_accepts` увидит
///    другой `place` (`eurtow` против `rustow`) и апгрейда не даст. То есть
///    захваченная башня просто не качается.
fn progress_towers_upgrades(w: &mut World, bot: u8, towers: &[BuildingId]) {
    for &id in towers {
        let Some(b) = w.building(id) else { continue };
        // `EAI:3649`: башня уже что-то качает — пропускаем.
        if b.upgrade.is_some() {
            continue;
        }
        let upglevel = i32::from(b.upg_level);
        let cid = w.player(bot).nation;
        let mut maxlevel = tower_max_level(w.player(bot).difficulty);
        // `EAI:3660-3661`: выше второго уровня — только с `stone200`.
        if maxlevel > 2
            && !crate::ai_upg::upgrade_done_cid(w, bot, cid, crate::ai_upg::upg::STONE200)
        {
            maxlevel = 2;
        }
        // `EAI:3662`
        if upglevel >= maxlevel {
            continue;
        }
        let sid = tower_upgrade_sid(cid, upglevel + 1);
        let Some(def) = crate::upgrade::def_index(&w.upgrade_defs, cid, &sid) else {
            continue;
        };
        // `EAI:3673`: доступ и деньги (у бота — с надбавкой +500/+25,
        // `_unit_CanApplyUpgradeCostBySID`, кирпич N-K62).
        if crate::upgrade::access(w, bot, def).is_ok() && crate::upgrade::can_afford(w, bot, def) {
            // `_unit_MakeUpgrade(plHnd, [gohnd], upgid, True, True)` (`EAI:3677`).
            crate::upgrade::make(w, &[id], def);
        }
    }
}

// ---- ремонт зданий (`_ai_RepairHouses`, `EAI:3700-3781`) -----------------

/// `const max_repair_dist = 150` (`EAI:3702`) — дальше этого от своего центра
/// бот здание не чинит.
const MAX_REPAIR_DIST: i32 = 150;

/// Радиус поиска ремонтников — 25 тайлов и вокруг ЗДАНИЯ (`EAI:3732`), и
/// вокруг ЦЕНТРА во втором заходе (`EAI:3753`).
const REPAIR_SEARCH_RADIUS: i32 = 25;

/// `Max(5, builderCount div 3)` (`EAI:3728`) — нижняя граница наряда.
const MIN_REPAIRERS: i64 = 5;

/// `_ai_RepairHouses` (`EAI:3700-3781`) — шаг 13 захода (`EAI:3905-3907`).
///
/// На каждое побитое здание бот сгоняет `max(5, builderCount div 3)`
/// крестьян, вычитая тех, кто уже там работает. Берутся ТОЛЬКО дровосеки и
/// каменотёсы: фильтр `orders[0] = gainres`, `restype <> food`, `squad = -1`
/// (`EAI:3742-3743`) — едоков и отрядных не трогает.
///
/// Два захода поиска: сперва в радиусе 25 вокруг САМОГО ЗДАНИЯ
/// (`EAI:3732-3746`), и только если там не нашлось никого — тем же фильтром в
/// радиусе 25 вокруг ЦЕНТРА бота (`EAI:3753-3775`).
///
/// # Расхождения
///
/// 1. **`builderCount`** — у нас это длина
///    [`crate::building::BuildingClass::builder_points`]. Ветка «точек ноль —
///    посчитать `_unit_CalcBuilderPoints`» (`EAI:3726-3727`) не нужна: список
///    непуст всегда. На РЕАЛЬНЫХ данных ручные точки восьми объектов из
///    `data/game/var/objcustom.cfg` подавляют обход контура ещё в
///    [`crate::classgen`] (`classgen.rs:851-856`, поле
///    [`data::BuildingSpec::builder_points`]; пиннится тестом
///    `construction::real_builder_points_match_spec`). А вот
///    [`crate::building::BuildingClass::simple`] — помощник тестов и
///    сценариев — ручных точек не знает и считает контур ВСЕГДА
///    (`building.rs:673`), поэтому числа в модульных тестах ниже — контурные.
/// 2. **«уже чинят»** (`EAI:3720-3725`) — у оригинала это `ordlist` здания, у
///    нас крестьяне с приказом [`Order::Build`] на эту цель. Фильтра по
///    владельцу нет ни там (строка `TObj(pUnitObj).pl=plind` ЗАКОММЕНТИРОВАНА,
///    `EAI:3723`), ни здесь.
/// 3. `island` в `EAI:3711` считается и НЕ используется — мёртвая переменная
///    оригинала; проверку делает `_misc_IsCorrectIslandPosition` (`EAI:3712`),
///    у нас та же пара «тот же остров + мирная клетка», что в
///    [`find_best_place_for_storehouse`].
/// 4. Ветка `not bai` (`EAI:3715`: советчик живому игроку не чинит стены и
///    объекты из `deluids`) не перенесена — заход бывает только у бота.
fn repair_houses(w: &mut World, bot: u8, damaged: &[BuildingId]) {
    let center = w.player(bot).ai().center;
    let my_island = w.topology().island_at(center);
    let max_dist = Fx::from_num(MAX_REPAIR_DIST);
    for &id in damaged {
        let Some(b) = w.building(id) else { continue };
        let (pos, class) = (b.pos(), b.class);
        // `EAI:3712`: тот же остров и ближе 150 тайлов — сравнение СТРОГОЕ.
        if w.topology().island_at(pos) != my_island || !w.peace_cell_ok(bot, pos) {
            continue;
        }
        if (pos - center).len() >= max_dist {
            continue;
        }
        // `EAI:3720-3725`
        let busy = w
            .units
            .iter()
            .filter(|u| {
                u.is_playable()
                    && w.classes[u.class as usize].usage == USAGE_PEASANT
                    && matches!(u.order, Order::Build { target, .. } if target == id)
            })
            .count() as i64;
        // `EAI:3728`
        let builders = w.building_classes[class as usize].builder_points.len() as i64;
        let req = (builders / 3).max(MIN_REPAIRERS) - busy;
        // `EAI:3729`
        if req <= 0 {
            continue;
        }
        // `EAI:3732-3746`, при пустом результате — `EAI:3753-3775`.
        let mut list = pick_repairers(w, bot, pos, req);
        if list.is_empty() {
            list = pick_repairers(w, bot, center, req);
        }
        if !list.is_empty() {
            // `_player_OrderUnitsToBuild(list, goHnd, true, true, true)`
            // (`EAI:3750`, `EAI:3775`).
            crate::construction::order_units_to_repair(w, id, &list, true);
        }
    }
}

/// Набор ремонтников в радиусе 25 вокруг точки (`EAI:3734-3746`; второй заход
/// `EAI:3755-3771` — тот же кусок с ОДНИМ отличием: у него есть внешний гейт
/// `essentialtag = gc_statetag_essential_none` (`EAI:3758-3759`), которого у
/// первого нет. Наблюдаемо гейт пуст — объект «в рождении» приказа `gainres`
/// не держит, — и у нас его роль играет `is_playable()` в обоих заходах).
///
/// Радиусный список оригинала обходится ОТ КОНЦА к началу (`EAI:3734`,
/// `EAI:3755`) — у нас это обход юнитов по убыванию индекса, как в
/// [`reassign_to_food`].
///
/// Останов — `gTmpIntList.GetCount > reqCount` (`EAI:3745`), и проверка стои́т
/// ПОСЛЕ добавления: набрать можно на одного БОЛЬШЕ наряда. Перенесено как
/// есть.
fn pick_repairers(w: &World, bot: u8, at: V2, req: i64) -> Vec<UnitId> {
    let r = Fx::from_num(REPAIR_SEARCH_RADIUS);
    let mut list: Vec<UnitId> = Vec::new();
    for (i, u) in w.units.iter().enumerate().rev() {
        if !u.is_playable() || (u.pos - at).len_sq() > r * r {
            continue;
        }
        // `EAI:3742-3743`: свой крестьянин на дереве или камне, не в отряде.
        let takeable = u.owner == bot
            && w.classes[u.class as usize].usage == USAGE_PEASANT
            && u.squad.is_none()
            && matches!(u.order, Order::Gather { kind, .. } if kind != RES_FOOD);
        if takeable {
            list.push(UnitId {
                index: i as u32,
                generation: u.generation,
            });
        }
        if list.len() as i64 > req {
            break;
        }
    }
    list
}

/// Отобрать на еду крестьян, добывающих НЕ еду, в радиусе 25 от центра
/// (`EAI:749-772` и `EAI:777-801` — один и тот же кусок с разным хвостом).
///
/// Набор прекращается, когда собранных стало больше `onFood*1.1`; проверка в
/// оригинале стоит ПОСЛЕ добавления и выполняется для каждого объекта
/// радиусного списка, поэтому перебор на одного возможен. `keep` — сколько
/// крестьян вернуть дереву и камню (`SetCount(count-4)`, `EAI:797`); при
/// `keep > 0` отъём происходит только если набралось больше `keep`.
///
/// Возвращает число отобранных.
fn reassign_to_food(
    w: &mut World,
    bot: u8,
    target: crate::world::NodeId,
    on_food: i64,
    keep: usize,
) -> usize {
    let center = w.player(bot).ai().center;
    let r = Fx::from_num(FOOD_REASSIGN_RADIUS);
    let mut list: Vec<UnitId> = Vec::new();
    // Радиусный список оригинала обходится ОТ КОНЦА к началу (`EAI:754`) и
    // содержит объекты ЛЮБОГО игрока — счётчик прерывания растёт и на чужих;
    // у нас это обход всех юнитов по убыванию индекса.
    for (i, u) in w.units.iter().enumerate().rev() {
        if !u.is_playable() || (u.pos - center).len_sq() > r * r {
            continue;
        }
        let takeable = u.owner == bot
            && w.classes[u.class as usize].usage == USAGE_PEASANT
            && u.squad.is_none()
            && matches!(u.order, Order::Gather { kind, .. } if kind != RES_FOOD);
        if takeable {
            list.push(UnitId {
                index: i as u32,
                generation: u.generation,
            });
        }
        // `gTmpIntList.GetCount > onFood*1.1` в целых.
        if (list.len() as i64) * 10 > on_food * 11 {
            break;
        }
    }
    if list.len() <= keep {
        return 0;
    }
    list.truncate(list.len() - keep);
    w.order_gather(&list, target, true);
    list.len()
}

/// Случайная СОЗРЕВШАЯ клетка еды в радиусе 30 от мельницы
/// (`_misc_MakeListEnvironmentInRadius(pX, pZ, 30, True, true, false, false,
/// False, ...)`, `EAI:731-742`).
fn pick_raised_food_near(w: &mut World, mill: V2) -> Option<crate::world::NodeId> {
    let r = Fx::from_num(FOOD_FIELD_RADIUS);
    let mut items: Vec<u32> = Vec::new();
    w.for_each_node_near(mill, r, |i| items.push(i));
    items.sort_unstable();
    items.retain(|i| {
        let n = &w.nodes[*i as usize];
        n.alive && n.kind == RES_FOOD && (n.pos - mill).len_sq() <= r * r && n.raised()
    });
    if items.is_empty() {
        return None;
    }
    // `gIntegerList.Get(floor(count*random))` (`EAI:742`).
    let pick = (crate::projectile::random_unit(w) * Fx::from_num(items.len() as i64))
        .floor()
        .to_num::<i64>()
        .clamp(0, items.len() as i64 - 1) as usize;
    let index = items[pick];
    Some(crate::world::NodeId {
        index,
        generation: w.nodes[index as usize].generation,
    })
}

/// `_ai_SendFreePeasantsToGainRes` (`EAI:952-966`) для одного вида ресурса.
fn send_free_peasants_to_gain_res(w: &mut World, bot: u8, list: &[UnitId], kind: u8) {
    if list.is_empty() {
        return;
    }
    let center = w.player(bot).ai().center;
    let Some(node) = find_resource_to_extract(w, bot, center, kind) else {
        return;
    };
    w.order_gather(list, node, true);
}

/// `_ai_FindResourceToExtract` (`EAI:806-950`): выбор ЯЧЕЙКИ res-grid, потом
/// случайный объект внутри неё.
///
/// ```text
/// woodcount  = fResCount[wood] * maxattackers_wood  (2)      EAI:851
/// stonecount = fResCount[stone]* maxattackers_stone (3)      EAI:853
/// нужно woodcount+stonecount > 4                             EAI:856
/// freewood  = max(0, woodcount  - workercount[wood])         EAI:869-870
/// freestone = max(0, stonecount - workercount[stone])        EAI:871-872
/// dstfactor = 2 + round(dst)                                 EAI:861
/// reldst    = dstfactor / (1 + (freewood/2 + freestone/2)/40) EAI:874
/// берётся минимальный reldst при freewood+freestone > 1      EAI:875
/// ```
///
/// Важная деталь оригинала: `woodcount`/`stonecount` объявлены ВНЕ цикла и при
/// фильтре по одному ресурсу второй счётчик так и остаётся нулём (`EAI:850-853`)
/// — то есть при фильтре «дерево» камень в оценку ячейки не входит вовсе.
///
/// **Допущение**: `fWorkerCount[plInd][restype]` — счётчик движка на ячейке
/// res-grid. У нас его нет; работники ячейки считаются как свои крестьяне с
/// приказом добычи того же вида, чья ТОЧКА приказа лежит в этой ячейке.
fn find_resource_to_extract(
    w: &mut World,
    bot: u8,
    center: V2,
    kind: u8,
) -> Option<crate::world::NodeId> {
    let items = best_cell_items(w, bot, center, kind);
    if items.is_empty() {
        return None;
    }
    // `maxind = count-1; rndind = floor(random*maxind)+1` при `maxind > 0`
    // (`EAI:897-898`) — стартовый индекс НИКОГДА не ноль, это оригинал.
    let maxind = items.len() - 1;
    let rndind = if maxind > 0 {
        let r = crate::projectile::random_unit(w) * Fx::from_num(maxind as i64);
        ((r.floor().to_num::<i64>().max(0) as usize) + 1).min(maxind)
    } else {
        0
    };
    for i in 0..=maxind {
        let mut newind = rndind + i;
        if newind > maxind {
            newind -= maxind + 1;
        }
        let n = &w.nodes[items[newind] as usize];
        if n.kind == kind {
            return Some(crate::world::NodeId {
                index: items[newind],
                generation: n.generation,
            });
        }
    }
    None
}

/// Ячейка-победитель [`find_resource_to_extract`] в виде списка её объектов
/// (порядок — по индексу; у оригинала это порядок вставки в `gResGrid`, из
/// скриптов он не выводится).
///
/// **Расхождение по обходу**: оригинал идёт по ВСЕЙ решётке `gResGrid`
/// (`EAI:837-841`), отсекая ячейки `Abs(gridx-i) < scanDist` и `dstsqr <=
/// scanDist²`, и читает готовые счётчики ячейки. У нас счётчиков нет, поэтому
/// ячейки собираются обходом ОБЪЕКТОВ в радиусе `40*4 = 160` тайлов
/// ([`World::for_each_node_near`]) с тем же отсечением по ячейкам. Разница —
/// только на кромке: окно решётки квадратное и берётся с запасом в одну ячейку
/// (`NodeGrid::ring_radius`), так что ячейки внутри круга `scanDist` в набор
/// попадают все, а лишние отсекает та же проверка `dstsqr`.
fn best_cell_items(w: &mut World, bot: u8, center: V2, kind: u8) -> Vec<u32> {
    let (cx, cy) = cell_of(center);
    let my_island = w.topology().island_at(center);
    // Счётчики ячеек: (ресурсов нужного вида, работников на нём).
    let mut cells: Vec<((i32, i32), i32, i32)> = Vec::new();
    let radius = Fx::from_num(SCAN_DIST_CELLS * RES_CELL);
    {
        let nodes = &w.nodes;
        w.for_each_node_near(center, radius, |i| {
            let n = &nodes[i as usize];
            if !n.alive || n.kind != kind {
                return;
            }
            let Some(cell) = n.grid_cell else { return };
            match cells.iter_mut().find(|(c, _, _)| *c == cell) {
                Some((_, count, _)) => *count += 1,
                None => cells.push((cell, 1, 0)),
            }
        });
    }
    if cells.is_empty() {
        return Vec::new();
    }
    for u in &w.units {
        if !u.is_playable() || u.owner != bot {
            continue;
        }
        let Order::Gather { kind: k, point, .. } = u.order else {
            continue;
        };
        if k != kind {
            continue;
        }
        let cell = cell_of(point);
        if let Some((_, _, workers)) = cells.iter_mut().find(|(c, _, _)| *c == cell) {
            *workers += 1;
        }
    }
    let max_att = i32::from(crate::economy::MAX_GATHERERS[kind as usize]);
    // `if (not bai) then woodworker := woodworker*2 div 3` (`EAI:865-869`):
    // ЧЕЛОВЕКУ ячейка кажется на треть свободнее, чем боту, — оригинал так
    // разрешает советнику досылать людей туда, где бот уже считает тесно.
    let human = !w.player(bot).is_bot();
    let scan_sq = SCAN_DIST_CELLS * SCAN_DIST_CELLS;
    let mut best: Option<((i32, i32), Fx)> = None;
    for (cell, count, workers) in &cells {
        let d2 = (cx - cell.0) * (cx - cell.0) + (cy - cell.1) * (cy - cell.1);
        if (cx - cell.0).abs() >= SCAN_DIST_CELLS || d2 > scan_sq {
            continue;
        }
        // `_misc_IsCorrectIslandPosition` по УГЛУ ячейки (`posX = i*4 - W/2`,
        // `EAI:846-848`): чужой остров ячейку отбрасывает.
        let corner = V2::new(
            Fx::from_num(cell.0 * RES_CELL),
            Fx::from_num(cell.1 * RES_CELL),
        );
        if w.topology().island_at(corner) != my_island {
            continue;
        }
        let total = count * max_att;
        if total <= 4 {
            continue;
        }
        let workers = if human { workers * 2 / 3 } else { *workers };
        let free = (total - workers).max(0);
        if free <= 1 {
            continue;
        }
        let dst = fx_sqrt(Fx::from_num(d2));
        // `2 + Round(dst)`: Round в Pascal — к ближайшему, .5 к чётному; при
        // расстояниях ячеек это различие ненаблюдаемо, берём floor(x+1/2).
        let dstfactor = Fx::from_num(2) + (dst + Fx::ONE / 2).floor();
        let reldst = dstfactor / (Fx::ONE + Fx::from_num(free) / 80);
        let better = match best {
            None => true,
            Some((_, b)) => reldst < b,
        };
        if better {
            best = Some((*cell, reldst));
        }
    }
    let Some((cell, _)) = best else {
        return Vec::new();
    };
    let mut items: Vec<u32> = Vec::new();
    for (i, n) in w.nodes.iter().enumerate() {
        if n.alive && n.grid_cell == Some(cell) {
            items.push(i as u32);
        }
    }
    items
}

/// Ячейка res-grid точки (`_misc_PosToResGridIndices`, `misc.script:1955-1962`);
/// у нас угол карты в нуле, поэтому без сдвига на полкарты.
fn cell_of(pos: V2) -> (i32, i32) {
    let (tx, ty) = crate::map::Map::tile_of(pos);
    (tx.div_euclid(RES_CELL), ty.div_euclid(RES_CELL))
}
#[cfg(test)]
mod tests {
    use super::{
        cell_center, develop_flags, ladder_wants, round_half_even, Ladder, CID_ALG, CID_AUS,
        CID_RUS, CID_SCO, CID_TUR, CID_UKR, DST_WEIGHT, ERA_FOOD,
    };
    use crate::ai::bot_flag;
    use crate::fx::{Fx, V2};
    use data::nation::ai_role;

    /// Бит маски `bFlags` (см. [`crate::ai::AiState::flag`]).
    fn has(flags: u16, bit: u8) -> bool {
        flags & (1 << bit) != 0
    }

    /// Броски 1-2 «характера» (`EAI:3786-3790`): пороги `>0.9` и `>0.6`
    /// ровно на границе. `r = floor(random·100)`, поэтому `random > 0.9`
    /// начинается с `r = 90`.
    #[test]
    fn develop_flags_roll1_and_roll2_thresholds() {
        let mid = [50, 50, 99, 99, 99];
        let mut lo = mid;
        lo[0] = 89;
        let mut hi = mid;
        hi[0] = 90;
        assert!(!has(develop_flags(CID_AUS, lo), bot_flag::ECONOMIC_EXP));
        assert!(has(develop_flags(CID_AUS, hi), bot_flag::ECONOMIC_EXP));

        let mut lo = mid;
        lo[1] = 59;
        let mut hi = mid;
        hi[1] = 60;
        assert!(!has(develop_flags(CID_AUS, lo), bot_flag::UNIQ_INF17));
        assert!(has(develop_flags(CID_AUS, hi), bot_flag::UNIQ_INF17));
    }

    /// Бросок 3 (`EAI:3792-3795`): `<0.3` — уникальная конница, `<0.5` —
    /// драгуны, дальше НИЧЕГО. Флаги взаимоисключающие по построению.
    #[test]
    fn develop_flags_roll3_cavalry17() {
        for r in 0..100u64 {
            let f = develop_flags(CID_AUS, [0, 0, r, 99, 99]);
            let uniq = has(f, bot_flag::UNIQ_CAV17);
            let drag = has(f, bot_flag::DRAG_CAV17);
            assert_eq!(uniq, r < 30, "uniq_cav17 при r={r}");
            assert_eq!(drag, (30..50).contains(&r), "drag_cav17 при r={r}");
            assert!(!(uniq && drag), "оба флага конницы XVII при r={r}");
        }
    }

    /// Бросок 4 (`EAI:3797-3800`): `<0.4` — уникальная пехота XVIII всем,
    /// иначе `<0.6` — гренадёры ТОЛЬКО Шотландии (`cid_sco = 21`, `EAI:28`).
    #[test]
    fn develop_flags_roll4_infantry18_and_scottish_grenadier() {
        for r in 0..100u64 {
            let aus = develop_flags(CID_AUS, [0, 0, 99, r, 99]);
            let sco = develop_flags(CID_SCO, [0, 0, 99, r, 99]);
            assert_eq!(has(aus, bot_flag::UNIQ_INF18), r < 40, "uniq_inf18 r={r}");
            assert_eq!(
                has(sco, bot_flag::UNIQ_INF18),
                r < 40,
                "uniq_inf18 sco r={r}"
            );
            assert!(
                !has(aus, bot_flag::GRENADIER),
                "гренадёры не Шотландии r={r}"
            );
            assert_eq!(
                has(sco, bot_flag::GRENADIER),
                (40..60).contains(&r),
                "гренадёры Шотландии r={r}"
            );
        }
    }

    /// Бросок 5 (`EAI:3802-3805`): `<0.3` — гусары, `<0.6` — кирасиры,
    /// дальше ничего; вместе не выпадают никогда.
    #[test]
    fn develop_flags_roll5_cavalry18() {
        for r in 0..100u64 {
            let f = develop_flags(CID_AUS, [0, 0, 99, 99, r]);
            let hus = has(f, bot_flag::HUSSAR);
            let cui = has(f, bot_flag::CUIRASSIERS);
            assert_eq!(hus, r < 30, "гусары r={r}");
            assert_eq!(cui, (30..60).contains(&r), "кирасиры r={r}");
            assert!(!(hus && cui), "гусары и кирасиры разом r={r}");
        }
    }

    /// Каждый бросок влияет ТОЛЬКО на свои флаги: перестановка бросков меняет
    /// «характер», значит порядок пяти бросков — часть детерминизма
    /// (`ai-skirmish.md` §9 п. 2).
    #[test]
    fn develop_flags_rolls_are_positional() {
        let a = develop_flags(CID_AUS, [95, 10, 10, 10, 10]);
        let b = develop_flags(CID_AUS, [10, 95, 10, 10, 10]);
        assert_ne!(
            a, b,
            "перестановка первых двух бросков не изменила характер"
        );
        assert!(has(a, bot_flag::ECONOMIC_EXP) && !has(a, bot_flag::UNIQ_INF17));
        assert!(!has(b, bot_flag::ECONOMIC_EXP) && has(b, bot_flag::UNIQ_INF17));
    }

    /// Крайний случай: «серый» бот — все пять бросков в верхней части
    /// диапазона, ни одного флага (`EAI:3795`, `:3800`, `:3805` — все ветки
    /// `else` пустые).
    #[test]
    fn develop_flags_can_be_empty() {
        assert_eq!(develop_flags(CID_AUS, [0, 0, 99, 99, 99]), 0);
        assert_eq!(develop_flags(CID_SCO, [0, 0, 50, 60, 60]), 0);
    }

    /// `Round` Паскаля: половина уходит к ЧЁТНОМУ (`EAI:516`). Наблюдаемо
    /// через `div cdstWeight`, поэтому пиннится отдельно.
    #[test]
    fn pascal_round_sends_halves_to_even() {
        let r = |n: i64, d: i64| round_half_even(Fx::from_num(n) / Fx::from_num(d));
        assert_eq!(r(14, 10), 1, "1.4 → 1");
        assert_eq!(r(16, 10), 2, "1.6 → 2");
        assert_eq!(r(15, 10), 2, "1.5 → 2 (чётное)");
        assert_eq!(r(25, 10), 2, "2.5 → 2 (чётное), а не 3");
        assert_eq!(r(35, 10), 4, "3.5 → 4 (чётное)");
        assert_eq!(r(85, 10), 8, "8.5 → 8 (чётное)");
        assert_eq!(r(90, 10), 9, "потолок deltadst = 9");
        // Множитель лестницы удалённости: `1 + round(delta) div 3` (`EAI:516`).
        assert_eq!(
            1 + r(25, 10) / i64::from(DST_WEIGHT),
            1,
            "2.5 → множитель 1"
        );
        assert_eq!(1 + r(90, 10) / i64::from(DST_WEIGHT), 4, "9 → множитель 4");
    }

    /// Центр ячейки res-grid — `(i+0.5)*4` (`EAI:461-462`).
    #[test]
    fn res_cell_center_is_the_middle_of_four_tiles() {
        assert_eq!(cell_center(0, 0), V2::from_int(2, 2));
        assert_eq!(cell_center(10, 5), V2::from_int(42, 22));
    }

    // ---- лестница застройки (`_ai_BuildHouses`, `EAI:2677-3003`) ---------

    /// Сколько ПОСЛЕДНИЙ раз запросили роль: у нескольких строк одна роль
    /// (казармы, ратуша, артдепо), и в оригинале побеждает не «последний
    /// вызов», а `_ai_TryUnit` каждого — здесь удобно смотреть именно факт
    /// вызова с нужным числом.
    fn asked(l: &Ladder, role: u8) -> Vec<i32> {
        ladder_wants(l)
            .into_iter()
            .filter(|(r, _)| *r == role)
            .map(|(_, c)| c)
            .collect()
    }

    /// `EAI:2687-2695`: в эре еды лестница обрывается на мельнице и ратуше.
    /// Ратуша просит 1, пока ратуш нет, и 2, как только появилась.
    #[test]
    fn food_era_stops_at_mill_and_town_hall() {
        let l = Ladder {
            era: ERA_FOOD,
            ..Default::default()
        };
        assert_eq!(
            ladder_wants(&l),
            vec![(ai_role::MILL, 1), (ai_role::CENTER, 1)]
        );
        let mut l2 = l.clone();
        l2.counts[ai_role::MILL as usize] = 1;
        l2.counts[ai_role::CENTER as usize] = 1;
        assert_eq!(
            ladder_wants(&l2),
            vec![(ai_role::CENTER, 2)],
            "мельница есть — её строка пропущена (`EAI:2689`)"
        );
    }

    /// `EAI:2679-2682`: «Миллионы» просят склад ПЕРВОЙ строкой, до разбора эр.
    #[test]
    fn millions_ask_a_storehouse_before_the_eras() {
        let l = Ladder {
            era: ERA_FOOD,
            millions: true,
            ..Default::default()
        };
        assert_eq!(ladder_wants(&l)[0], (ai_role::STORE, 1));
    }

    /// `EAI:2698-2704`: строка 1 эры дерева — мельница, ратуша, рынок и
    /// мельница ВТОРОЙ раз (дубль буквальный, `EAI:1079-1088`).
    #[test]
    fn wood_era_row_one_asks_the_mill_twice() {
        let l = Ladder::default();
        let head: Vec<(u8, i32)> = ladder_wants(&l).into_iter().take(4).collect();
        assert_eq!(
            head,
            vec![
                (ai_role::MILL, 1),
                (ai_role::CENTER, 1),
                (ai_role::MARKET, 1),
                (ai_role::MILL, 1),
            ]
        );
    }

    /// `EAI:2748-2759`: цель по казармам — 3 при трёх ратушах, 2 при двух, а
    /// при одной решает кошелёк: не хватает на ратушу — 2, хватает — 1.
    #[test]
    fn barracks_target_follows_town_halls_and_the_purse() {
        let mut l = Ladder::default();
        l.counts[ai_role::CENTER as usize] = 3;
        assert_eq!(asked(&l, ai_role::BA17), vec![3]);
        l.counts[ai_role::CENTER as usize] = 2;
        assert_eq!(asked(&l, ai_role::BA17), vec![2]);
        l.counts[ai_role::CENTER as usize] = 1;
        assert_eq!(asked(&l, ai_role::BA17), vec![1], "на ратушу хватает");
        l.can_afford_center = false;
        assert_eq!(asked(&l, ai_role::BA17), vec![2], "не хватает — просим 2");
    }

    /// `EAI:2764-2776`: «нации казарм XVII» при двух ратушах уходят на 8
    /// казарм, Россия на «Миллионах» — на 6, а водная карта без порта режет
    /// до 3.
    #[test]
    fn barracks17_nations_push_to_eight() {
        let mut l = Ladder {
            cid: CID_RUS,
            ..Default::default()
        };
        l.counts[ai_role::CENTER as usize] = 2;
        assert_eq!(asked(&l, ai_role::BA17), vec![2, 8]);
        l.millions = true;
        assert_eq!(asked(&l, ai_role::BA17), vec![2, 6], "Россия на миллионах");
        l.water = true;
        assert_eq!(
            asked(&l, ai_role::BA17),
            vec![2, 3],
            "водная карта без порта (`EAI:2766-2767`)"
        );
        l.counts[ai_role::PORT as usize] = 1;
        assert_eq!(asked(&l, ai_role::BA17), vec![2, 6], "порт есть — снова 6");
        // Австрия в эту строку не входит вовсе.
        let mut a = Ladder::default();
        a.counts[ai_role::CENTER as usize] = 2;
        assert_eq!(asked(&a, ai_role::BA17), vec![2]);
    }

    /// `EAI:2774-2775`: Украине, Турции и Алжиру при двух казармах — стойла
    /// (5); `EAI:2778-2779`: им же ратуша (5) вторым запросом.
    #[test]
    fn eastern_nations_ask_stables_and_a_fifth_town_hall() {
        let mut l = Ladder {
            cid: CID_UKR,
            ..Default::default()
        };
        l.counts[ai_role::CENTER as usize] = 2;
        l.counts[ai_role::BA17 as usize] = 2;
        assert_eq!(asked(&l, ai_role::STABLE), vec![5]);
        assert_eq!(
            asked(&l, ai_role::CENTER),
            vec![2, 5, 5],
            "строка 1, строка 8 и строка `EAI:2779`"
        );
    }

    /// `EAI:2781-2794`: Шотландия смотрит на казармы XVIII — три дают ратушу
    /// (6), две дают казармы XVII (3); всем остальным нужно пять казарм XVIII.
    #[test]
    fn scotland_reads_barracks18() {
        let mut l = Ladder {
            cid: CID_SCO,
            ..Default::default()
        };
        l.counts[ai_role::BA18 as usize] = 3;
        assert_eq!(asked(&l, ai_role::CENTER), vec![1, 6]);
        assert_eq!(asked(&l, ai_role::BA17), vec![1, 3]);
        l.millions = true;
        assert_eq!(asked(&l, ai_role::CENTER), vec![1], "миллионы гасят ратушу");
        let mut a = Ladder::default();
        a.counts[ai_role::BA18 as usize] = 4;
        assert_eq!(asked(&a, ai_role::BA17), vec![1], "Австрии четырёх мало");
        a.counts[ai_role::BA18 as usize] = 5;
        assert_eq!(asked(&a, ai_role::BA17), vec![1, 3]);
        assert_eq!(asked(&a, ai_role::CENTER), vec![1, 6]);
    }

    /// `EAI:2796-2800`: академия — две казармы всем, кроме Украины и России,
    /// которым нужны три.
    #[test]
    fn academy_needs_three_barracks_for_ukraine_and_russia() {
        let mut l = Ladder::default();
        l.counts[ai_role::CENTER as usize] = 2;
        l.counts[ai_role::BA17 as usize] = 2;
        assert_eq!(asked(&l, ai_role::ACADEMI), vec![1]);
        let mut r = l.clone();
        r.cid = CID_RUS;
        assert!(asked(&r, ai_role::ACADEMI).is_empty(), "России двух мало");
        r.counts[ai_role::BA17 as usize] = 3;
        assert_eq!(asked(&r, ai_role::ACADEMI), vec![1]);
    }

    /// `EAI:2808-2825`: за академией открывается дипцентр, а стойла, артдепо и
    /// храм ждут ДОСТРОЕННОГО дипцентра (`EAI:2813`; второй сомножитель —
    /// `bproduceenabled` — в ядро не перенесён). Европейцу кроме России
    /// стойла (4), России (3), востоку — только стойла (1).
    #[test]
    fn stables_and_temple_wait_for_a_diplomatic_center() {
        let mut l = Ladder::default();
        l.counts[ai_role::CENTER as usize] = 2;
        l.counts[ai_role::BA17 as usize] = 2;
        l.counts[ai_role::ACADEMI as usize] = 1;
        assert_eq!(asked(&l, ai_role::DIPCENTER), vec![1]);
        assert!(asked(&l, ai_role::TEMPLE).is_empty(), "дипцентра ещё нет");
        l.counts[ai_role::DIPCENTER as usize] = 1;
        assert_eq!(asked(&l, ai_role::STABLE), vec![1, 4], "Австрия");
        assert_eq!(asked(&l, ai_role::ARTDEPO), vec![2]);
        assert_eq!(asked(&l, ai_role::TEMPLE), vec![1]);
        let mut r = l.clone();
        r.cid = CID_RUS;
        assert_eq!(asked(&r, ai_role::STABLE), vec![1, 3], "Россия");
        let mut t = l.clone();
        t.cid = CID_TUR;
        assert_eq!(
            asked(&t, ai_role::STABLE),
            vec![5, 1],
            "Турция: стойла (5) строкой `EAI:2775` и стойла (1) строкой \
             `EAI:2815`; ветки «Европа кроме России» и «Россия» её минуют"
        );
    }

    /// `EAI:2830-2843`: `numstore = min(25, (onWood+onStone) div 25)`; за
    /// заход просят РОВНО на один склад больше, чем стоит. Нулевой `numstore`
    /// даёт цель 1.
    #[test]
    fn storehouse_target_is_one_more_than_standing() {
        let mut l = Ladder::default();
        assert_eq!(asked(&l, ai_role::STORE), vec![1], "рабочих мало — цель 1");
        l.on_wood = 30;
        l.on_stone = 25;
        // (30+25) div 25 = 2 > 0 складов
        assert_eq!(asked(&l, ai_role::STORE), vec![1]);
        l.counts[ai_role::STORE as usize] = 1;
        assert_eq!(asked(&l, ai_role::STORE), vec![2]);
        l.counts[ai_role::STORE as usize] = 2;
        assert!(
            asked(&l, ai_role::STORE).is_empty(),
            "цель достигнута — строка молчит"
        );
        l.on_wood = 10_000;
        l.counts[ai_role::STORE as usize] = 25;
        assert!(asked(&l, ai_role::STORE).is_empty(), "потолок 25");
    }

    /// `EAI:2845-2862`: дома — строго позже 3-й минуты, при ратуше и запасе
    /// лимита ферм меньше 20.
    #[test]
    fn houses_need_three_minutes_and_a_tight_farm_limit() {
        let mut l = Ladder::default();
        l.counts[ai_role::CENTER as usize] = 1;
        l.minutes = 4;
        l.farm_headroom = 19;
        assert_eq!(asked(&l, ai_role::HOUSE), vec![400]);
        l.farm_headroom = 20;
        assert!(asked(&l, ai_role::HOUSE).is_empty(), "20 — уже не «< 20»");
        l.farm_headroom = 19;
        l.minutes = 3;
        assert!(asked(&l, ai_role::HOUSE).is_empty(), "ровно 3 — не «> 3»");
        l.minutes = 4;
        l.counts[ai_role::CENTER as usize] = 0;
        assert!(asked(&l, ai_role::HOUSE).is_empty(), "без ратуши домов нет");
    }

    /// `EAI:2707-2710`: дом Турции и Алжира — только на «Нормальных» и только
    /// при полном наборе кузница + склад + рынок + казарма и НУЛЕ домов.
    #[test]
    fn turkish_house_needs_the_full_set() {
        let mut l = Ladder {
            cid: CID_TUR,
            normal_res: true,
            ..Default::default()
        };
        for r in [
            ai_role::SMITH,
            ai_role::STORE,
            ai_role::MARKET,
            ai_role::BA17,
        ] {
            l.counts[r as usize] = 1;
        }
        assert_eq!(asked(&l, ai_role::HOUSE), vec![1]);
        l.counts[ai_role::HOUSE as usize] = 1;
        assert!(asked(&l, ai_role::HOUSE).is_empty(), "дом уже есть");
        l.counts[ai_role::HOUSE as usize] = 0;
        l.normal_res = false;
        assert!(asked(&l, ai_role::HOUSE).is_empty(), "не «Нормальные»");
        let mut a = l.clone();
        a.cid = CID_ALG;
        a.normal_res = true;
        assert_eq!(asked(&a, ai_role::HOUSE), vec![1], "Алжир — так же");
        let mut e = l.clone();
        e.cid = 0;
        e.normal_res = true;
        assert!(
            asked(&e, ai_role::HOUSE).is_empty(),
            "Австрии эта строка не про неё"
        );
    }

    /// `EAI:2917-2924`: артдепо просит вторую мельницу, голод — рынок и склад.
    #[test]
    fn artdepo_asks_a_second_mill_and_famine_asks_market_and_store() {
        let mut l = Ladder::default();
        l.counts[ai_role::ARTDEPO as usize] = 1;
        assert!(asked(&l, ai_role::MILL).contains(&2));
        let mut f = Ladder {
            famine: true,
            ..Default::default()
        };
        f.counts[ai_role::MARKET as usize] = 1;
        assert_eq!(asked(&f, ai_role::MARKET), vec![1, 1], "строка 1 и голод");
        assert_eq!(asked(&f, ai_role::STORE), vec![1, 1]);
    }

    /// `EAI:2946-2963`: каскад артдепо растёт с запасом железа — доказательство
    /// тождественного чтения `not <число>` (спека §3.6).
    #[test]
    fn artdepo_cascade_grows_with_iron() {
        let case = |iron: i64, have: i32| {
            let mut l = Ladder {
                iron,
                ..Default::default()
            };
            l.counts[ai_role::ARTDEPO as usize] = have;
            asked(&l, ai_role::ARTDEPO)
        };
        assert!(case(9_000, 0).is_empty(), "ровно 9000 — не «> 9000»");
        assert_eq!(case(9_001, 0), vec![3]);
        assert_eq!(case(20_001, 0), vec![4]);
        assert_eq!(case(60_000, 3), vec![4], "депо мало — ветка ниже");
        assert_eq!(case(60_000, 4), vec![5]);
        assert_eq!(case(120_000, 5), vec![6]);
        assert_eq!(case(160_000, 6), vec![7]);
        assert_eq!(case(300_000, 7), vec![8]);
        // Мельницы это не касается: артдепо считается по построенным.
        assert_eq!(case(300_000, 7).len(), 1);
    }

    /// `EAI:1379`: у дома правило `_ai_TryUnit` своё — «в проектах меньше
    /// трёх», без оглядки на цель 400 и на уже построенное. У любой другой
    /// роли та же цель 400 даёт идею и с сотней проектов.
    #[test]
    fn houses_are_capped_at_three_projects() {
        let mut w = house_world();
        let roles = super::role_table(&w, 0);
        let class = roles.building_of(ai_role::HOUSE).expect("дом у Австрии");
        let mut st = empty_enum();
        // Домов уже стоит сотня — правило дома их не считает.
        st.roles[ai_role::HOUSE as usize] = 100;
        for n in 0..3 {
            let mut ideas = Vec::new();
            super::try_building(&mut w, 0, &roles, &st, &mut ideas, ai_role::HOUSE, 400);
            assert_eq!(ideas.len(), 1, "{n}-я стройка дома разрешена");
            push_project(&mut w, class, ai_role::HOUSE);
        }
        let mut ideas = Vec::new();
        super::try_building(&mut w, 0, &roles, &st, &mut ideas, ai_role::HOUSE, 400);
        assert!(ideas.is_empty(), "четвёртая стройка дома уже запрещена");
        // Та же цель у роли-не-дома: три проекта её не останавливают.
        let mut ideas = Vec::new();
        super::try_building(&mut w, 0, &roles, &st, &mut ideas, ai_role::CENTER, 400);
        assert_eq!(ideas.len(), 1, "у ратуши считается `есть + в проектах`");
    }

    // ---- N-K33: шахты и поля ---------------------------------------------

    /// `_ai_BuildMines` (`EAI:350-356`): на «миллионах» — только время, иначе
    /// апгрейд `food140` плюс `onFood > 11`, `onWood > 0`, `onStone > 0`.
    #[test]
    fn build_mines_gate_needs_food140_and_three_flows() {
        let mut st = empty_enum();
        st.on_food = 12;
        st.on_wood = 1;
        st.on_stone = 1;
        assert!(
            !super::build_mines_gate(false, 99, false, &st),
            "без food140 нельзя"
        );
        assert!(
            super::build_mines_gate(false, 0, true, &st),
            "с food140 можно сразу"
        );
        st.on_food = 11;
        assert!(
            !super::build_mines_gate(false, 0, true, &st),
            "onFood ровно 11 — мало"
        );
        st.on_food = 12;
        st.on_stone = 0;
        assert!(
            !super::build_mines_gate(false, 0, true, &st),
            "без камня нельзя"
        );
        // «Миллионы» смотрят ТОЛЬКО на время и апгрейда не ждут.
        let empty = empty_enum();
        assert!(
            !super::build_mines_gate(true, 10, false, &empty),
            "ровно 10 минут — рано"
        );
        assert!(
            super::build_mines_gate(true, 11, false, &empty),
            "11 минут — пора"
        );
    }

    /// Строка 3 (`EAI:2712-2716`) — 2 золотых и 1 железная при `onFood > 20`,
    /// двух ратушах и не-Украине; строка 4 (`EAI:2717-2738`) — «мало золота →
    /// больше шахт» (`not` перед ЧИСЛОМ, спека §3.6).
    #[test]
    fn first_mine_rows_read_the_purse_the_identical_way() {
        let mut l = Ladder {
            counts: [0; 55],
            build_mines: true,
            on_food: 21,
            ..Ladder::default()
        };
        l.counts[ai_role::CENTER as usize] = 2;
        assert_eq!(asked(&l, ai_role::MINEGOLD), vec![2], "строка 3: 2 золотых");
        assert_eq!(
            asked(&l, ai_role::MINEIRON),
            vec![1],
            "строка 3: 1 железная"
        );
        // Гейт шахт закрыт — строки нет вовсе.
        let closed = Ladder {
            build_mines: false,
            ..l.clone()
        };
        assert!(
            asked(&closed, ai_role::MINEGOLD).is_empty(),
            "без гейта шахт нет"
        );
        // Строка 4: одна казарма17. Европа при золоте < 400 просит 2.
        let mut l4 = Ladder {
            counts: [0; 55],
            build_mines: true,
            gold: 399,
            iron: 299,
            coal: 299,
            ..Ladder::default()
        };
        l4.counts[ai_role::BA17 as usize] = 1;
        assert_eq!(
            asked(&l4, ai_role::MINEGOLD),
            vec![2],
            "бедная Европа просит 2"
        );
        // Железной шахты ещё нет: угольная не заказывается, вместо неё вторая
        // железная — но только при железе < 1000 (`EAI:2735-2736`).
        assert_eq!(
            asked(&l4, ai_role::MINEIRON),
            vec![1, 1],
            "две железных подряд"
        );
        assert!(
            asked(&l4, ai_role::MINECOAL).is_empty(),
            "угля без железной шахты нет"
        );
        l4.counts[ai_role::MINEIRON as usize] = 1;
        assert_eq!(
            asked(&l4, ai_role::MINECOAL),
            vec![1],
            "с железной шахтой — уголь"
        );
        // Богатый бот просит одну золотую, даже будучи Европой.
        let rich = Ladder {
            gold: 400,
            ..l4.clone()
        };
        assert_eq!(
            asked(&rich, ai_role::MINEGOLD),
            vec![1],
            "богатому хватит одной"
        );
        // Не-Европа при том же безденежье просит одну.
        let east = Ladder {
            cid: super::CID_TUR,
            ..l4.clone()
        };
        assert_eq!(
            asked(&east, ai_role::MINEGOLD),
            vec![1],
            "не-Европа просит 1"
        );
    }

    /// Строка 5 — украинская (`EAI:2740-2745`), строка 3 Украину не пускает.
    #[test]
    fn ukraine_has_its_own_mine_row() {
        let mut l = Ladder {
            cid: super::CID_UKR,
            counts: [0; 55],
            build_mines: true,
            on_food: 21,
            on_wood: 25,
            on_stone: 0,
            ..Ladder::default()
        };
        l.counts[ai_role::CENTER as usize] = 2;
        // 21 + 25 + 0 = 46 > 45 — строка 5 сработала, строка 3 промолчала.
        assert_eq!(
            asked(&l, ai_role::MINEGOLD),
            vec![1],
            "Украина просит одну золотую"
        );
        assert_eq!(asked(&l, ai_role::MINECOAL), vec![1], "и одну угольную");
        l.on_wood = 24;
        assert!(
            asked(&l, ai_role::MINECOAL).is_empty(),
            "45 ровно — ещё рано"
        );
    }

    /// Строка 14 (`EAI:2865-2889`): три ратуши дают 5/4/4, а при более чем
    /// одной конюшне — 7/6/6; академическая ветка — `else if`.
    #[test]
    fn full_power_mine_row_follows_town_halls_and_stables() {
        let mut l = Ladder {
            counts: [0; 55],
            build_mines: true,
            ..Ladder::default()
        };
        l.counts[ai_role::CENTER as usize] = 3;
        assert_eq!(asked(&l, ai_role::MINEGOLD), vec![5], "5 золотых");
        assert_eq!(asked(&l, ai_role::MINECOAL), vec![4], "4 угольных");
        l.counts[ai_role::STABLE as usize] = 2;
        assert_eq!(
            asked(&l, ai_role::MINEGOLD),
            vec![7],
            "две конюшни — 7 золотых"
        );
        // Академическая ветка: ратуш меньше трёх, зато академия и потоки.
        let mut a = Ladder {
            counts: [0; 55],
            build_mines: true,
            on_wood: 26,
            ..Ladder::default()
        };
        a.counts[ai_role::ACADEMI as usize] = 1;
        assert_eq!(
            asked(&a, ai_role::MINEIRON),
            vec![3],
            "академическая ветка — 3"
        );
    }

    /// Таблица еды `_ai_ResourcesDistributionScript` (`EAI:2000-2031`) и
    /// паскалевское округление `round(base*1.3)`.
    #[test]
    fn food_target_table_rounds_like_pascal() {
        assert_eq!(super::round_tenths_half_even(12 * 13), 16, "12*1.3 = 15.6");
        assert_eq!(super::round_tenths_half_even(21 * 13), 27, "21*1.3 = 27.3");
        assert_eq!(super::round_tenths_half_even(27 * 13), 35, "27*1.3 = 35.1");
        assert_eq!(super::round_tenths_half_even(36 * 13), 47, "36*1.3 = 46.8");
        assert_eq!(
            super::round_tenths_half_even(45 * 13),
            58,
            "45*1.3 = 58.5 — к чётному"
        );
        assert_eq!(super::round_tenths_half_even(49 * 13), 64, "49*1.3 = 63.7");
    }

    /// Таблица работает ТОЛЬКО в эре дерева (`EAI:1953`) и у Руси/Польши своя.
    #[test]
    fn food_balance_waits_for_the_wood_era() {
        let mut w = house_world();
        let mut st = empty_enum();
        st.roles[ai_role::PEASANT as usize] = 10;
        w.player_mut(0).ai.era = super::ERA_FOOD;
        assert_eq!(
            super::resbalance(&w, 0, &st).food,
            0,
            "в эре еды таблицы нет"
        );
        w.player_mut(0).ai.era = super::ERA_WOOD;
        assert_eq!(
            super::resbalance(&w, 0, &st).food,
            16,
            "Австрия: round(12*1.3)"
        );
        w.player_mut(0).nation = super::CID_POL;
        assert_eq!(
            super::resbalance(&w, 0, &st).food,
            21,
            "Польша: round(16*1.3)"
        );
        st.roles[ai_role::PEASANT as usize] = 45;
        assert_eq!(
            super::resbalance(&w, 0, &st).food,
            40,
            "45 крестьян: round(31*1.3)"
        );
    }

    /// [`closest_ore`]: ближайшая залежь СВОЕГО вида, не занятая зданием и не
    /// дальше `gc_ai_dist_mines_expansion = 85` (`AIL:1954-2008`).
    #[test]
    fn closest_ore_skips_the_busy_and_the_far() {
        let mut w = mine_world();
        // Ближняя занятая, дальняя свободная, чужого вида — вообще мимо.
        push_ore(&mut w, crate::economy::RES_GOLD, V2::new(px(8), px(8)));
        push_ore(&mut w, crate::economy::RES_IRON, V2::new(px(9), px(8)));
        push_ore(&mut w, crate::economy::RES_GOLD, V2::new(px(14), px(8)));
        push_ore(&mut w, crate::economy::RES_GOLD, V2::new(px(120), px(8)));
        let near = super::closest_ore(&mut w, 0, crate::economy::RES_GOLD);
        assert_eq!(near, Some(0), "берётся ближайшая золотая");
        // Ставим на неё здание — залежь считается занятой.
        crate::construction::construct_at(&mut w, 0, 0, V2::new(px(8), px(8)), &[], true)
            .expect("котлован встал");
        assert_eq!(
            super::closest_ore(&mut w, 0, crate::economy::RES_GOLD),
            Some(2),
            "занятая пропускается, дальняя за 85 — тоже"
        );
    }

    /// Кирпич N-K98, §9 п. 14. `env/ondestroy.inc:37-40`: исчезнувшая залежь
    /// золота/железа/угля убирается из `orelist` ВСЕХ игроков, а не только
    /// того, кто на неё нацелился. У нас списка нет — [`closest_ore`]
    /// пересобирает кандидатов по флагу `alive`, поэтому проверяем результат:
    /// после [`crate::world::World::remove_node`] залежь не видит НИ ОДИН
    /// игрок, и оба переключаются на следующую.
    #[test]
    fn a_dead_deposit_leaves_the_ore_list_of_every_player() {
        let mut w = mine_world();
        w.player_mut(1).bot = true;
        w.player_mut(1).ai.center_found = true;
        w.player_mut(1).ai.center = w.player(0).ai().center;
        push_ore(&mut w, crate::economy::RES_GOLD, V2::new(px(8), px(8)));
        push_ore(&mut w, crate::economy::RES_GOLD, V2::new(px(14), px(8)));
        for pl in [0, 1] {
            assert_eq!(
                super::closest_ore(&mut w, pl, crate::economy::RES_GOLD),
                Some(0),
                "игрок {pl} видит ближнюю залежь"
            );
        }
        let dead = crate::world::NodeId {
            index: 0,
            generation: w.nodes[0].generation,
        };
        assert!(
            w.node(dead).expect("залежь жива").is_deposit(),
            "убираем именно залежь: условие `itype` (ondestroy.inc:37)"
        );
        w.remove_node(dead);
        for pl in [0, 1] {
            assert_eq!(
                super::closest_ore(&mut w, pl, crate::economy::RES_GOLD),
                Some(1),
                "у игрока {pl} снятая залежь выпала из кандидатов"
            );
        }
    }

    /// [`try_mine`]: котлован встаёт НА залежи, а проект получает 5 крестьян
    /// (`EAI:1226-1236`).
    #[test]
    fn try_mine_puts_the_pit_on_the_ore_with_five_builders() {
        let mut w = mine_world();
        push_ore(&mut w, crate::economy::RES_GOLD, V2::new(px(14), px(10)));
        let roles = super::role_table(&w, 0);
        let st = empty_enum();
        super::try_mine(&mut w, 0, &roles, &st, ai_role::MINEGOLD, 2);
        let projects = &w.player(0).ai().projects;
        assert_eq!(projects.len(), 1, "заведён ровно один проект");
        let site = projects[0].site.expect("котлован есть");
        assert_eq!(projects[0].min_peasants, 5, "minpeasants = 5");
        assert_eq!(projects[0].max_peasants, 5, "maxpeasants = 5");
        assert_eq!(
            projects[0].near,
            w.player(0).ai().center,
            "точка проекта — центр бота, а не залежь"
        );
        // Позиция здания приколота к полуклетке (half_cell_of), поэтому
        // сравнивается не точка в точку, а «стоит на залежи».
        let pit = w.building(site).expect("здание живо").pos();
        assert!(
            (pit - V2::new(px(14), px(10))).len_sq() < Fx::ONE,
            "котлован на залежи, а не где-то рядом: {pit:?}"
        );
    }

    /// Залежь дальше 30 тайлов — экспедиция, которой у нас нет: бот не строит
    /// ничего и слот не занимает (осознанное расхождение, шапка [`try_mine`]).
    #[test]
    fn far_ore_is_left_alone() {
        let mut w = mine_world();
        push_ore(&mut w, crate::economy::RES_GOLD, V2::new(px(50), px(10)));
        let roles = super::role_table(&w, 0);
        let st = empty_enum();
        super::try_mine(&mut w, 0, &roles, &st, ai_role::MINEGOLD, 2);
        assert!(
            w.player(0).ai().projects.is_empty(),
            "дальняя залежь пропущена"
        );
    }

    /// N-K33, круг 2: тест НА ДАННЫЕ, а не на формулу.
    ///
    /// `gc_ai_upg_sid_food140 = 'mil.1'` — суффикс; полный sid собирает
    /// `_ai_GetUpgradeSID` (`AIL:329-337`). Голого `mil.1` в данных нет вовсе,
    /// поэтому без сборки апгрейд не находится ни у одной нации и гейт шахт
    /// закрыт навсегда. Проверяем по РЕАЛЬНОМУ реестру апгрейдов.
    #[test]
    fn food140_resolves_for_every_nation() {
        let defs = crate::classgen::build_upgrades(&[], &[]);
        let mut missing: Vec<String> = Vec::new();
        for nation in data::nation::all() {
            // Наёмничья нация (`cid_mis`) мельницы не имеет: `mismil.1` нет ни
            // у нас, ни у оригинала, и слот лобби ею не играет.
            if nation.cid == data::nation::COUNTRY_IND_MIS {
                continue;
            }
            let sid = crate::ai_upg::ai_upgrade_sid(nation.cid, crate::ai_upg::upg::FOOD140);
            if crate::upgrade::def_index(&defs, nation.cid, &sid).is_none() {
                missing.push(format!("cid {} -> {sid}", nation.cid));
            }
        }
        assert!(missing.is_empty(), "food140 не резолвится: {missing:?}");
        assert_eq!(
            crate::ai_upg::ai_upgrade_sid(
                data::nation::COUNTRY_IND_MIS,
                crate::ai_upg::upg::FOOD140
            ),
            "mismil.1",
            "ветка `mis` собирается, как в `AIL:160`"
        );
        // И наоборот: голый суффикс не находится ни у кого — именно на этом
        // круг 1 и сломался.
        assert!(
            crate::upgrade::def_index(&defs, 0, crate::ai_upg::upg::FOOD140).is_none(),
            "голый `mil.1` в данных существовать не должен"
        );
    }

    /// `_ai_MakeUpgrades` с окружением одного захода: `st`, `roles` и очередь
    /// идей собираются так же, как в [`super::pass`]. Идеи здесь никого не
    /// интересуют — тесты ниже про сам апгрейд.
    fn make_upgrades(w: &mut crate::world::World, bot: u8) {
        let st = super::enumerate(w, bot);
        let cid = w.player(bot).nation;
        let roles = super::role_table(w, cid);
        let mut ideas: Vec<crate::ai::Idea> = Vec::new();
        crate::ai_upg::make_upgrades(w, bot, &roles, &st, &mut ideas);
    }

    /// `make_upgrades` на РЕАЛЬНЫХ данных действительно ставит апгрейд в
    /// мельницу, а `upgrade_done` после его завершения открывает гейт шахт.
    #[test]
    fn make_upgrades_orders_food140_at_the_mill() {
        let mut w = mill_world();
        make_upgrades(&mut w, 0);
        let ordered = w.buildings[0].upgrade.expect("апгрейд заказан");
        assert_eq!(
            w.upgrade_defs[ordered.def as usize].sid,
            crate::ai_upg::ai_upgrade_sid(0, crate::ai_upg::upg::FOOD140),
            "заказан именно food140"
        );
        // Пока не сделан — гейт шахт закрыт.
        assert!(!crate::ai_upg::upgrade_done(
            &w,
            0,
            crate::ai_upg::upg::FOOD140
        ));
        crate::upgrade::apply(&mut w, Some(0), 0, ordered.def);
        assert!(
            crate::ai_upg::upgrade_done(&w, 0, crate::ai_upg::upg::FOOD140),
            "после apply гейт шахт открыт"
        );
    }

    /// Бедный бот заказать апгрейд не может: цена завышена на +500 еды и +25
    /// золота (`_unit_CanApplyUpgradeCostBySID`, unit.script:5774-5778).
    #[test]
    fn a_poor_bot_cannot_order_food140() {
        let mut w = mill_world();
        let def = crate::upgrade::def_index(
            &w.upgrade_defs,
            0,
            &crate::ai_upg::ai_upgrade_sid(0, crate::ai_upg::upg::FOOD140),
        )
        .expect("food140 есть");
        let price = w.upgrade_defs[def as usize].price;
        w.set_resources(0, price);
        make_upgrades(&mut w, 0);
        assert!(
            w.buildings[0].upgrade.is_none(),
            "ровной цены боту мало: +500 еды и +25 золота"
        );
        let mut rich = price;
        rich[crate::economy::RES_FOOD as usize] += 500;
        rich[crate::economy::RES_GOLD as usize] += 25;
        w.set_resources(0, rich);
        make_upgrades(&mut w, 0);
        assert!(w.buildings[0].upgrade.is_some(), "с надбавкой — заказан");
    }

    /// Мир с ДОСТРОЕННОЙ мельницей Австрии и настоящим реестром апгрейдов.
    fn mill_world() -> crate::world::World {
        let mut c = crate::building::BuildingClass::simple(
            &data::nation::mill_sid(0),
            1000,
            crate::building::Footprint::rect(2, 2),
        );
        c.price = [0; crate::class::NUM_RESOURCES];
        let mut w = crate::world::World::new(5, crate::map::Map::open(64, 64), Vec::new());
        w.building_classes = vec![c];
        w.upgrade_defs = crate::classgen::build_upgrades(&w.building_classes, &[]);
        w.start_match(&[0, 1]);
        w.player_mut(0).bot = true;
        w.set_resources(0, [100_000; crate::class::NUM_RESOURCES]);
        let id =
            crate::construction::construct_at(&mut w, 0, 0, V2::new(px(20), px(20)), &[], true)
                .expect("мельница встала");
        let bi = id.index as usize;
        w.buildings[bi].built = true;
        w
    }

    /// Мир под шахтные тесты: бот с центром в (10,10), класс шахты Австрии,
    /// казна полная.
    fn mine_world() -> crate::world::World {
        let nation = data::nation::build(0);
        let sid = nation
            .members
            .iter()
            .skip(1)
            .find(|m| m.airole == ai_role::MINEGOLD)
            .expect("шахта есть у Австрии")
            .sid
            .clone();
        let mut c = crate::building::BuildingClass::simple(
            &sid,
            1000,
            crate::building::Footprint::rect(2, 2),
        );
        c.price = [0; crate::class::NUM_RESOURCES];
        c.usage = crate::building::USAGE_MINE;
        let mut w = crate::world::World::new(3, crate::map::Map::open(160, 64), Vec::new());
        w.building_classes = vec![c];
        w.start_match(&[0, 1]);
        w.player_mut(0).bot = true;
        w.set_resources(0, [100_000; crate::class::NUM_RESOURCES]);
        w.player_mut(0).ai.center_found = true;
        w.player_mut(0).ai.center = V2::new(px(10), px(10));
        w
    }

    /// Залежь в мире (`TRes` вида золото/железо/уголь).
    fn push_ore(w: &mut crate::world::World, kind: u8, pos: V2) {
        w.nodes.push(crate::economy::ResourceNode {
            matrix: None,
            generation: 0,
            alive: true,
            kind,
            art: 0,
            pos,
            hits: 1,
            field: None,
            grid_cell: Some(super::cell_of(pos)),
            stump: false,
        });
        // Список нод набит мимо API — решётку окружения пересобрать
        // (кирпич N-P5: без флага она бы осталась от прежнего списка).
        w.touch_nodes();
    }

    /// Центр тайла: у нас тайл единичный, центры залежей ставим в целые.
    fn px(v: i64) -> Fx {
        Fx::from_num(v)
    }

    /// Мир под [`houses_are_capped_at_three_projects`]: один класс-здание
    /// Австрии с ролью «дом», он же подставляется под роль «ратуша», чтобы
    /// сравнить два правила `_ai_TryUnit` на одной цене.
    fn house_world() -> crate::world::World {
        let nation = data::nation::build(0);
        let sid = |role: u8| {
            nation
                .members
                .iter()
                .skip(1)
                .find(|m| m.airole == role)
                .expect("роль есть у Австрии")
                .sid
                .clone()
        };
        let mut classes: Vec<crate::building::BuildingClass> = [ai_role::HOUSE, ai_role::CENTER]
            .iter()
            .map(|r| {
                let mut c = crate::building::BuildingClass::simple(
                    &sid(*r),
                    1000,
                    crate::building::Footprint::rect(2, 2),
                );
                c.price = [0, 10, 0, 0, 0, 0];
                c
            })
            .collect();
        classes.sort_by(|a, b| a.sid.cmp(&b.sid));
        let mut w = crate::world::World::new(1, crate::map::Map::open(32, 32), Vec::new());
        w.building_classes = classes;
        w.start_match(&[0, 1]);
        // Заход экономики исполняется только у бота (`crate::ai::run`), значит
        // и надбавка цены (N-K62) действует только здесь.
        w.player_mut(0).bot = true;
        w.set_resources(0, [10_000; crate::class::NUM_RESOURCES]);
        w
    }

    /// Мир с ОДНИМ зданием роли `role` и заданной ценой — под тесты надбавки.
    fn priced_world(role: u8, price: [i64; crate::class::NUM_RESOURCES]) -> crate::world::World {
        let nation = data::nation::build(0);
        let sid = nation
            .members
            .iter()
            .skip(1)
            .find(|m| m.airole == role)
            .expect("роль есть у Австрии")
            .sid
            .clone();
        let mut c = crate::building::BuildingClass::simple(
            &sid,
            1000,
            crate::building::Footprint::rect(2, 2),
        );
        c.price = price;
        let mut w = crate::world::World::new(1, crate::map::Map::open(32, 32), Vec::new());
        w.building_classes = vec![c];
        w.start_match(&[0, 1]);
        w.player_mut(0).bot = true;
        w
    }

    /// Проходит ли гейт `_ai_TryUnit` у бота с такой казной.
    fn bot_wants(
        w: &mut crate::world::World,
        role: u8,
        bank: [i64; crate::class::NUM_RESOURCES],
    ) -> bool {
        w.set_resources(0, bank);
        let roles = super::role_table(w, 0);
        let st = empty_enum();
        let mut ideas = Vec::new();
        super::try_building(w, 0, &roles, &st, &mut ideas, role, 1);
        !ideas.is_empty()
    }

    /// N-K62: `_unit_CanApplyCountCostByID` прибавляет боту +25 золота
    /// (unit.script:5707-5708). Стойла (600 золота) он закладывает на 25 позже.
    #[test]
    fn bot_needs_twenty_five_gold_over_the_price() {
        let mut price = [0i64; crate::class::NUM_RESOURCES];
        price[crate::economy::RES_GOLD as usize] = 600;
        let mut w = priced_world(ai_role::STABLE, price);
        let mut bank = [0i64; crate::class::NUM_RESOURCES];
        bank[crate::economy::RES_GOLD as usize] = 600;
        assert!(
            !bot_wants(&mut w, ai_role::STABLE, bank),
            "ровной цены боту мало"
        );
        bank[crate::economy::RES_GOLD as usize] = 624;
        assert!(!bot_wants(&mut w, ai_role::STABLE, bank), "и 624 мало");
        bank[crate::economy::RES_GOLD as usize] = 625;
        assert!(bot_wants(&mut w, ai_role::STABLE, bank), "600 + 25 — можно");
    }

    /// Надбавка по еде — +300, и только если еда в цене ЕСТЬ
    /// (`if (food>0)`, unit.script:5705).
    #[test]
    fn bot_needs_three_hundred_food_over_the_price() {
        let mut price = [0i64; crate::class::NUM_RESOURCES];
        price[crate::economy::RES_FOOD as usize] = 100;
        let mut w = priced_world(ai_role::MILL, price);
        let mut bank = [0i64; crate::class::NUM_RESOURCES];
        bank[crate::economy::RES_FOOD as usize] = 399;
        assert!(!bot_wants(&mut w, ai_role::MILL, bank), "399 еды мало");
        bank[crate::economy::RES_FOOD as usize] = 400;
        assert!(bot_wants(&mut w, ai_role::MILL, bank), "100 + 300 — можно");
    }

    /// Нулевые строки цены надбавки НЕ получают: у ратуши еда и золото нулевые,
    /// поэтому её бот закладывает ровно по цене (спека §8).
    #[test]
    fn zero_lines_of_the_price_get_no_margin() {
        let mut price = [0i64; crate::class::NUM_RESOURCES];
        price[crate::economy::RES_WOOD as usize] = 400;
        price[crate::economy::RES_STONE as usize] = 200;
        let mut w = priced_world(ai_role::CENTER, price);
        let mut bank = [0i64; crate::class::NUM_RESOURCES];
        bank[crate::economy::RES_WOOD as usize] = 400;
        bank[crate::economy::RES_STONE as usize] = 200;
        assert!(
            bot_wants(&mut w, ai_role::CENTER, bank),
            "ратуша идёт по голой цене"
        );
    }

    /// Человека надбавка не касается — гейт `gPlayer[plInd].bai`
    /// (unit.script:5703).
    #[test]
    fn a_human_pays_the_bare_price() {
        let mut price = [0i64; crate::class::NUM_RESOURCES];
        price[crate::economy::RES_GOLD as usize] = 600;
        let mut w = priced_world(ai_role::STABLE, price);
        w.player_mut(0).bot = false;
        let mut bank = [0i64; crate::class::NUM_RESOURCES];
        bank[crate::economy::RES_GOLD as usize] = 600;
        w.set_resources(0, bank);
        assert!(w.can_apply_cost(0, &price), "человеку хватает ровной цены");
        w.player_mut(0).bot = true;
        assert!(!w.can_apply_cost(0, &price), "боту той же казны мало");
    }

    /// Сцена под порядок `milllist`: две ДОСТРОЕННЫЕ мельницы — старая в
    /// (10,10) и новая в (60,10), — у каждой своё поле, и четверо свободных
    /// крестьян.
    fn two_mills_world() -> crate::world::World {
        let mut c = crate::scenario::m1_classes()[0].clone();
        c.usage = crate::class::USAGE_PEASANT;
        c.weapon = None;
        let mut m = crate::building::BuildingClass::simple(
            &data::nation::mill_sid(0),
            1000,
            crate::building::Footprint::rect(2, 2),
        );
        m.price = [0; crate::class::NUM_RESOURCES];
        let mut w = crate::world::World::new(6, crate::map::Map::open(96, 96), vec![c]);
        w.building_classes = vec![m];
        w.start_match(&[0, 1]);
        w.player_mut(0).bot = true;
        w.player_mut(0).ai.center_found = true;
        w.player_mut(0).ai.center = V2::new(px(20), px(20));
        w.set_resources(0, [10_000; crate::class::NUM_RESOURCES]);
        for i in 0..4i64 {
            w.spawn(0, 0, V2::new(px(20 + i), px(20)));
        }
        for x in [10i64, 60] {
            let id =
                crate::construction::construct_at(&mut w, 0, 0, V2::new(px(x), px(10)), &[], true)
                    .expect("мельница встала");
            w.buildings[id.index as usize].built = true;
            // Поле у этой мельницы: одно на каждую, радиус сбора 30
            // (`EAI:731`), между мельницами 50 — множества не пересекаются.
            push_ore(&mut w, super::RES_FOOD, V2::new(px(x + 2), px(10)));
        }
        have_stood(&mut w);
        w
    }

    /// `EAI:1668` + `EAI:719`: поля бот сеет вокруг мельницы с НАИБОЛЬШИМ
    /// индексом объекта — самой новой, а не самой старой.
    #[test]
    fn food_goes_to_the_newest_mill() {
        let mut w = two_mills_world();
        let st = super::enumerate(&w, 0);
        super::gain_resources_by_peasants(
            &mut w,
            0,
            st,
            super::ResBalance {
                food: 4,
                wood: 0,
                stone: 0,
            },
        );
        // Цель приказа добычи — ТОЧКА: `order_gather` кладёт позицию узла в
        // `point`, а сам `node` оставляет пустым.
        let targets: Vec<Fx> = w
            .units
            .iter()
            .filter_map(|u| match u.order {
                super::Order::Gather { point, .. } => Some(point.x),
                _ => None,
            })
            .collect();
        assert_eq!(targets.len(), 4, "все четверо получили приказ");
        assert!(
            targets.iter().all(|x| *x == px(62)),
            "поле новой мельницы, а не старой (12): {targets:?}"
        );
    }

    // ---- апгрейды башен (кирпич N-K54) -----------------------------------

    /// Мир под башни: бот Австрии заданной сложности, ДОСТРОЕННЫЕ артдепо
    /// (требование `ausart` у `eurtow.*`) и `towers` башен, настоящая таблица
    /// апгрейдов.
    fn tower_world(difficulty: i8, towers: i64) -> crate::world::World {
        let nation = data::nation::build(0);
        let sid = |role: u8| {
            nation
                .members
                .iter()
                .skip(1)
                .find(|m| m.airole == role)
                .expect("роль есть у Австрии")
                .sid
                .clone()
        };
        let mut classes: Vec<crate::building::BuildingClass> = [ai_role::TOWER, ai_role::ARTDEPO]
            .iter()
            .map(|r| {
                let mut c = crate::building::BuildingClass::simple(
                    &sid(*r),
                    1000,
                    crate::building::Footprint::rect(2, 2),
                );
                c.price = [0; crate::class::NUM_RESOURCES];
                c
            })
            .collect();
        classes.sort_by(|a, b| a.sid.cmp(&b.sid));
        let mut w = crate::world::World::new(2, crate::map::Map::open(64, 64), Vec::new());
        w.building_classes = classes;
        w.upgrade_defs = crate::classgen::build_upgrades(&w.building_classes, &[]);
        w.start_match(&[0, 1]);
        w.player_mut(0).bot = true;
        w.set_player_difficulty(0, difficulty);
        w.set_resources(0, [100_000; crate::class::NUM_RESOURCES]);
        let art = w
            .building_classes
            .iter()
            .position(|c| c.sid == sid(ai_role::ARTDEPO))
            .expect("класс артдепо") as u16;
        let tow = w
            .building_classes
            .iter()
            .position(|c| c.sid == sid(ai_role::TOWER))
            .expect("класс башни") as u16;
        let id =
            crate::construction::construct_at(&mut w, 0, art, V2::new(px(10), px(10)), &[], true)
                .expect("артдепо встало");
        w.buildings[id.index as usize].built = true;
        for i in 0..towers {
            let id = crate::construction::construct_at(
                &mut w,
                0,
                tow,
                V2::new(px(20 + i * 5), px(20)),
                &[],
                true,
            )
            .expect("башня встала");
            w.buildings[id.index as usize].built = true;
        }
        w
    }

    /// Индекс здания-башни номер `n` (нулевой — артдепо).
    fn tower_at(n: usize) -> usize {
        n + 1
    }

    /// sid апгрейда, который сейчас качает башня.
    fn ordered_upgrade(w: &crate::world::World, bi: usize) -> Option<String> {
        w.buildings[bi]
            .upgrade
            .map(|o| w.upgrade_defs[o.def as usize].sid.clone())
    }

    /// `_ai_UpgradeIsDoneById(plind, cid, gc_ai_upg_stone200)` — отметить
    /// апгрейд нации сделанным (`EAI:3660`).
    fn mark_stone200(w: &mut crate::world::World) {
        let sid = crate::ai_upg::ai_upgrade_sid(0, crate::ai_upg::upg::STONE200);
        w.player_mut(0).done.push(sid);
    }

    /// Заход апгрейда башен с окружением, как в [`super::pass`].
    fn towers_pass(w: &mut crate::world::World) {
        let st = super::enumerate(w, 0);
        super::progress_towers_upgrades(w, 0, &st.towers);
    }

    /// Довести заказанный апгрейд до конца (`_unit_MakeUpgrade` + готово).
    fn finish_upgrade(w: &mut crate::world::World, bi: usize) {
        let def = w.buildings[bi].upgrade.expect("апгрейд заказан").def;
        w.buildings[bi].upgrade = None;
        crate::upgrade::apply(w, Some(bi), 0, def);
    }

    /// `EAI:3662-3677`: бот заказывает башне СЛЕДУЮЩИЙ уровень — `eurtow.1`
    /// при `upglevel = 0` (`_ai_GetTowerUpgradeName`, `ai.script:177-182`).
    #[test]
    fn a_tower_gets_its_next_level() {
        let mut w = tower_world(2, 1);
        mark_stone200(&mut w);
        towers_pass(&mut w);
        assert_eq!(
            ordered_upgrade(&w, tower_at(0)).as_deref(),
            Some("eurtow.1"),
            "заказан первый уровень"
        );
    }

    /// `EAI:3652-3659`: потолок по сложности. Сцена стои́т РЯДОМ с границей:
    /// на «Лёгком» потолок 2, поэтому башня первого уровня ещё качается, а
    /// второго — уже нет.
    #[test]
    fn the_difficulty_caps_the_tower_level() {
        let mut w = tower_world(0, 1);
        mark_stone200(&mut w);
        let t = tower_at(0);
        towers_pass(&mut w);
        finish_upgrade(&mut w, t);
        assert_eq!(w.buildings[t].upg_level, 1, "первый уровень сделан");
        towers_pass(&mut w);
        assert_eq!(
            ordered_upgrade(&w, t).as_deref(),
            Some("eurtow.2"),
            "1 < 2 — второй уровень заказан"
        );
        finish_upgrade(&mut w, t);
        assert_eq!(w.buildings[t].upg_level, 2);
        towers_pass(&mut w);
        assert_eq!(ordered_upgrade(&w, t), None, "2 = потолок «Лёгкого»");
    }

    /// `EAI:3660-3661`: без `stone200` потолок падает до 2 при ЛЮБОЙ
    /// сложности. Сцена рядом с границей: «Невозможный» (потолок 5) без
    /// апгрейда нации ведёт себя как «Лёгкий».
    #[test]
    fn without_stone200_the_ceiling_drops_to_two() {
        let mut w = tower_world(4, 1);
        let t = tower_at(0);
        towers_pass(&mut w);
        finish_upgrade(&mut w, t);
        towers_pass(&mut w);
        finish_upgrade(&mut w, t);
        assert_eq!(w.buildings[t].upg_level, 2, "два уровня взяты");
        towers_pass(&mut w);
        assert_eq!(ordered_upgrade(&w, t), None, "третий не дают без stone200");
        // А с ним — дают: потолок «Невозможного» 5.
        mark_stone200(&mut w);
        towers_pass(&mut w);
        assert_eq!(
            ordered_upgrade(&w, t).as_deref(),
            Some("eurtow.3"),
            "с stone200 потолок 5"
        );
    }

    /// `EAI:3649`: башня, которая уже что-то качает, пропускается — второй
    /// заказ ей не делают и денег второй раз не списывают.
    #[test]
    fn a_busy_tower_is_left_alone() {
        let mut w = tower_world(2, 1);
        mark_stone200(&mut w);
        let t = tower_at(0);
        towers_pass(&mut w);
        let after_first = w.resources(0);
        towers_pass(&mut w);
        assert_eq!(
            ordered_upgrade(&w, t).as_deref(),
            Some("eurtow.1"),
            "тот же апгрейд"
        );
        assert_eq!(w.resources(0), after_first, "второй раз не платим");
    }

    /// `EAI:1712` + `EAI:3645`: список башен набирается нисходящим проходом, а
    /// читается с начала — значит при нехватке казны уровень достаётся башне с
    /// НАИБОЛЬШИМ индексом объекта, самой новой.
    #[test]
    fn the_newest_tower_is_upgraded_first() {
        let mut w = tower_world(2, 2);
        mark_stone200(&mut w);
        // Ровно на ОДИН апгрейд: 250 золота цены плюс надбавка бота
        // (+500 еды, +25 золота, `unit.script:5774-5778`).
        let mut bank = [0i64; crate::class::NUM_RESOURCES];
        bank[crate::economy::RES_FOOD as usize] = 500;
        bank[crate::economy::RES_GOLD as usize] = 275;
        w.set_resources(0, bank);
        towers_pass(&mut w);
        assert_eq!(
            ordered_upgrade(&w, tower_at(1)).as_deref(),
            Some("eurtow.1"),
            "уровень ушёл ВТОРОЙ башне"
        );
        assert_eq!(ordered_upgrade(&w, tower_at(0)), None, "первой не хватило");
    }

    // ---- ремонт зданий (кирпич N-K53) ------------------------------------

    /// Мир под ремонт: бот с центром в (20,20), ДОСТРОЕННОЕ ПОБИТОЕ здание
    /// роли `role` в точке `at` и `peasants` своих крестьян на дереве в точке
    /// `crowd`.
    fn repair_world(role: u8, at: V2, crowd: V2, peasants: i64) -> crate::world::World {
        repair_world_sized(role, at, crowd, peasants, 4)
    }

    /// То же с заданной стороной квадратного следа: точек строителя ровно
    /// `2*side` ([`crate::building::calc_builder_points`]), а от них считается
    /// наряд `EAI:3728`.
    fn repair_world_sized(
        role: u8,
        at: V2,
        crowd: V2,
        peasants: i64,
        side: u16,
    ) -> crate::world::World {
        let nation = data::nation::build(0);
        let sid = nation
            .members
            .iter()
            .skip(1)
            .find(|m| m.airole == role)
            .expect("роль есть у Австрии")
            .sid
            .clone();
        let mut bc = crate::building::BuildingClass::simple(
            &sid,
            1000,
            crate::building::Footprint::rect(side, side),
        );
        bc.price = [0; crate::class::NUM_RESOURCES];
        let mut uc = crate::scenario::m1_classes()[0].clone();
        uc.usage = crate::class::USAGE_PEASANT;
        uc.weapon = None;
        let mut w = crate::world::World::new(8, crate::map::Map::open(256, 256), vec![uc]);
        w.building_classes = vec![bc];
        w.start_match(&[0, 1]);
        w.player_mut(0).bot = true;
        w.player_mut(0).ai.center_found = true;
        w.player_mut(0).ai.center = V2::new(px(20), px(20));
        w.set_resources(0, [10_000; crate::class::NUM_RESOURCES]);
        let id =
            crate::construction::construct_at(&mut w, 0, 0, at, &[], true).expect("здание встало");
        let bi = id.index as usize;
        w.buildings[bi].built = true;
        // Побито ровно на один hp — гейт `hp < maxhp` (`EAI:1718`) строгий.
        w.buildings[bi].hp = w.building_classes[0].maxhp - 1;
        // Крестьяне на ДЕРЕВЕ: приказ выдаётся через настоящий узел, иначе
        // фильтр `orders[0] = gainres` не сработает.
        push_ore(&mut w, super::RES_WOOD, crowd);
        let node = crate::world::NodeId {
            index: (w.nodes.len() - 1) as u32,
            generation: 0,
        };
        let mut ids = Vec::new();
        for i in 0..peasants {
            let u = w.spawn(0, 0, V2::new(crowd.x + px(i % 4), crowd.y + px(i / 4)));
            ids.push(u);
        }
        w.order_gather(&ids, node, true);
        w
    }

    /// Сколько крестьян получили приказ РЕМОНТА (`Order::Build` с `repair`).
    fn on_repair(w: &crate::world::World) -> usize {
        w.units
            .iter()
            .filter(|u| matches!(u.order, super::Order::Build { repair: true, .. }))
            .count()
    }

    /// Заход ремонта с окружением, как в [`super::pass`].
    fn repair(w: &mut crate::world::World) {
        let st = super::enumerate(w, 0);
        super::repair_houses(w, 0, &st.damaged);
    }

    /// `EAI:3728` + `EAI:3745`: наряд `max(5, builderCount div 3)`, а останов
    /// «набрано БОЛЬШЕ наряда» стои́т ПОСЛЕ добавления — значит уходит на
    /// одного больше. У следа 4×4 точек строителя восемь, `8 div 3 = 2`, то
    /// есть работает нижняя граница 5, и посылается ШЕСТЕРО.
    #[test]
    fn repair_takes_one_more_than_the_order() {
        let mut w = repair_world(
            ai_role::MILL,
            V2::new(px(20), px(20)),
            V2::new(px(24), px(24)),
            9,
        );
        assert_eq!(
            w.building_classes[0].builder_points.len(),
            8,
            "точек строителя у следа 4x4 — восемь"
        );
        repair(&mut w);
        assert_eq!(on_repair(&w), 6, "наряд 5, перебор на одного");
    }

    /// Вторая половина `Max` из `EAI:3728`: у БОЛЬШОГО здания наряд задаёт
    /// `builderCount div 3`, а не пятёрка. След 9×9 — 18 точек, `18 div 3 = 6`,
    /// значит уходит СЕМЕРО (шесть плюс перебор).
    #[test]
    fn a_big_building_asks_a_third_of_its_points() {
        let mut w = repair_world_sized(
            ai_role::MILL,
            V2::new(px(20), px(20)),
            V2::new(px(30), px(30)),
            9,
            9,
        );
        assert_eq!(w.building_classes[0].builder_points.len(), 18);
        repair(&mut w);
        assert_eq!(on_repair(&w), 7, "наряд 6, перебор на одного");
    }

    /// `EAI:3742-3743`: берутся ТОЛЬКО свои крестьяне на дереве и камне —
    /// едоков и отрядных ремонт не трогает.
    #[test]
    fn only_wood_and_stone_peasants_are_taken() {
        let mut w = repair_world(
            ai_role::MILL,
            V2::new(px(20), px(20)),
            V2::new(px(24), px(24)),
            2,
        );
        // Ещё двое рядом, но на ЕДЕ, и один на дереве в отряде.
        push_ore(&mut w, super::RES_FOOD, V2::new(px(25), px(25)));
        let food = crate::world::NodeId {
            index: (w.nodes.len() - 1) as u32,
            generation: 0,
        };
        let mut eaters = Vec::new();
        for i in 0..2i64 {
            eaters.push(w.spawn(0, 0, V2::new(px(25 + i), px(25))));
        }
        w.order_gather(&eaters, food, true);
        let squaded = w.spawn(0, 0, V2::new(px(23), px(23)));
        let wood = crate::world::NodeId {
            index: 0,
            generation: 0,
        };
        w.order_gather(&[squaded], wood, true);
        w.unit_mut(squaded).expect("юнит жив").squad = Some(0);
        repair(&mut w);
        assert_eq!(on_repair(&w), 2, "только двое дровосеков");
    }

    /// `EAI:3712`: дальше `max_repair_dist = 150` от центра бот не чинит,
    /// сравнение СТРОГОЕ. Сцена стои́т РЯДОМ с границей: 149 чинится, 150 нет.
    #[test]
    fn the_far_building_is_left_broken() {
        let mut near = repair_world(
            ai_role::MILL,
            V2::new(px(169), px(20)),
            V2::new(px(172), px(24)),
            9,
        );
        repair(&mut near);
        assert_eq!(on_repair(&near), 6, "149 тайлов — чиним");

        let mut far = repair_world(
            ai_role::MILL,
            V2::new(px(170), px(20)),
            V2::new(px(173), px(24)),
            9,
        );
        repair(&mut far);
        assert_eq!(on_repair(&far), 0, "ровно 150 — уже нет");
    }

    /// `EAI:3720-3729`: уже работающие вычитаются из наряда, и при
    /// `reqCount <= 0` заход по зданию заканчивается. Сцена рядом с границей:
    /// пятеро уже чинят — никого не зовём, четверо — зовём двоих (наряд 1 плюс
    /// перебор).
    #[test]
    fn peasants_already_at_work_shrink_the_order() {
        for (busy, want) in [(4usize, 2usize), (5, 0)] {
            let mut w = repair_world(
                ai_role::MILL,
                V2::new(px(20), px(20)),
                V2::new(px(24), px(24)),
                9,
            );
            let site = crate::building::BuildingId {
                index: 0,
                generation: w.buildings[0].generation,
            };
            let workers: Vec<crate::world::UnitId> = (0..busy)
                .map(|i| crate::world::UnitId {
                    index: i as u32,
                    generation: w.units[i].generation,
                })
                .collect();
            crate::construction::order_units_to_repair(&mut w, site, &workers, true);
            let before = on_repair(&w);
            assert_eq!(before, busy, "сцена: столько уже чинит");
            repair(&mut w);
            assert_eq!(
                on_repair(&w) - before,
                want,
                "добрано при {busy} работающих"
            );
        }
    }

    /// `EAI:3749-3775`: если у здания никого не нашлось, тем же фильтром ищут
    /// в радиусе 25 вокруг ЦЕНТРА бота.
    #[test]
    fn the_center_is_the_second_place_to_look() {
        // Здание в 100 тайлах от центра, крестьяне — у центра.
        let mut w = repair_world(
            ai_role::MILL,
            V2::new(px(120), px(20)),
            V2::new(px(22), px(22)),
            9,
        );
        repair(&mut w);
        assert_eq!(on_repair(&w), 6, "второй заход добрал крестьян у центра");
    }

    /// `EAI:1716`: роль «дом» в `damagedBuildings` не попадает вовсе —
    /// побитый дом бот не чинит.
    #[test]
    fn a_house_never_gets_into_the_damaged_list() {
        let mut w = repair_world(
            ai_role::HOUSE,
            V2::new(px(20), px(20)),
            V2::new(px(24), px(24)),
            9,
        );
        let st = super::enumerate(&w, 0);
        assert!(st.damaged.is_empty(), "дом не попал в список");
        repair(&mut w);
        assert_eq!(on_repair(&w), 0, "и никто его не чинит");
    }

    // ---- раскладка крестьян по ресурсам (кирпич N-K36) -------------------

    /// Крестьяне ПРОСТОЯЛИ дольше порога `standtime > 0.5` (`EAI:1697`):
    /// свежий `spawn` даёт ноль, а сцены ниже зовут [`super::enumerate`]
    /// напрямую, без тиков мира.
    fn have_stood(w: &mut crate::world::World) {
        for u in w.units.iter_mut() {
            u.stand_time = super::FREE_STAND_TICKS + 1;
        }
    }

    /// Мир под раскладку: бот с центром в (20,20), `count` СВОБОДНЫХ
    /// крестьян и по шесть деревьев и камней в разных ячейках res-grid рядом
    /// (гейт ячейки `woodcount+stonecount > 4`, `EAI:856`).
    fn split_world(count: i64) -> crate::world::World {
        let mut c = crate::scenario::m1_classes()[0].clone();
        c.usage = crate::class::USAGE_PEASANT;
        c.weapon = None;
        let mut w = crate::world::World::new(4, crate::map::Map::open(64, 64), vec![c]);
        w.start_match(&[0, 1]);
        w.player_mut(0).bot = true;
        w.player_mut(0).ai.center_found = true;
        w.player_mut(0).ai.center = V2::new(px(20), px(20));
        for i in 0..count {
            w.spawn(0, 0, V2::new(px(20 + i % 4), px(20 + i / 4)));
        }
        for k in 0..6i64 {
            push_ore(
                &mut w,
                super::RES_WOOD,
                V2::new(px(28 + k % 3), px(20 + k / 3)),
            );
            push_ore(
                &mut w,
                super::RES_STONE,
                V2::new(px(12 + k % 3), px(20 + k / 3)),
            );
        }
        have_stood(&mut w);
        w
    }

    /// Сколько юнитов получили приказ добычи вида `kind`.
    fn on_res(w: &crate::world::World, kind: u8) -> usize {
        w.units
            .iter()
            .filter(|u| matches!(u.order, super::Order::Gather { kind: k, .. } if k == kind))
            .count()
    }

    /// Раскладка без строки еды: `food = 0` и `onFood = 0` закрывают ветку
    /// `EAI:975`, дальше работают только пропорции.
    fn split(w: &mut crate::world::World, wood: i64, stone: i64) {
        let st = super::enumerate(w, 0);
        super::gain_resources_by_peasants(
            w,
            0,
            st,
            super::ResBalance {
                food: 0,
                wood,
                stone,
            },
        );
    }

    /// `EAI:981-986`: цель считается от ОБЩЕГО числа рук (работающие плюс
    /// свободные), а не от одних свободных. Десять свободных при 60/40 — это
    /// шесть на дерево и четверо на камень, хвоста не остаётся.
    #[test]
    fn proportions_split_the_free_hands() {
        let mut w = split_world(10);
        split(&mut w, 60, 40);
        assert_eq!(on_res(&w, super::RES_WOOD), 6, "60 % от десяти рук");
        assert_eq!(on_res(&w, super::RES_STONE), 4, "40 % от десяти рук");
    }

    /// `EAI:984`, `EAI:986`: за заход в каждую ветку уходит не больше ДЕСЯТИ,
    /// а остаток добирает хвост `EAI:987-988` — ещё двое на дерево.
    #[test]
    fn each_branch_takes_at_most_ten() {
        let mut w = split_world(30);
        split(&mut w, 60, 40);
        // newWood = 18 -> 10, newStone = 12 -> 10, остаток 10 -> хвост 2.
        assert_eq!(
            on_res(&w, super::RES_WOOD),
            12,
            "10 по пропорции + 2 хвостом"
        );
        assert_eq!(on_res(&w, super::RES_STONE), 10, "потолок ветки камня");
    }

    /// `EAI:983-986`: вычитается УЖЕ работающий на этом ресурсе (`onWood`,
    /// `onStone`), поэтому добираются только недостающие руки.
    #[test]
    fn hands_already_working_count_toward_the_target() {
        let mut w = split_world(5);
        let mut st = super::enumerate(&w, 0);
        // Пятеро уже на дереве: hands = 5+0+5 = 10, newWood = 6, newStone = 4.
        st.on_wood = 5;
        super::gain_resources_by_peasants(
            &mut w,
            0,
            st,
            super::ResBalance {
                food: 0,
                wood: 60,
                stone: 40,
            },
        );
        assert_eq!(
            on_res(&w, super::RES_WOOD),
            1,
            "до цели 6 не хватало одного"
        );
        assert_eq!(
            on_res(&w, super::RES_STONE),
            4,
            "остальные четверо на камень"
        );
    }

    /// Ветка не срабатывает, когда цель уже достигнута: сравнение СТРОГОЕ
    /// (`newWood > onWood`, `EAI:983`). Сцена стои́т РЯДОМ с границей: при
    /// `onWood = 6` цель равна шести и дерево не трогается, при `onWood = 5`
    /// (тест выше) — трогается.
    #[test]
    fn a_reached_target_adds_nobody() {
        let mut w = split_world(4);
        let mut st = super::enumerate(&w, 0);
        // hands = 6+0+4 = 10, newWood = 6 = onWood, newStone = 4.
        st.on_wood = 6;
        super::gain_resources_by_peasants(
            &mut w,
            0,
            st,
            super::ResBalance {
                food: 0,
                wood: 60,
                stone: 40,
            },
        );
        assert_eq!(on_res(&w, super::RES_WOOD), 0, "цель по дереву закрыта");
        assert_eq!(on_res(&w, super::RES_STONE), 4, "все четверо на камень");
    }

    /// Нулевая таблица (до эры дерева, `EAI:1953`) оставляет только хвост
    /// `EAI:987-988` — ровно двое на дерево, как было до кирпича N-K36.
    #[test]
    fn a_zero_table_leaves_only_the_tail_of_two() {
        let mut w = split_world(10);
        split(&mut w, 0, 0);
        assert_eq!(on_res(&w, super::RES_WOOD), 2, "хвост «ещё остались»");
        assert_eq!(
            on_res(&w, super::RES_STONE),
            0,
            "камня в нулевой таблице нет"
        );
    }

    /// Порядок `freepeasant` (`EAI:1668` + `EAI:955`): работу получают
    /// крестьяне с НАИБОЛЬШИМ индексом объекта.
    #[test]
    fn the_last_peasants_are_the_first_to_be_sent() {
        let mut w = split_world(10);
        split(&mut w, 0, 0); // только хвост: ровно двое
        let busy: Vec<usize> = w
            .units
            .iter()
            .enumerate()
            .filter(|(_, u)| matches!(u.order, super::Order::Gather { .. }))
            .map(|(i, _)| i)
            .collect();
        assert_eq!(busy, vec![8, 9], "взяты двое последних, а не первых");
    }

    /// Пропорции дерева и камня по нациям (`EAI:1960-1983`): Европе 60/40,
    /// Украине 80/20, Руси 75/25, Турции и Алжиру 50/50 на «Нормальных» и
    /// 75/25 на «Тысячах».
    #[test]
    fn wood_stone_proportions_follow_the_nation() {
        let mut w = house_world();
        let st = empty_enum();
        w.player_mut(0).ai.era = super::ERA_WOOD;
        let prop = |w: &crate::world::World, st: &super::Enum| {
            let b = super::resbalance(w, 0, st);
            (b.wood, b.stone)
        };
        assert_eq!(prop(&w, &st), (60, 40), "Австрия — Европа");
        w.player_mut(0).nation = super::CID_UKR;
        assert_eq!(prop(&w, &st), (80, 20), "Украина");
        w.player_mut(0).nation = super::CID_RUS;
        assert_eq!(prop(&w, &st), (75, 25), "Русь");
        w.player_mut(0).nation = super::CID_TUR;
        assert_eq!(prop(&w, &st), (75, 25), "Турция на «Тысячах»");
        let o = crate::start::MapOptions {
            resource_start: crate::start::RESOURCE_START_NORMAL,
            ..w.map_options()
        };
        w.set_map_options(o);
        assert_eq!(prop(&w, &st), (50, 50), "Турция на «Нормальных»");
    }

    /// `EAI:1984-1988`: у Руси с ЧЕТЫРЬМЯ казармами XVII перекос в дерево
    /// снимается. Сцена стои́т рядом с границей — три казармы её не дают.
    #[test]
    fn russia_evens_out_at_four_barracks() {
        let mut w = house_world();
        w.player_mut(0).ai.era = super::ERA_WOOD;
        w.player_mut(0).nation = super::CID_RUS;
        let mut st = empty_enum();
        st.roles[ai_role::BA17 as usize] = 3;
        let b = super::resbalance(&w, 0, &st);
        assert_eq!((b.wood, b.stone), (75, 25), "трёх казарм мало");
        st.roles[ai_role::BA17 as usize] = 4;
        let b = super::resbalance(&w, 0, &st);
        assert_eq!((b.wood, b.stone), (60, 40), "четыре — поровну");
    }

    /// `EAI:2044-2049`: три ратуши и две казармы XVII дают 50/50 НЕЗАВИСИМО
    /// от числа крестьян — гейт `peacount > 150` (`EAI:2046`) стои́т только
    /// над строкой еды.
    #[test]
    fn three_centers_split_evenly_whatever_the_headcount() {
        let mut w = house_world();
        w.player_mut(0).ai.era = super::ERA_WOOD;
        let mut st = empty_enum();
        st.roles[ai_role::CENTER as usize] = 3;
        st.roles[ai_role::BA17 as usize] = 2;
        st.roles[ai_role::PEASANT as usize] = 10;
        let b = super::resbalance(&w, 0, &st);
        assert_eq!((b.wood, b.stone), (50, 50), "пропорции без гейта по числу");
        assert_eq!(b.food, 16, "а еда — по таблице, гейт 150 не пройден");
        st.roles[ai_role::PEASANT as usize] = 151;
        assert_eq!(super::resbalance(&w, 0, &st).food, 65, "за границей — 65");
    }

    /// `EAI:2076-2081`: «Миллионы» переписывают строку целиком — 60/15/25.
    /// Сумма пропорций НЕ 100, и это оригинал, а не опечатка переноса.
    #[test]
    fn millions_rewrite_the_whole_row() {
        let mut w = house_world();
        w.player_mut(0).ai.era = super::ERA_WOOD;
        let o = crate::start::MapOptions {
            resource_start: crate::start::RESOURCE_START_MILLIONS,
            ..w.map_options()
        };
        w.set_map_options(o);
        let mut st = empty_enum();
        st.roles[ai_role::PEASANT as usize] = 10;
        let b = super::resbalance(&w, 0, &st);
        assert_eq!((b.food, b.wood, b.stone), (60, 15, 25));
    }

    /// Пустой снимок `_ai_EnumUnits` — тестам лестницы хватает счётчиков.
    fn empty_enum() -> super::Enum {
        super::Enum {
            peasants: Vec::new(),
            free: Vec::new(),
            roles: [0; 55],
            towers: Vec::new(),
            damaged: Vec::new(),
            mills: Vec::new(),
            stores: Vec::new(),
            on_food: 0,
            on_wood: 0,
            on_stone: 0,
        }
    }

    /// Занятая стройплощадка ([`crate::ai::Project`]) без котлована.
    fn push_project(w: &mut crate::world::World, class: u16, role: u8) {
        w.player_mut(0).ai.projects.push(super::Project {
            class,
            role,
            near: V2::ZERO,
            site: None,
            min_peasants: 0,
            max_peasants: 0,
            peasants_called: false,
            called: 0,
            attempts: 0,
            max_try_dist: -1,
        });
    }

    /// `EAI:2935-2943`: у Украины каскад свой — два порога и ДВА запроса
    /// подряд, а не `else if`.
    #[test]
    fn ukraine_artdepo_cascade_is_its_own() {
        let case = |iron: i64, have: i32| {
            let mut l = Ladder {
                cid: CID_UKR,
                iron,
                ..Default::default()
            };
            l.counts[ai_role::ARTDEPO as usize] = have;
            asked(&l, ai_role::ARTDEPO)
        };
        assert!(case(50_000, 1).is_empty(), "нужно два депо");
        assert!(case(8_200, 2).is_empty(), "ровно 8200 — не «> 8200»");
        assert_eq!(case(8_201, 2), vec![3]);
        assert_eq!(case(10_001, 2), vec![3, 4], "оба порога сразу");
        assert_eq!(
            case(300_000, 7),
            vec![3, 4],
            "богатая Украина выше 4 депо не идёт"
        );
    }
}
