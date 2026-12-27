//! Типы сущностей мира: идентификаторы юнита и объекта ресурса, цель
//! (`Target`), стойка, приказ (`Order`), сам `Unit` и транзиентный `Scratch`.

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct UnitId {
    pub index: u32,
    pub generation: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct NodeId {
    pub index: u32,
    pub generation: u32,
}

impl NodeId {
    /// «Цели нет» — нулевой хэндл оригинала (`itrghnd = 0`,
    /// `unit.script:5546`; проверка `if trgHnd = 0`, `miscext.script:291`).
    /// Приказ добычи ЦЕЛИ НЕ НЕСЁТ: её каждый крестьянин выбирает сам, каждый
    /// тик (`docs/spec/wood-stone-gathering.md` §3.3-3.4).
    ///
    /// Индекс заведомо вне массива, поэтому [`World::node`] и любой
    /// `nodes.get(index)` (в том числе на стороне клиента) дают `None`.
    pub const NONE: NodeId = NodeId {
        index: u32::MAX,
        generation: u32::MAX,
    };

    /// Цели нет (`trg = 0`).
    pub fn is_none(self) -> bool {
        self.index == u32::MAX
    }
}

/// Боевая цель — юнит ИЛИ здание.
///
/// В оригинале и то и другое — `TObj` с одним хэндлом, поэтому `orders[0].
/// info.trg`, `TProj.trg` и `_misc_DoDamage` не различают их вовсе; разница
/// живёт в `objprop.bbuilding` и в материале (`_unit_CanKill`,
/// unit.script:193-198). У нас юниты и здания лежат в разных массивах, значит
/// общий тип цели приходится завести явно.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Target {
    Unit(UnitId),
    Building(BuildingId),
}

impl From<UnitId> for Target {
    fn from(id: UnitId) -> Self {
        Target::Unit(id)
    }
}

impl From<BuildingId> for Target {
    fn from(id: BuildingId) -> Self {
        Target::Building(id)
    }
}

impl Target {
    pub fn unit(self) -> Option<UnitId> {
        match self {
            Target::Unit(id) => Some(id),
            Target::Building(_) => None,
        }
    }

    pub fn building(self) -> Option<BuildingId> {
        match self {
            Target::Building(id) => Some(id),
            Target::Unit(_) => None,
        }
    }
}

/// СТОЙКА юнита — устойчивый режим поведения, который ставит игрок
/// (`docs/spec/orders.md` §8, `docs/spec/search-enemy.md` §5-6). В оригинале
/// это РАЗНЫЕ сущности (guard — приказ `gc_obj_order_type_guard = 18`, runaway —
/// режим приказа Move `gc_obj_order_move_mode_runaway = 2`), но у обоих
/// наблюдаемое следствие — «как юнит держится относительно врага», поэтому в
/// ядре они сведены в одно поле-стойку по решению владельца (пакет
/// «Долги-Ядро-1», разбор — `docs/design/m5-region-gate.md`).
///
/// Осознанное расхождение: у оригинала runaway — АВТОМАТИЧЕСКИЙ (любой
/// не-hold стрелок отходит, когда враг ближе `minattackradius`,
/// `unit.script:7364-7368`, `8150-8153`). Автоматический отход переписал бы
/// траектории ВСЕХ боевых голденов (мушкетёр отступал бы при сближении на 7.5
/// тайла). Здесь runaway — СТОЙКА, которую ставит игрок: голдены её не ставят,
/// значит их отпечаток не меняется, а поведение отхода наблюдаемо там, где его
/// включили. `patrol` не заводится вовсе — он недостижим игроку в поставке C3
/// (кнопка закомментирована, хоткея нет, `search-enemy.md` §1 п. 5).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Stance {
    /// Обычное поведение — как до пакета: ищет и преследует в полном радиусе.
    #[default]
    Normal,
    /// `gc_obj_order_type_guard` (`dmscript.global:648`, хоткей `G`): рукопашник
    /// держится у своего места — ищет цель в `min(searchradius, 2.5)`
    /// (`gc_gameplay_meleeguardmaxsearchdist`, `unit.script:5473-5474`) и
    /// преследует не дальше `2.5·1.5 = 3.75` тайла (`unit.script:8085-8086`).
    /// На стрелка (`minattackradius >= 3.5`) кэпы не действуют — гейт
    /// `minattackradius < 3.5` в обоих местах.
    Guard,
    /// `gc_obj_order_move_mode_runaway` (`dmscript.global:657`): юнит ОТХОДИТ от
    /// ближайшего врага, оказавшегося ближе `minattackradius`
    /// (`_unit_DoRunAway`, `unit.script:7184-7239`) — так мортира
    /// (`minattackradius` ≈ 23.4 тайла) кайтит рукопашников. Цель при этом не
    /// приобретается и не обстреливается: отход блокирует поиск
    /// (`bNotRunAway`, `u/nothing.inc:262`) и не переводит оружие в руки
    /// (`miscext.script:629`).
    Runaway,
}

/// Приказ юнита — `TOrder` оригинала (`dmscript.global:1693-1702`).
/// Слот №0 живёт в [`Unit::order`], очередь — в [`Unit::queue`];
/// правила вставки и снятия — [`crate::orders`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Order {
    /// `gc_obj_order_type_none` (`dmscript.global:630`) — пустой слот.
    Idle,
    /// Движение к точке; attack — attack-move (вступать в бой по пути);
    /// arrived — юнит встал: дошёл сам или упёрся в уже дошедших соседей
    /// с той же целью (crowd-arrival).
    Move {
        /// Личное место юнита в раскладке приказа. При непроходимости
        /// места движение может заменить его ближайшей свободной точкой.
        goal: V2,
        /// Общая точка приказа — ключ flow field и crowd-arrival.
        field: V2,
        /// Место выдано в составе свободной группы. У служебного Move
        /// после замены заблокированной цели тоже бывает goal != field.
        loose_slot: bool,
        attack: bool,
        arrived: bool,
        /// `TOrderInfo.dir` — НАПРАВЛЕНИЕ ФРОНТА приказа
        /// (`dmscript.global:1683`, вычисление — `_unit_OrderMove`,
        /// `unit.script:4409-4423`). У оригинала это знаковый угол в
        /// ГРАДУСАХ от оси +X (`dir = −atan2(dirZ, dirX)·180/π`), у нас —
        /// тот же угол единичным вектором: `atan2` в Q32.32 нам не нужен, а
        /// вектор — ровно то, что `VectorRotateY((1,0,0), dir)` из угла и
        /// восстанавливает (`unit.script:10991-10995`).
        ///
        /// Применяется ОДИН РАЗ — при завершении приказа: дойдя до точки,
        /// юнит доворачивается на этот фронт (`onendpointreached.inc:19`,
        /// `_unit_NeedTurn`, `unit.script:7484-7509`), пока расхождение
        /// больше `EpsilonAngle = 10°` (`objects/ref/refunit.prop:192`).
        dir: V2,
        /// `info.progress = gc_obj_order_move_mode_landing` (= 3,
        /// `dmscript.global:658`) — ВЫСАДКА: паром идёт к берегу и по
        /// приходе (после доворота на `dir`) опускает аппарель
        /// (`_unit_CheckTransportOpenTrap`, unit.script:11798-11819). Режим
        /// выбирает клиент по геометрии клика (`onmousedown.inc:826-846`,
        /// спека naval.md §6.6) и шлёт [`crate::Command::Landing`]. У всех,
        /// кроме транспорта, флаг ничего не значит: гейт `transport > 0`
        /// стои́т в самой проверке (`:11802`). Снимается в момент, когда
        /// аппарель пошла вниз, — чтобы стоящий в слоте 0 исполненный Move
        /// не открывал её заново каждый тик (кирпич N-K81b).
        #[serde(default)]
        landing: bool,
        /// `info.progress = gc_obj_order_move_mode_runaway` (= 2,
        /// `dmscript.global:657`) — ОТХОД. У живого игрока такой приказ не
        /// выдаётся; его ставит сам корабль, оказавшийся не на воде
        /// («уплыть на воду», `unit.inc/nothing.inc:578`, [`crate::naval`]).
        /// Единственное наблюдаемое: старт приказа НЕ трогает тег оружия —
        /// ветка `runaway` в диспетчере закомментирована
        /// (`miscext.script:628-629`), тогда как `default` ставит
        /// `weapon_none` (`:622-623`); видно клиенту как `walk` против
        /// `walk0`. Долг N-K81 §5, закрыт кирпичом N-K81b.
        #[serde(default)]
        runaway: bool,
    },
    /// `gc_obj_order_type_attackobj` (`dmscript.global:632`) — атаковать
    /// КОНКРЕТНУЮ цель. `lock` = `info.progress = gc_obj_order_attack_mode_
    /// locktarget` (`dmscript.global:653`), приказ игрока всегда шлёт его
    /// истинным (`player.script:1415`, `1417`).
    ///
    /// Разница принципиальная (`docs/spec/orders.md` §6.1): lock-цель
    /// преследуется БЕЗ предела дистанции (`allowChaseTarget := (dist <=
    /// searchradius) or bLockTarget`, `unit.script:8088`) и не меняется на
    /// более удобную по дороге (`nothing.inc:200-201`).
    Attack { target: Target, lock: bool },
    /// Добыча ресурса (`gc_obj_order_type_gainres`, dmscript.global:633):
    /// ходка «к объекту → удары до полной ноши → к складу → сдача».
    /// Логика — `economy::run`, реверс и константы — crates/sim/src/economy.rs.
    Gather {
        /// ТЕКУЩАЯ цель — не часть приказа, а его рабочее поле (`order.trg`,
        /// `miscext.script:291-300`). [`NodeId::NONE`] = цели нет, крестьянин
        /// выберет её сам на ближайшем тике.
        node: NodeId,
        /// Точка приказа (`order.x/y`, `unit.script:5546-5547`) — центр
        /// поиска цели, когда её нет. Именно она (а не хэндл дерева) и
        /// приезжает в приказ от клика.
        point: V2,
        /// Вид ресурса приказа (`order.restype`, `unit.script:5548`).
        /// Цель ищется ТОЛЬКО этого вида.
        kind: u8,
        phase: GatherPhase,
        /// Тиков до следующего удара.
        cooldown: u16,
        /// Куда идти сейчас (объект ресурса либо подход к складу).
        goal: V2,
        /// Юнит на месте (бьёт или ждёт очереди) — движение его не двигает.
        stop: bool,
        /// Юнит в `attlist` цели, то есть бьёт прямо сейчас
        /// (`unit.script:9869-9873`). До этого он лишь «приписан» (`stolist`).
        hitting: bool,
        /// `TObj.standtime` в тиках (`settagstates.inc:77-78`): сколько юнит
        /// стоит у цели, не начав бить. Растит радиус пере-поиска
        /// (`unit.script:9822-9826`) и через 59 с снимает приказ (`:9831`).
        stand: u16,
    },
    /// Идти внутрь шахты (`gc_obj_order_type_gotomine = 13`,
    /// dmscript.global:643): дойти до последней точки выхода, пройти КОРИДОР
    /// ВХОДА сквозь контур здания и спрятаться внутрь.
    /// Логика — `mine::run`, реверс — crates/sim/src/mine.rs.
    GoInside {
        target: crate::building::BuildingId,
        /// `TObj.trgHnd` для этой цели (ontagstates.inc:697–706).
        /// None до старта движения, затем Some(своя и достроена на старте).
        #[serde(default)]
        entry_latched: Option<bool>,
        /// Точка входа = ПОСЛЕДНЯЯ `ExitPoints` здания
        /// (`_unit_GetAbsLastExitPoint`, miscext.script:371).
        goal: V2,
        /// Индекс СЛЕДУЮЩЕЙ точки коридора входа. Коридор идёт по
        /// `ExitPoints` в ОБРАТНОМ порядке, от предпоследней к нулевой
        /// (`progress/progress.inc/nothing.inc:201-217` дописывает их в хвост
        /// трека), поэтому индекс убывает. [`crate::mine::NO_CORRIDOR`] —
        /// коридор ещё не начат: юнит идёт к [`Self::GoInside::goal`] обычным
        /// движением и играбелен.
        ///
        /// Пока индекс не [`crate::mine::NO_CORRIDOR`], юнит в
        /// `gc_statetag_essential_birth` (`miscext.script:406-407`) — ровно
        /// как новорождённый в коридоре ВЫХОДА: [`Unit::is_playable`] на нём
        /// ложна, он не выбирается, не участвует в бою и не слушает игрока
        /// (`units/unit.inc/ontagstates.inc:888-902`).
        #[serde(default = "crate::mine::no_corridor")]
        index: u8,
    },
    /// Стройка здания (`gc_obj_order_type_build`, dmscript.global:634):
    /// «дойти до своей точки строителя → встать → бить молотком».
    /// Логика — `construction::run`, реверс и константы —
    /// crates/sim/src/construction.rs.
    Build {
        target: crate::building::BuildingId,
        /// Индекс точки строителя в классе здания (её и держит крестьянин,
        /// пока строит: `_unit_OrderBuild`, unit.script:9345-9350).
        point: u16,
        /// Мировая позиция этой точки — цель движения.
        goal: V2,
        /// Шестнадцатых тика до следующего удара (период 137/16 тика,
        /// см. `construction::HIT_PERIOD_16`).
        cooldown: u16,
        /// Крестьянин дошёл и бьёт (движение его не двигает).
        working: bool,
        /// РЕМОНТ достроенного здания (`gc_obj_order_type_repair`) вместо
        /// стройки: та же машина, но удар даёт плоские `gc_gameplay_repairhp`
        /// = 20 hp и БЕСПЛАТНО (спека `building-combat.md` §8). `false` —
        /// обычная стройка недостроя.
        #[serde(default)]
        repair: bool,
    },
    /// `gc_obj_order_type_attackpoint = 6` (`dmscript.global:636`) — **обстрел
    /// точки местности** (хоткей `R`, `hotkeys.cfg:120-123`). Приказ несёт
    /// ТОЛЬКО точку: у оригинала она кладётся в `info.dx/dy`, а не в `x/y`
    /// (`_unit_OrderAttackPoint`, `unit.script:5266-5269`), цели (`info.trg`)
    /// у приказа нет вовсе, и STO обнуляется на каждом заходе диспетчера
    /// (`miscext.script:352-355`).
    ///
    /// Кому выдаётся — [`World::order_attack_point`]; как исполняется —
    /// `_unit_TryAttackPoint` (`unit.script:7514-7765`), у нас
    /// [`crate::combat`] (выбор ствола, доворот, выстрел) и
    /// [`crate::movement`] (подход на дальность). Приказ БЕССРОЧНЫЙ: пушка
    /// молотит по точке, пока приказ не снимут одним из трёх условий
    /// оригинала — «не атаковать» (`:7754-7757`), ствола под дистанцию нет
    /// (`:7740-7746`) или включённый после приказа hold при негодной
    /// дистанции (`:7605-7613`).
    ///
    /// Парного `gc_obj_order_type_continueattackpoint = 7` у нас нет: в
    /// поставке он МЁРТВ — единственное упоминание в отладочной таблице имён
    /// (`misc.script:1233`), см. `docs/spec/revision-lib-vs-sim.md` §5.3.
    AttackPoint { point: V2 },
    /// `gc_obj_order_type_guard = 18` (`dmscript.global:648`) — **ОХРАНА
    /// объекта** (хоткей `G` → режим `guardmode`, ЛКМ по не-врагу,
    /// `onmousedown.inc:392-402`). Приказ несёт ТОЛЬКО цель: `_unit_OrderGuard`
    /// кладёт `trgHnd` и ни одной координаты (`unit.script:5608-5615`).
    ///
    /// Кому выдаётся и лимит «2 ближайших» — [`crate::guard::recipients`];
    /// как исполняется (две дистанционные ветки, гистерезис точки, снос
    /// приказа при исчезновении цели) — [`crate::guard::run`]; влияние на
    /// поиск и погоню рукопашника — [`crate::combat`].
    ///
    /// **`goal` и `moving` — рабочие поля приказа, а не часть приказа
    /// игрока.** У оригинала это состояние объекта в движке: целевая точка
    /// пути (STP, `_unit_SetSTP`) и тег `gc_statetag_move_idle`. Диспетчер
    /// охраны читает оба (`miscext.script:527-538`, `:558-565`), значит они —
    /// состояние симуляции и живут в [`World`] со снапшотом.
    Guard {
        target: Target,
        /// STP охранника — точка, к которой он идёт (`_unit_SetSTP(hnd, rfx,
        /// rfy)`, `miscext.script:541`, `:568`). Смысл имеет только при
        /// `moving = true`.
        goal: V2,
        /// «Идёт к точке» — инверсия `gc_statetag_move_idle`
        /// (`miscext.script:527-529`, `:558-560`). При выдаче приказа `false`:
        /// свежий охранник считается стоящим и точку получает на первом же
        /// тике сопровождения.
        moving: bool,
    },
    /// `gc_obj_order_type_leavebuilding = 16` (`dmscript.global:646`) — **выход из
    /// ворот**: коридор, которым новорождённый юнит выбирается из контура
    /// своего здания наружу. Реверс и разбор — [`crate::birth`], спека
    /// `docs/spec/unit-birth-exit.md`.
    ///
    /// Приказ ставится ПЕРВЫМ, впереди рали-Move или добычи, и снимается сам,
    /// когда юнит прошёл последнюю точку выхода. Пока он текущий, юнит
    /// «рождается» (`gc_statetag_essential_birth`): не выбирается, не
    /// участвует в бою и в поиске целей, не слушает игрока
    /// ([`Unit::is_playable`] на нём ложна) — и все прочие фазы тика его
    /// молча пропускают, потому что ни одна из них этот вариант не разбирает.
    ///
    /// Вариант добавлен В КОНЕЦ перечисления: индексы прежних вариантов в
    /// bincode-снапшоте не должны поехать.
    LeaveBuilding {
        /// Здание, из которого юнит выходит (аналог `STO` оригинала,
        /// `unit.script:4441`). Нужен коридору: точки лежат смещениями от
        /// центра здания, а не мировыми координатами. Здание снесли —
        /// см. [`crate::birth`] §5.3.
        building: crate::building::BuildingId,
        /// Индекс СЛЕДУЮЩЕЙ точки выхода, к которой идёт юнит
        /// (`GetGameObjectTrackPointCurrentPointIndex`,
        /// `miscext.script:466`). [`u8::MAX`] — путь ещё не посчитан: юнит
        /// стоит в ПОСЛЕДНЕЙ точке выхода и невидим (`visual_hide`,
        /// `player.script:3502`). Первый же заход [`crate::birth::run`]
        /// телепортирует его в точку 0 внутрь контура и показывает.
        index: u8,
        /// Тиков без движения. Порог антизависания — 20 тиков (1 с),
        /// `unit.inc/nothing.inc:149`: коридор перекрыт намертво, юнит
        /// выпускается «как есть».
        stand: u8,
    },
    /// `gc_obj_order_type_gototransport = 14` (`dmscript.global:644`) —
    /// **посадка на паром**: дойти до конца аппарели, пройти по ней внутрь и
    /// спрятаться в списке `inside` (`_misc_DoProgressOrders`, ветка
    /// `gototransport`, miscext.script:361-430). Тот же приказ, что
    /// [`Order::GoInside`], но цель — ЮНИТ, и коридор входа идёт по его
    /// `ExitPoints` (`objcustom.cfg:26628-26639`) с поворотом на курс парома.
    /// Логика — [`crate::transport`]. Вариант приписан В КОНЕЦ: порядок —
    /// дискриминант bincode (кирпич N-K81b).
    GoTransport {
        target: UnitId,
        /// Конец аппарели в момент выдачи приказа
        /// (`_unit_GetAbsLastExitPoint`, miscext.script:371): к нему юнит идёт
        /// обычным движением. Паром отчалил — рампа поднята, приказ снимается
        /// (`:415-428`), точка не пересчитывается.
        goal: V2,
        /// Индекс СЛЕДУЮЩЕЙ точки коридора входа (по `ExitPoints` парома в
        /// обратном порядке, `progress/progress.inc/nothing.inc:201-217`);
        /// [`crate::mine::NO_CORRIDOR`] — коридор не начат, юнит играбелен.
        /// В коридоре юнит в `essential_birth` (`miscext.script:406-407`) и
        /// ТОНЕТ, если паром поднял аппарель, а под ногами вода
        /// (`:422-423`).
        index: u8,
    },
    /// `gc_obj_order_type_exitunits = 20` (`dmscript.global:650`) — приказ
    /// САМОМУ ТРАНСПОРТУ выпустить `amount` юнитов
    /// (`_unit_OrderExitUnit`, unit.script:4499-4539; исполнение —
    /// `_unit_TryExitUnits`, `:12168-12190`): по одному за раз, элемент 0
    /// списка `inside`, пауза `exitMaxDelay` между выпусками; пустой список
    /// снимает приказ. Ставится ПЕРВЫМ (`bDoFirst = True`), повторные вызовы
    /// наращивают `amount`. У зданий (шахта) тот же приказ живёт полем
    /// `Building::exit_amount` — здесь он в очереди, как у оригинала, потому
    /// что у юнита очередь есть.
    ExitUnits { amount: u16 },
    /// Коридор выхода по аппарели ПАРОМА (`_unit_OrderLeave`,
    /// unit.script:4427-4457): у оригинала это тот же
    /// `gc_obj_order_type_leavebuilding = 16` (`:4455`, `dmscript.global:646`),
    /// а `gc_obj_order_type_leavetransport = 15` (`:645`) в скриптах только
    /// разбирается той же веткой диспетчера (`miscext.script:431`, `:827`) и
    /// не присваивается нигде — отдельный вариант у нас не ради него, а
    /// ради цели-юнита. Юнит появляется в
    /// точке 0 (центр парома), идёт к последней (конец аппарели) и там
    /// становится обычным. Пока идёт — `essential_birth`: не играбелен, не
    /// выбирается, не воюет ([`Unit::is_playable`]). Паром поднял аппарель,
    /// а юнит ещё над водой — тонет (`miscext.script:478-486`).
    LeaveTransport {
        ferry: UnitId,
        /// Индекс СЛЕДУЮЩЕЙ точки выхода; [`u8::MAX`] — путь ещё не начат
        /// (юнит только что вынут из списка, стои́т в конце аппарели и
        /// невидим, как у зданий — [`Order::LeaveBuilding`]).
        index: u8,
    },
    /// `gc_obj_order_type_fishing = 9` (dmscript.global:639).
    Fishing {
        /// Точка лова или точка воды верфи. При неудачном поиске лодка стоит.
        goal: Option<V2>,
        /// STO на обратном пути (unit.script:11895–11926).
        port: Option<BuildingId>,
        /// Доля еды из `orders[0].info.progress` в тысячных (unit.script:12113–12117).
        remainder: u16,
        /// Угол при выдаче приказа (unit.script:4391–4404).
        angle: Fx,
    },
    /// `performupgrade` в общей очереди юнита. Прогресс хранится в самом
    /// приказе и сохраняется при сдвиге (unit.script:6069, miscext.script:73-96).
    PerformUpgrade(crate::UpgradeOrder),
}

/// Наведение корабля при самопоиске (nothing.inc:289–307).
/// Наличие записи означает `inBattle`. Позиция фиксируется в момент выбора.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtTarget {
    /// `artHnd` — отсутствует при обстреле точки.
    pub target: Option<Target>,
    /// `artX/artY`.
    pub pos: V2,
    /// `artDistFactor`: 1 для башни, 1/2 для прочих целей.
    pub distance_factor: Fx,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unit {
    pub generation: u32,
    pub alive: bool,
    pub owner: u8,
    /// Нация при рождении: от производителя либо игрока (unit.inc/initial.inc:207–224).
    /// При захвате меняется только владелец (miscext.script:915–919).
    pub cid: u8,
    /// Индекс в World::classes.
    pub class: u16,
    pub pos: V2,
    pub hp: i32,
    /// `TObj.attackdelay` (`dmscript.global:1737`) в тиках — ПАУЗА СТВОЛА,
    /// поставленная состоявшимся ударом (`_unit_ApplyAttackPause`,
    /// `unit.script:10788`, величина — `objbase.weapon[i].pause`). Утекает
    /// игровым временем, а не кадрами анимации (`attackdelay := attackdelay -
    /// deltatime`, `units/unit.inc/nothing.inc:87-92`), поэтому идёт
    /// ПАРАЛЛЕЛЬНО клипу входа в атаку ([`Unit::clip_ticks`]), а не следом за
    /// ним (кирпич N-K138). Сюда же ложатся штрафные паузы отказа —
    /// `MaxFloat(attackdelay, …)` (`unit.script:7701`, `:8188`, `:8209`,
    /// `:8280`, `miscext.script:1039`).
    ///
    /// Поле ОДНО на юнита, как и в оригинале: `attackdelay = Float`, а не
    /// массив по стволам. Удар другим стволом затирает остаток паузы
    /// прежнего — так и задумано движком.
    ///
    /// Разрешение на удар — `bAttackPauseOk := melee or (attackdelay = 0)`
    /// (`unit.script:8181`): РУКОПАШНЫЙ ствол паузу не спрашивает вовсе, его
    /// темп задаёт цикл анимации ([`Unit::clip_ticks`], кирпич N-K29).
    pub cooldown: u16,
    /// Тиков до конца ТЕКУЩЕГО КЛИПА анимации, в котором удара нет (кирпич
    /// N-K138). Три источника:
    ///
    /// * замах `prepare{N}` — вход в атаку из безоружного состояния
    ///   (кирпич N-K30, [`crate::class::WeaponClass::windup_ticks`]);
    /// * переход `trans{M}{N}` — вход со сменой ствола (кирпич N-K90,
    ///   [`crate::class::WeaponClass::swap_ticks`]);
    /// * цикл `attack{N}` РУКОПАШНОГО ствола: он и есть период ударов, потому
    ///   что `melee` обходит паузу (`unit.script:8181`), а
    ///   [`crate::class::WeaponClass::pause_ticks`] у такого ствола посчитан
    ///   как длина цикла (`classgen::anim_pause_ticks`, кирпич N-K29).
    ///
    /// Счётчик отдельный от [`Unit::cooldown`] именно затем, чтобы клип и
    /// пауза НЕ СКЛАДЫВАЛИСЬ: оба тикают вниз каждый тик, а удар разрешён,
    /// когда `clip_ticks = 0` И пауза пройдена (или ствол рукопашный). Отсюда
    /// «мушкетёр XVIII века, выстреливший и получивший врага в штыковую
    /// дистанцию, колет через 6 тиков `trans10`, а не через остаток
    /// перезарядки плюс 6» (спека `weapon-swap.md` §3.5, §8 п. 8).
    ///
    /// При обычной смерти цели клип доигрывается. При прерывании действия
    /// (unit.script:4773, miscext.script:306–315, orders-interruptions.md §7)
    /// незавершённый замах отменяется, цикл состоявшегося удара сохраняется.
    #[serde(default)]
    pub clip_ticks: u16,
    /// Текущий ненулевой `clip_ticks` удерживает темп уже состоявшегося
    /// рукопашного удара. Проектный признак N-K151, §7: при переходе `trans`
    /// тоже может быть ненулевой `cooldown` от предыдущего выстрела или
    /// штрафа, поэтому по одному остатку паузы фазу клипа не определить.
    #[serde(default)]
    pub clip_after_strike: bool,
    /// Счётчик СОСТОЯВШИХСЯ ударов (кирпич N-C136, круг 2) — растёт РОВНО в
    /// двух местах: [`crate::combat::shoot`] (обстрел цели, попадание любым
    /// стволом, включая рукопашный — там урон мгновенный) и
    /// [`crate::combat::shoot_point`] (обстрел точки), и больше нигде.
    ///
    /// [`Unit::cooldown`] на это не годится: пять веток штрафа
    /// (`refuse_shot`, здание/помеха на линии огня в `attack_point`, нехватка
    /// золота у `bturnoff`-стволов, нехватка боеприпаса, `blockshot` при
    /// захвате — `combat/fire.rs`, `capture.rs`) поднимают его же константой
    /// `.max(…)` БЕЗ единого выстрела, и клиент, ловивший «удар» ростом
    /// `cooldown` (`client/src/logic/anim.rs`), путал штрафную паузу с
    /// реальным ударом — юнит переигрывал замах, не ударив. Поле растёт
    /// `wrapping_add(1)`: клиенту нужно только «отличается от прошлого
    /// кадра», не абсолютное значение.
    #[serde(default)]
    pub strike_seq: u16,
    /// Приказ №0 — ТЕКУЩИЙ (`TObj.orders[0]`). Его и только его разбирает
    /// диспетчер оригинала (`_misc_DoProgressOrders`, miscext.script:110-662).
    ///
    /// **Писать в поле напрямую можно только для правки `info` ТЕКУЩЕГО
    /// приказа** — так диспетчер оригинала и делает (фаза добычи, кулдаун
    /// молотка, точка подхода). Постановка нового приказа и снятие
    /// исполненного идут через [`crate::orders`]: иначе рвётся инвариант
    /// «`order == Idle` ⇒ [`Unit::queue`] пуста», и очередь молча замирает.
    pub order: Order,
    /// Слоты 1..11 очереди приказов (`TObj.orders[1..11]`,
    /// dmscript.global:1763). Плотная, без дырок; вместе с [`Unit::order`] —
    /// двенадцать слотов `gc_obj_MaxOrderCount` (dmscript.global:113).
    /// Правила вставки, сдвига и снятия — [`crate::orders`].
    #[serde(default)]
    pub queue: Vec<Order>,
    /// Бит i — `TOrder.static` слота i, включая голову (nothing.inc:288).
    #[serde(default)]
    pub(crate) static_orders: u16,
    #[serde(default)]
    pub art_target: Option<ArtTarget>,
    /// Боевая цель (выставляет combat::acquire) — юнит или здание.
    pub chase: Option<Target>,
    /// `TObj.uniqrnd` — КОНСТАНТА экземпляра, разыгранная при рождении
    /// (`obj.uniqrnd := RandomExt`, unit.script:2726). Оригинал использует её
    /// как «личный характер» юнита: сила критического выстрела
    /// `floor(uniqrnd*500)` (miscext2.script:436-437) и разброс предельной
    /// дальности на ходу (unit.script:8020-8022). Значение в [0, 1).
    #[serde(default)]
    pub uniqrnd: Fx,
    /// `gc_statetag_move_walk` — юнит ИДЁТ прямо сейчас. Выставляет
    /// `movement::run` по факту сдвига; читает формула урона (штраф −5 пуле
    /// по движущейся быстрой коннице, miscext2.script:335-337).
    #[serde(default)]
    pub walking: bool,
    /// Последняя принятая точка сухопутного пути. Отличает пустой ответ
    /// на новый запрос от обрыва уже начатого пути (onendpointreached.inc:46–57).
    #[serde(default)]
    pub(crate) track_end: Option<V2>,
    /// `TObj.standtime` — сколько юнит СТОИТ, в тиках с потолком 27
    /// (41 во время ловли для проверки `standtime > 2`, unit.script:12086).
    /// Копится, пока юнит не
    /// шагает, и обнуляется движением.
    ///
    /// Инкремента в скриптах не видно — его делает движок; читают величину
    /// гейты обстрела точки: `radiusmax -= gc_obj_maxattackradiusdisp·uniqrnd`
    /// у только что тронувшегося орудия (`unit.script:7563-7565`) и вторая
    /// половина «держать позицию» `bstandground and (standtime > 0)` (`:7570`).
    /// Считается по [`Unit::walking`], который движение выставляет тем же
    /// предикатом, что тег `gc_statetag_move_walk` оригинала.
    ///
    /// Кроме порога обстрела точки, автоматический отход при слишком близкой
    /// цели сравнивает с 1.3 с строго (`unit.script:8156–8158`,
    /// `dmscript.global:198`). 27 тиков достаточны для всех этих сравнений.
    #[serde(default)]
    pub stand_ticks: u8,
    /// `resamount` переживает смену приказа (unit.script:11951–11954, 12037).
    #[serde(default)]
    pub fish_catch: i64,
    /// Индекс отряда в World::squads.
    pub squad: Option<u16>,
    /// `TObj.bstandground` (dmscript.global:1726) — «держать позицию»: не
    /// приобретать цели, к которым надо идти, не гнаться, не отходить.
    /// Кнопки HUD `unit|standground` / `unit|nostandground`
    /// (hotkeys.cfg:89-94). При рождении **false** (unit.script:2692) и
    /// принудительно снимается любым приказом Move (writemove.inc:120),
    /// атаки, охраны и патруля (player.script:1404, 1412).
    pub stand_ground: bool,
    /// `TObj.bsearchenemy` (dmscript.global:1727) — «атаковать»: искать цели
    /// самостоятельно. Кнопки HUD `unit|enableattack` / `unit|disableattack`
    /// (hotkeys.cfg:113-118). Флаг НЕЗАВИСИМ от [`Unit::stand_ground`]:
    /// вместе они дают четыре кнопки, а не три режима
    /// (showunitcontrol.inc:1475, 1492, 1494, 1495).
    ///
    /// При рождении **true** (unit.script:2693), то есть дефолт юнита —
    /// «свободная позиция + атаковать». Явный приказ игрока «атаковать вот
    /// эту цель» включает его насильно (player.script:1405, 1413).
    #[serde(default = "default_search_enemy")]
    pub search_enemy: bool,
    /// `gc_statetag_weapon_*` (dmscript.global:17-20) — держит ли юнит оружие
    /// В РУКАХ прямо сейчас. Наблюдаемое состояние, от которого зависит
    /// АНИМАЦИЯ: `weapon_none` → `walk`/`idle`, `weapon_0` → `walk0`/`idle0`
    /// (unit.script:10928-10940) — та самая разница «копьё на плече» против
    /// «копьё опущено».
    ///
    /// Ставится в момент ЗАПУСКА приказа, а не по контакту с врагом:
    /// обычный Move даёт `weapon_none` (miscext.script:623), attack-move —
    /// `weapon_0` СРАЗУ (miscext.script:626), приказ `attackobj` — во всех
    /// ветках `_unit_TryAttack` (unit.script:8145 идёт к цели, :8310
    /// доворачивается, :8336 бьёт). Отход тег не трогает (miscext.script:629),
    /// и `_unit_Stop` тоже (unit.script:4773).
    ///
    /// Ядро само по нему не решает НИЧЕГО — это поле для клиента. В [`World`]
    /// оно живёт, потому что состояние клиента не имеет права расходиться у
    /// разных узлов (CLAUDE.md, п. 4).
    #[serde(default)]
    pub weapon_ready: bool,
    /// `TObj.insideofuid` — юнит СИДИТ ВНУТРИ здания (шахты):
    /// `visual_hide`, `PlayableObject = false` (unit.script:3085-3099,
    /// units/building.inc/ontagstates.inc:170-179). Такой юнит невидим, не
    /// выбирается, не двигается, не атакует и не является целью, но
    /// продолжает существовать: он в населении и в счётчиках игрока.
    #[serde(default)]
    pub inside: Option<BuildingId>,
    /// Куда юнит СМОТРИТ — единичный вектор (у оригинала это угол объекта,
    /// `GetGameObjectSTArrowAngleByHandle`). Часть состояния: от него зависит,
    /// может ли орудие выстрелить прямо сейчас (`combat::attack`).
    ///
    /// Заводится вместе с артиллерией (пакет Я3): её поворот к цели идёт
    /// 2.225 °/тик и занимает до 81 тика, то есть НАБЛЮДАЕМ. Разворот всего
    /// остального (пехота 11.125 °/тик) выстрелу у нас пока не мешает —
    /// движение выставляет направление мгновенно; полноценные развороты —
    /// запись `sim.object-direction`.
    #[serde(default = "default_facing")]
    pub facing: V2,
    /// Номер ВЫБРАННОГО ствола в [`crate::UnitClass::slots`] — наш аналог
    /// тега состояния `gc_statetag_weapon_0/1/2` (`unit.script:7918-7922`).
    /// Выбирается [`crate::class::select_weapon`] в фазе `combat::acquire` по
    /// дистанции до цели и материалу цели; движение останавливается на
    /// `range_max` ИМЕННО ЭТОГО ствола (иначе пушка, выбравшая картечь,
    /// стояла бы в 9 тайлах и молчала), удар берёт из него урон, вид, паузу,
    /// разброс, снаряд и расход.
    ///
    /// Состояние, а не производное: между `acquire` и `attack` мир успевает
    /// сдвинуться, и слот обязан пережить снапшот вместе с целью.
    #[serde(default)]
    pub weapon_slot: u8,
    /// Тег группы `weapon` на КОНЕЦ ПРЕДЫДУЩЕГО тика — наш
    /// `GetGameObjectMyPrevStatesTag` (`units/unit.inc/ontagstates.inc:204`,
    /// откуда движок берёт `oldState`, выбирая запись контроллера).
    /// `None` — `gc_statetag_weapon_none`, `Some(n)` — `gc_statetag_weapon_n`
    /// (`dmscript.global:17-20`). Состояния `idle{n}`/`walk{n}` берутся из
    /// него в ветке `iAction = none` (`unit.script:10927-10956`), а
    /// `attack{n}` — в ветке `gc_statetag_action_attack` (`:10878-10883`,
    /// где `weapon_none` и `weapon_0` оба дают `gc_anim_attack0`).
    ///
    /// Нужен ровно затем, зачем он нужен движку: запись перехода в `.acl`
    /// ищется по ПАРЕ (откуда, куда), и части пар в файле нет вовсе. Замах
    /// `prepare{N}` лежит только в записях `attack{N} From idle` и
    /// `From walk` (`animations/acl/infantry.acl:408-441`, `:595-627`) — то
    /// есть при входе ИЗ БЕЗОРУЖНОГО состояния (кирпич N-K31); разбор — в
    /// [`crate::combat::fire`].
    ///
    /// Латчится [`crate::combat::latch_state_tags`] в начале тика, ДО команд:
    /// приказ `attackobj` ставит тег оружия в том же такте, в котором юнит
    /// входит в атаку (`unit.script:8336`), и «предыдущим» обязан остаться
    /// тег ДО приказа.
    #[serde(default)]
    pub prev_weapon_tag: Option<u8>,
    /// НОША — что и сколько юнит несёт в руках ([`crate::economy::Carry`],
    /// `TObj.restype`/`TObj.resamount`). Состояние ЮНИТА, а не приказа
    /// (`unit.script:2687-2688`): бревно переживает и отмену приказа, и
    /// «идти сюда» посреди ходки, и по нему клиент берёт `walkwood`/`idlewood`
    /// (`settagstates.inc:123-131`). Считается в ударах — это и есть счётчик
    /// ходки, который раньше жил в `Order::Gather::hits`.
    #[serde(default)]
    pub carry: crate::economy::Carry,
    /// Тиков до следующей проверки захвата (`TObj.lasttimecheckcapture`,
    /// `units/unit.inc/nothing.inc:510-519`). Период — `gc_unit_TimeCheckCapture`
    /// 1.875 с либо `...Art` 0.475 с плюс личная фаза `uniqrnd`
    /// (dmscript.global:1479-1480). У объектов без `bcapture` не читается.
    #[serde(default)]
    pub capture_timer: u16,
    /// Накопитель кадансa стейт-машины ОБЪЕКТА в МИЛЛИСЕКУНДАХ. Каждый тик
    /// мира прибавляется 50 мс, и на каждом переполнении
    /// [`UnitClass::sm_interval_ms`] объект делает такт (обычный юнит 100 мс =
    /// раз в 2 тика, крестьянин 135 мс, корабль и артиллерия 60 мс). Двигает
    /// его [`crate::cadence::run`], читают [`crate::upkeep`] (голод и бунт —
    /// каждый такт) и гейты `progresstick mod N`.
    ///
    /// При рождении — НОЛЬ (спека `object-state-cadence.md` §7.4, §15.7).
    /// Прежний посев `(index*37) mod interval` подменял отсутствовавший
    /// [`Self::progress_tick`]; с приходом честной фазы такта (N-K64) разброс
    /// живёт там, где он живёт в оригинале, а накопитель обнулён.
    #[serde(default)]
    pub sm_acc: u16,
    /// Сколько тактов стейт-машины объект делает В ЭТОМ тике мира: 0, 1 или 2
    /// (интервал 60-135 мс против нашего тика 50 мс). Выставляет
    /// [`crate::cadence::run`] в начале тика, обнуляет — она же.
    ///
    /// Поле состояния, а не локальная переменная, потому что тело такта у нас
    /// размазано по фазам тика (`docs/design/m1-core.md`), и каждая фаза
    /// обязана знать, сколько тактов ей отработать.
    #[serde(default)]
    pub sm_ticks: u8,
    /// `arg_obj.progresstick` ЮНИТА (`classes.script:37`) — счётчик тактов
    /// стейт-машины самого объекта. Живут на нём гейты `progresstick mod N`:
    /// у нас перенесён `cProgressTestReach = 3` (сверка регионов маршрута,
    /// [`crate::movement`], `units/unit.inc/nothing.inc:537-538`).
    ///
    /// При рождении — `floor(RandomExt*32)` ∈ [0,31] (`unit.script:2707`),
    /// см. [`crate::cadence::birth_phase`]. Инкремент — в конце тика мира
    /// ([`crate::cadence::commit`]), как последний оператор тела такта
    /// (`nothing.inc:588`).
    #[serde(default)]
    pub progress_tick: u32,
    /// СТОЙКА юнита ([`Stance`]) — устойчивый режим боя/отхода, который ставит
    /// игрок командой [`crate::command::Command::SetStance`]. При рождении
    /// [`Stance::Normal`]. В снапшоте и state-hash (часть состояния,
    /// CLAUDE.md п. 4).
    #[serde(default)]
    pub stance: Stance,
    /// Тиков до СЛЕДУЮЩЕГО самостоятельного поиска врага — наш
    /// `TObj.lastsearchenemy` (`units/unit.inc/nothing.inc:171-177`).
    ///
    /// Оригинал хранит момент времени и сравнивает его с `gametime`:
    ///
    /// ```text
    /// searchdeltatime := gametime - lastsearchenemy          // :171
    /// если searchdeltatime < −0.45 и приказ ≤ move, то := 0    // :172–173
    /// if searchdeltatime < 0 then выход из блока поиска       // :174
    /// searchdeltastep := uniqrnd*0.15 + 0.3                   // :176
    /// lastsearchenemy := gametime + searchdeltastep           // :177
    /// ```
    ///
    /// У нас это обратный счётчик в тиках: период —
    /// [`crate::combat::range::search_period_ticks`] (6/8/10 тиков), а фаза
    /// при рождении — бросок `lastsearchenemy := random`
    /// (`units/unit.inc/initial.inc:325`, кирпич N-K126): абсолютный момент
    /// в [0, 1) с (`search_birth_phase` в `world/units.rs`). Остаток больше
    /// 0.45 с обнуляется при проверке только с приказом Idle или Move
    /// (`nothing.inc:170–174`). Стартовые армии из-за этого
    /// начинают самопоиск вразнобой, всё рождённое позже первой секунды
    /// партии ищет на своём первом тике.
    ///
    /// Счётчик свободнобегущий: он тикает независимо от того, открыты ли
    /// гейты поиска, и **в мирное время тоже** — ровно как `lastsearchenemy`,
    /// который переписывается ДО проверки гейтов (`nothing.inc:177` против
    /// `:181`). Иначе за перемирие армия не расфазируется и после его конца
    /// ищет цель одним синхронным тиком.
    ///
    /// Смерть цели переставляет его на полный период (`miscext.script:845`) —
    /// см. [`crate::combat::fix_arg_lists`].
    #[serde(default)]
    pub search_timer: u16,
    /// `TObj.kill` (dmscript.global:1720) — ЛИЧНЫЙ счётчик фрагов юнита.
    ///
    /// Растёт на единицу у БЬЮЩЕГО в тот момент, когда его удар увёл hp цели в
    /// ноль (`_misc_DoDamage`, miscext2.script:463), и обнуляется только при
    /// рождении объекта (`obj.kill := 0`, unit.script:2686) — то есть НЕ при
    /// захвате (`_misc_ChangePlayer` меняет лишь `pl`, miscext.script:917) и НЕ
    /// при апгрейде (апгрейд правит `objbase`, а не `TObj`). Полный список
    /// гейтов — [`crate::stats::add_kill`].
    ///
    /// Ширина: у оригинала `Integer`, у нас `u16` с насыщением
    /// (`docs/spec/revision-lib-vs-sim.md` §7 — «одно поле `u16` на юнита»);
    /// 65535 фрагов одним юнитом недостижимы за партию.
    ///
    /// Ядро по нему не решает НИЧЕГО — поле для панели выделения
    /// (`showunitcontrol.inc:796-802`, иконка `icons.kills`). В [`World`] живёт
    /// потому, что состояние обязано совпадать у всех узлов (CLAUDE.md, п. 4).
    #[serde(default)]
    pub kills: u16,
    /// В КАКОМ ACL-состоянии `attack{N}` юнит стоит: `Some(N)` — петля ударов
    /// стволом N запущена и вход в неё (замах `prepare{N}` либо переход
    /// `trans{M}{N}`) уже отыгран; `None` — юнит вне состояния атаки.
    ///
    /// Вход в атаку из состояния вне атаки в оригинале — ОТДЕЛЬНАЯ запись
    /// контроллера, и удара в ней нет: `Name = attack0, From = idle`
    /// (`animations/acl/infantry.acl:408-441`) состоит из `actTrackPoint`,
    /// одного `actAnimation prepare0` и снова `actTrackPoint`, без единого
    /// `actExecuteState`. Поэтому первый удар отстоит от входа в контакт на
    /// длину замаха ([`crate::class::WeaponClass::windup_ticks`]), а не
    /// приходится на тик захвата цели (кирпич N-K30).
    ///
    /// НОМЕР СТВОЛА в этом поле нужен затем же, зачем движку — `From` записи
    /// перехода: пара `attack0 From attack1` (`:1078-1111`) играет клип
    /// `trans10`, то есть смена ствола ВНУТРИ боя стоит своих тиков
    /// ([`crate::class::WeaponClass::swap_ticks`], кирпич N-K90). Прежний
    /// булев флаг `engaged` этой цены различить не мог: он отвечал «в бою»
    /// на любой ствол. Пока цикл не доигран ([`Unit::clip_ticks`] > 0, а у
    /// стрелка ещё и пауза [`Unit::cooldown`]), поле держит СТАРЫЙ слот — так
    /// же, как оригинал не меняет тег оружия до конца цикла (гейт
    /// `unit.script:7835`).
    ///
    /// Сбрасывается, когда юнит вышел из состояния атаки: пошёл
    /// ([`Unit::walking`] — тег `move_walk`, состояние `walk*`), потерял цель
    /// или вышел из окна дальности. Часть состояния: замах обязан пережить
    /// снапшот, иначе реджойн подарит юниту лишний удар.
    #[serde(default)]
    pub attack_state: Option<u8>,
    /// `TObj.standtime` (dmscript.global:1727) в тиках — сколько юнит стои́т
    /// без дела. Копится в `units/unit.inc/nothing.inc:157-165` и обнуляется
    /// сменой состояния (`settagstates.inc:78`).
    ///
    /// Потребители — решётка простаивающих точки сбора и поиск места
    /// покоя одиночек ([`crate::rally`]): здание разводит очередь новобранцев по клеткам, где
    /// НЕ стоит юнит с `standtime > 3` с. Прочие пороги оригинала
    /// (`standtime` в выборе цели, `unit.script:7570`, и в пере-поиске
    /// ресурса, `:9822`) на это поле пока не переведены — там свои счётчики
    /// внутри приказов.
    #[serde(default)]
    pub stand_time: u16,
    /// `TObj.lasttimebestposition` в тиках (`units/unit.inc/nothing.inc:567`,
    /// `:582`) — сколько осталось до следующего захода «поискать себе лучшее
    /// место». Обратный счётчик, как [`Unit::capture_timer`]; период —
    /// [`crate::naval::find_best_position_ticks`] (3.075 с плюс личная фаза
    /// `uniqrnd`).
    ///
    /// Водная ветка [`crate::naval::run`] ищет воду, сухопутная ветка
    /// [`crate::rally`] ищет место покоя (miscext.script:636–658). При
    /// рождении (`unit.inc/initial.inc:324`) отдельный бросок делается
    /// по-прежнему только водным классам; у остальных фаза берётся из uniqrnd.
    #[serde(default)]
    pub best_pos_timer: u16,
    // ---- десант (кирпич N-K81b, спека naval.md §6) -----------------------
    /// Список `gc_argunit_inside` ТРАНСПОРТА — кто сидит внутри, в порядке
    /// посадки (`_unit_AddInside`, unit.script:3018; изъятие —
    /// `_unit_RemoveFromInside`, `:3036`). Только у класса с
    /// `transport > 0`; у остальных всегда пуст. Юниты в списке живы
    /// (население считает их), но не играбельны ([`Unit::aboard`]).
    #[serde(default)]
    pub passengers: Vec<UnitId>,
    /// `TObj.insideofuid` пассажира — в каком транспорте он спрятан
    /// (`unit.script:3023`). Парный к [`Unit::inside`] (здание): вместе они
    /// дают «спрятан» ([`Unit::is_inside`]).
    #[serde(default)]
    pub aboard: Option<UnitId>,
    /// `TObj.bRally`/`rallyX`/`rallyY` парома — ОПУЩЕННАЯ АППАРЕЛЬ и точка
    /// сбора на её конце (`SetRallyPoint`, `units/unit.inc/setrallypoint.inc`
    /// → `_unit_SetRallyPoint`, unit.script:11750-11760). `Some` — посадка и
    /// выгрузка возможны (`_unit_UnitsCanGoInside`, `:10078`; кнопка
    /// «выгрузить всех», `showunitcontrol.inc:1528`), `None` — аппарель
    /// поднята. Сбрасывается любым приказом движения (`miscext.script:332-336`).
    #[serde(default)]
    pub rally: Option<V2>,
    /// `TObj.exitDelay` в тиках — пауза до следующего выпуска из транспорта
    /// (`_unit_TryExitUnits`, unit.script:12181; убывает каждый такт,
    /// `unit.inc/nothing.inc:167-168`).
    #[serde(default)]
    pub exit_delay: u16,
    /// Отложенный `SetRallyPoint` парома — тиков до того, как аппарель ляжет
    /// на берег (`GameObjectDelayExecuteStateByHandle(goHnd, 'SetRallyPoint',
    /// gc_unit_opentraptime)`, unit.script:11810; `gc_unit_opentraptime =
    /// 1.3` с, dmscript.global:195 → [`crate::transport::OPEN_TRAP_TICKS`]).
    /// Ноль — ничего не отложено. Приказ движения отменяет
    /// (`GameObjectCancelDelayExecuteStateByHandle`, miscext.script:325-326).
    #[serde(default)]
    pub trap_timer: u16,
    /// Уровень индивидуальных улучшений и добавочные места этого суда
    /// (unit.script:2727-2731, player.script:1947-1954).
    pub upg_level: u16,
    pub add_transport: u32,
}

/// Умолчание рождения — угол крена шаблона юнита (`DefaultRollAngle = 0`),
/// то есть взгляд в −Z: спиной к камере. Ровно так стои́т крестьянин,
/// посаженный палитрой редактора (`docs/spec/editor-parity.md` §6.1-6.2).
///
/// Пересчёт крена в направление взгляда — [`crate::rotate::unit_dir_from_roll`]
/// (у меша юнита «лицо» по локальному −Z, а не по +X). Расстановки, у которых
/// оригинал крен задаёт ЯВНО — стартовые 18 крестьян (180°) и наборы 1..13
/// (−90°) — ставят `facing` сами ([`crate::start`]), а не полагаются на это
/// умолчание.
pub(super) fn default_facing() -> V2 {
    crate::rotate::unit_dir_from_roll(0)
}

/// `TObj.bsearchenemy := True` при рождении (unit.script:2693).
fn default_search_enemy() -> bool {
    true
}

impl Unit {
    /// Позиция исследования в очереди, включая отложенное выгрузкой.
    pub fn upgrade_slot(&self) -> Option<usize> {
        (0..crate::orders::len(self))
            .find(|&i| matches!(crate::orders::slot(self, i), Order::PerformUpgrade(_)))
    }

    /// Приказ исследования этого юнита (unit.script:10257-10263).
    pub fn upgrade(&self) -> Option<crate::UpgradeOrder> {
        match crate::orders::slot(self, self.upgrade_slot()?) {
            Order::PerformUpgrade(order) => Some(order),
            _ => None,
        }
    }

    /// Виден и играбелен: не спрятан внутри здания и не РОЖДАЕТСЯ.
    ///
    /// `gc_statetag_essential_none` оригинала — «объект не в рождении и не в
    /// смерти» (`onshortcut.inc:1117`). Пока текущий приказ —
    /// [`Order::LeaveBuilding`], юнит проходит коридор выхода, и оригинал
    /// снимает его со всего сразу: скан-сетка, выбор мышью, кольцо, приказы
    /// игрока, участие в бою (таблица `unit-birth-exit.md` §3.5). Здесь это
    /// один предикат — его и спрашивают полтора десятка фаз тика.
    pub fn is_playable(&self) -> bool {
        self.alive && !self.is_inside() && !self.is_being_born()
    }

    /// Спрятан внутри — в здании ([`Unit::inside`]) либо в транспорте
    /// ([`Unit::aboard`]): `gc_statetag_visual_hide` + список `inside`
    /// носителя (`_unit_DoHideInside`, unit.script:3087-3099). Это
    /// `not bplayable` тика юнита (`nothing.inc:126`).
    pub fn is_inside(&self) -> bool {
        self.inside.is_some() || self.aboard.is_some()
    }

    /// Юнит в коридоре — выхода ИЛИ входа (`gc_statetag_essential_birth`).
    ///
    /// Тег один и тот же на оба коридора, и обработчик у него один
    /// (`units/unit.inc/ontagstates.inc:888-902`): играбельность снята,
    /// радиус пересечения урезан до `0.4` от штатного (`:893`), юнит снят с
    /// выделения (`:898`) и со скан-сетки (`:900`). Выход ставит тег в
    /// `_unit_OrderLeave` (`miscext.script:466-472`), вход — диспетчер
    /// приказа `gotomine`, когда индекс текущей точки трека перевалил за
    /// `tpCount - eCount` (`miscext.script:406-407`).
    pub fn is_being_born(&self) -> bool {
        match self.order {
            Order::LeaveBuilding { .. } | Order::LeaveTransport { .. } => true,
            Order::GoInside { index, .. } | Order::GoTransport { index, .. } => {
                index != crate::mine::NO_CORRIDOR
            }
            _ => false,
        }
    }

    /// Ещё НЕ ПОКАЗАН: путь не посчитан, юнит стоит в наружной точке выхода и
    /// невидим (`visual_hide`, `player.script:3502`). Живёт ровно один тик.
    pub fn is_hidden_at_birth(&self) -> bool {
        matches!(self.order, Order::LeaveBuilding { index, .. } if index == u8::MAX)
    }

    /// `_unit_IsGuard` (`unit.script:3491-3508`) — юнит ОХРАНЯЕТ, если приказ
    /// `guard` стои́т где угодно в очереди, а не только текущим.
    ///
    /// Оригинал идёт по всем двенадцати слотам `orders[0..11]`
    /// (`gc_obj_MaxOrderCount`, `dmscript.global:113`) и ВЫХОДИТ на первом
    /// пустом (`unit.script:3498-3500`) — то есть смотрит только занятую
    /// голову очереди. У нас та же голова: [`Unit::order`] плюс плотная
    /// [`Unit::queue`], а инвариант «`order == Idle` ⇒ очередь пуста»
    /// ([`crate::orders`]) делает ранний выход тождественным простому
    /// перебору.
    ///
    /// Кирпич N-K69: без этого «отложенная охрана» (Shift+G поверх марша)
    /// читалась как «не охраняет» — ступень фильтра выделения
    /// (`onselection.inc`) теряла такого юнита.
    pub fn is_guard(&self) -> bool {
        if matches!(self.order, Order::Idle) {
            return false;
        }
        matches!(self.order, Order::Guard { .. })
            || self.queue.iter().any(|o| matches!(o, Order::Guard { .. }))
    }
}

/// Рабочие буферы. В равенстве миров, снапшоте и хеше участвуют порядок
/// ключей полных полей (M4-S1) и начало выдачи бюджета на следующем тике.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(from = "FlowKeys")]
pub struct Scratch {
    pub(crate) grid: Grid,
    /// Решётка ОКРУЖЕНИЯ (`gResGrid`): та же роль, что у [`Grid`] для юнитов.
    /// Тоже derived: ячейка каждого объекта хранится в нём самом
    /// ([`crate::economy::ResourceNode::grid_cell`]), поэтому пересборка
    /// восстанавливает индекс однозначно — в том числе после снапшота.
    pub(crate) node_grid: crate::grid::NodeGrid,
    /// Скан-сетка `gScanGrid` (ячейка 4 тайла, юниты + здания, маска игроков) —
    /// её спрашивает захват ([`crate::capture`]). Тоже derived: собирается
    /// ЛЕНИВО, только в тик, когда кому-то из захватываемых пришла пора
    /// проверки, поэтому миры без `bcapture`-объектов её не платят.
    pub(crate) scan_grid: crate::grid::ScanGrid,
    pub(crate) flow: FlowCache,
    /// Тот же кэш для ВОДНОЙ проходимости: корабль ходит по своему
    /// квадродереву (`TopologyGetTopologyQuadTree`,
    /// `units/unit.inc/initial.inc:279-285`), и поле одной и той же цели у
    /// него другое. Заводится [`FlowCache::water`]; гасится вместе с
    /// сухопутным ([`crate::World::invalidate_passability_cells`]). Локомоцию поле
    /// объявляет себе само — [`FlowCache::use_water`] в начале фазы движения:
    /// `Scratch` собирается `Default`, а у него она сухопутная.
    pub(crate) flow_water: FlowCache,
    /// Регионы и острова (`sim.topology`) — тоже derived: чистая функция карты,
    /// пересчитывается лениво и инвалидируется вместе с [`FlowCache`].
    pub(crate) topology: crate::topology::Topology,
    /// Граф зон (`sim.topology`, вариант B спеки §12.2) — надстройка над
    /// регионами: тоже derived (чистая функция карты), тоже лениво и гасится
    /// вместе с [`crate::topology::Topology`]. Буферы зон, в отличие от
    /// графа, — состояние ИИ и живут в [`World`].
    pub(crate) zones: crate::zones::ZoneGraph,
    /// Переиспользуемый буфер систем (никаких аллокаций на юнита в тик).
    pub(crate) buf_u32: Vec<u32>,
    /// Тройки (обидчик, жертва, вид оружия) этого тика — контратаки
    /// применяются после фазы смертей (`combat::apply_deaths`). Вид оружия
    /// нужен третьей альтернативе `miscext2.script:484`: занятый ресурсом
    /// отвечает на САБЛЮ и не отвечает на ВЫСТРЕЛ.
    pub(crate) counters: Vec<(Target, UnitId, u8)>,
    /// «Окно самопоиска пришло» по индексу юнита — часы `Unit::search_timer`
    /// тикают отдельным проходом в начале `combat::acquire` (выше мирного
    /// гейта, как `nothing.inc:177` выше `:181`), а решение читается уже в
    /// основном цикле. Буфер переиспользуется, чтобы не аллоцировать на тик.
    pub(crate) search_due: Vec<bool>,
    /// N-P11: пары контактов по диапазонам индексов. После фазы пусты.
    #[cfg(feature = "sim-par")]
    pub(crate) contacts: Vec<Vec<(u32, u32)>>,
    /// Решётка окружения СОБРАНА ПОД ЭТОТ СПИСОК нод: пока флаг стои́т,
    /// пересборка в тике пропускается. Деревья валятся редко, а проход по
    /// сорока тысячам нод каждый тик — чистая трата (`perf-plan.md` §6.4).
    /// Флаг гасят [`World::touch_nodes`] (рождение и удаление объекта) и
    /// расхождение длины списка — на случай, если ноды подложили прямо в
    /// `World::nodes` мимо API.
    pub(crate) node_grid_built: bool,
    /// Длина `World::nodes` в момент сборки решётки — вторая половина того же
    /// сторожа.
    pub(crate) node_grid_len: usize,
    /// Буферы занятости объектов ресурса ([`crate::economy`]): раньше две
    /// `Vec` размером во ВСЕ ноды заводились заново каждый тик. Живут здесь и
    /// переиспользуются; чистится по списку тронутых, поэтому цена стала
    /// O(добытчики) вместо O(ноды).
    pub(crate) occ_sto: Vec<u16>,
    pub(crate) occ_att: Vec<u16>,
    pub(crate) occ_touched: Vec<u32>,
    /// Индексы юнитов с приказом добычи и индексы складов — оба буфера
    /// набиваются ОДИН РАЗ в начале фазы экономики (кирпич N-P7). Первый
    /// избавил фазу от второго прохода по всем юнитам, второй — от обхода
    /// всех зданий на каждого несущего ношу крестьянина
    /// (`gPlayer[pl].lists.storehouses`, unit.script:9585-9587). Оба
    /// переиспользуются между тиками только как ПАМЯТЬ: содержимое
    /// пересобирается заново, поэтому мир из снапшота и копия наблюдателя
    /// отвечают то же самое.
    pub(crate) gatherers: Vec<u32>,
    pub(crate) stores: Vec<u32>,
    /// Счётчики живых юнитов по игроку (`gPlayer[pl].counter.farmused` и
    /// `artcount[ind]` оригинала, unit.script:3816-3833). Держатся дельтой на
    /// рождении, смерти и смене хозяина; в снапшот не идут и в state-hash не
    /// входят — при `valid = false` каждый запрос честно считает проходом,
    /// поэтому копия мира без `Scratch` ([`World::view_clone`]) и мир из
    /// снапшота отвечают то же самое, только медленнее.
    pub(crate) counts: PlayerCounts,
    /// Индексы юнитов и зданий, которым в этом тике МЕНЯЛИ hp, — список
    /// кандидатов на смерть для [`crate::combat::apply_deaths`] (кирпич N-P9).
    /// Раньше фаза смертей искала павших ПОЛНЫМ проходом по всем юнитам и всем
    /// зданиям, и делала это трижды за тик (`attack`, `projectile`,
    /// `building_combat`). Оригинал так не делает вовсе: `_misc_DoDamage`
    /// доводит объект до смерти прямо на месте попадания
    /// (`miscext2.script:519-530`: `if (TObj(pobj2).hp<=0) then …
    /// GameObjectExecuteStateByHandle(trgHnd, 'OnDeath')`), то есть список
    /// павших у него — это список попаданий.
    ///
    /// Список — НАДМНОЖЕСТВО павших: в нём бывают и выжившие, и уже убитые, и
    /// переиспользованные слоты. Отбор один и тот же — `alive && hp <= 0`,
    /// поэтому ответ побитово тот же, что у полного прохода.
    pub(crate) hurt_units: Vec<u32>,
    pub(crate) hurt_buildings: Vec<u32>,
    /// Списки заполнены и поддерживаются каждым изменением hp. `false` — мир
    /// только что собран, восстановлен из снапшота или скопирован без
    /// `Scratch`: тогда фаза смертей честно считает полным проходом (та же
    /// конвенция derived-кэшей, что у [`PlayerCounts::valid`]).
    pub(crate) hurt_valid: bool,
}

/// Производные счётчики игроков — derived-кэш по конвенции `perf-plan.md`
/// §6.4: `serde(skip)` (лежит в [`Scratch`]), детерминированная пересборка
/// ([`World::ensure_player_counts`]) и пиннящий тест «кэш == пересчёт»
/// (`crates/sim/tests/derived_cache.rs`).
#[derive(Clone, Debug, Default)]
pub(crate) struct PlayerCounts {
    /// Счётчики заполнены и поддерживаются дельтой. `false` — мир только что
    /// собран, восстановлен из снапшота или скопирован без `Scratch`.
    pub(crate) valid: bool,
    /// Живые юниты игрока — это и есть `farmused` ([`crate::population::used`]).
    pub(crate) alive: [u32; MAX_PLAYERS],
    /// Живые юниты вообще (потолок объектов, doprogressorders.inc:160-164).
    pub(crate) total: u32,
    /// Живая артиллерия игрока по типу лимита ([`crate::access::art_count`]).
    pub(crate) art: [[u32; crate::access::NUM_ARTILLERY_TYPES]; MAX_PLAYERS],
    /// `gPlayer[pl].counter.resconsume[i]` — вклад ЮНИТОВ в содержание игрока
    /// (`consume[i]` класса плюс `gc_obj_foodperunit` за не-`bnohungry`).
    /// В оригинале это ИМЕННО счётчик: `+=` в `_unit_AddObjToPlayerCounters`
    /// (unit.script:3810, :3821) и `-=` в `_unit_RemoveObjFromPlayerCounters`
    /// (unit.script:3896, :3907), — а мы считали его полным проходом по
    /// юнитам, да ещё по разу на игрока (кирпич N-P8). Здания в счётчик НЕ
    /// входят: их сотни, а их `built`/`owner` меняются мимо этих двух хуков.
    pub(crate) consume: [[i64; crate::class::NUM_RESOURCES]; MAX_PLAYERS],
    /// Сумма по нациям для общих требований доступности (N-P8).
    pub(crate) alive_by_class: Vec<[u32; MAX_PLAYERS]>,
    /// `counter.all[cid][id]` по (класс, нация) и владельцу для цены и лимита
    /// (unit.script:3847, 3969, 5658, player.script:368–371).
    pub(crate) alive_by_cid: std::collections::BTreeMap<(u16, u8), [u32; MAX_PLAYERS]>,
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
struct FlowKeys {
    land: Vec<u32>,
    water: Vec<u32>,
    land_requester: u32,
    water_requester: u32,
}

impl Scratch {
    fn flow_keys(&self) -> FlowKeys {
        FlowKeys {
            land: self.flow.keys_lru(),
            water: self.flow_water.keys_lru(),
            land_requester: self.flow.next_requester,
            water_requester: self.flow_water.next_requester,
        }
    }

    pub(super) fn for_observer(&self) -> Self {
        Self {
            counts: self.counts.clone(),
            ..Self::from(self.flow_keys())
        }
    }
}

impl From<FlowKeys> for Scratch {
    fn from(keys: FlowKeys) -> Self {
        use crate::map::Locomotion;
        let mut scratch = Self {
            flow: FlowCache::from_lru(keys.land, Locomotion::Land),
            flow_water: FlowCache::from_lru(keys.water, Locomotion::Ship),
            ..Self::default()
        };
        scratch.flow.next_requester = keys.land_requester;
        scratch.flow_water.next_requester = keys.water_requester;
        scratch
    }
}

impl Serialize for Scratch {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.flow_keys().serialize(serializer)
    }
}

impl PartialEq for Scratch {
    fn eq(&self, other: &Self) -> bool {
        self.flow_keys() == other.flow_keys()
    }
}
impl Eq for Scratch {}
