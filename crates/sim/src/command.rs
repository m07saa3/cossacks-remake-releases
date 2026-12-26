//! Команды игроков — единственный вход в симуляцию (lockstep).
//! Формат обязан быть сериализуемым: он и есть сетевой поток и реплей.

use crate::formation::FormationKind;
use crate::fx::V2;
use crate::world::{NodeId, Target, UnitId};
use serde::{Deserialize, Serialize};

/// Что именно дописывается в очередь приказом [`Command::Enqueue`].
///
/// Отдельный тип, а не флаг у каждой команды: у оригинала весь Shift-режим —
/// это ОДИН булев аргумент `bClearOrders` единственной функции
/// `_unit_AddOrder` (unit.script:4304), и повторять его в каждом варианте
/// [`Command`] значило бы размазать одну развилку по десятку мест. Обычные
/// `Move`/`Attack`/`Gather` — это `bClearOrders = True` (ПКМ без Shift,
/// onmousedown.inc:496, writemove.inc:122-123), самый частый случай; они
/// оставлены отдельными вариантами, потому что их шлёт клиент и они лежат в
/// золотых реплеях.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum OrderRequest {
    /// `gc_obj_order_type_move` (dmscript.global:631); `attack` —
    /// `gc_obj_order_move_mode_attack` (:656), то есть attack-move.
    /// `dir` — фронт строя из жеста, [`V2::ZERO`] = «не задан»
    /// (см. [`Command::Move`]).
    Move { goal: V2, attack: bool, dir: V2 },
    /// `gc_obj_order_type_attackobj` (dmscript.global:632) в режиме
    /// lock-target — как всякий приказ атаки от игрока (player.script:1415).
    Attack { target: Target },
    /// `gc_obj_order_type_gainres` (dmscript.global:633).
    Gather { node: NodeId },
    /// `gc_obj_order_type_attackpoint` (dmscript.global:636) — обстрел точки
    /// с Shift (`bClearOrders := not Shift`, onmousedown.inc:419).
    /// Приписано В КОНЕЦ: порядок вариантов — дискриминант bincode.
    AttackPoint { point: V2 },
    /// `gc_obj_order_type_guard = 18` (dmscript.global:648) — охрана цели с
    /// Shift (`bClearOrders := not Shift`, onmousedown.inc:400). Лимит «2
    /// ближайших» и гейты применяются и здесь: их считает
    /// [`crate::guard::recipients`], одна на оба варианта.
    /// Приписано В КОНЕЦ: порядок вариантов — дискриминант bincode.
    Guard { target: Target },
    // ---- Shift для приказов по ЗДАНИЮ (баг №6) -------------------------
    // Обработчик ПКМ гейтит Shift-ом не только «полевые» приказы: те же
    // `(not GetGUIShiftStateShift)` стоят у стройки, ремонта, входа в шахту
    // и закладки нового здания (onmousedown.inc:730, 737, 253). Флаг едет до
    // `_unit_AddOrder` тем же путём и по сети (`clrord` пакета ReadOrder,
    // readorder.inc:9, 42) — то есть это ОДНО правило, а не пять разных.
    // Варианты приписаны В КОНЕЦ: порядок — дискриминант bincode.
    /// `gc_obj_order_type_build` (dmscript.global:634) — доделать УЖЕ
    /// заложенный недострой (`_player_OrderUnitsToBuild(..., bRepair =
    /// TObj.bbuilt = False, ...)`, onmousedown.inc:730).
    Build { target: crate::building::BuildingId },
    /// `gc_obj_order_type_repair` (dmscript.global:635) — та же ветка ПКМ, но
    /// по ДОСТРОЕННОМУ зданию (`bRepair := TObj(pobj).bbuilt`,
    /// onmousedown.inc:730).
    Repair { target: crate::building::BuildingId },
    /// `gc_obj_order_type_gotomine = 13` (dmscript.global:643) — внутрь шахты
    /// (`_player_OrderUnitsToGoInside(..., (not GetGUIShiftStateShift), ...)`,
    /// onmousedown.inc:737; сеть — readorder.inc:38).
    GoInside { target: crate::building::BuildingId },
    /// **Заложить НОВОЕ здание, не стирая очередь** —
    /// `_player_ConstructBuildingList(myPlHnd, cid, sid, px, pz,
    /// gSelectedObjects, (not GetGUIShiftStateShift), True)`
    /// (onmousedown.inc:253).
    ///
    /// Shift влияет ТОЛЬКО на приказы крестьянам (`bClearOrders` доезжает до
    /// `_player_OrderUnitsToBuild`, player.script:1562): котлован ставится и
    /// цена списывается ровно так же, как без Shift. Крестьяне (они же
    /// [`Command::Enqueue`]`::units`) — `gSelectedObjects` оригинала.
    Construct { owner: u8, class: u16, pos: V2 },
    /// **Высадка с парома** — тот же `move`, но с
    /// `mode = gc_obj_order_move_mode_landing` (= 3, dmscript.global:658):
    /// режим выбирает ПКМ-вверх по геометрии клика (`onmousedown.inc:826-846`,
    /// спека naval.md §6.6), Shift кладёт приказ в хвост (`:858`). Смысл
    /// имеет только у транспорта ([`crate::UnitClass::transport`]); прочим
    /// это обычный Move. Приписано В КОНЕЦ (кирпич N-K81b).
    Landing { goal: V2, dir: V2 },
    /// **Посадка на паром** с Shift — `gc_obj_order_type_gototransport = 14`
    /// (dmscript.global:644) через `_player_OrderUnitsToGoInside(...,
    /// bClearOrders = not Shift, ...)` (onmousedown.inc:737) с целью-юнитом.
    /// Приписано В КОНЕЦ (кирпич N-K81b).
    Board { target: UnitId },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Command {
    /// Спавн юнита класса `class` (индекс в World::classes). Списывает цену
    /// класса с ресурсов owner; неизвестный класс или нехватка ресурсов —
    /// команда игнорируется целиком. M1: напрямую; позже — через здания.
    Spawn { owner: u8, class: u16, pos: V2 },
    /// Постановка здания класса `class` (индекс в `World::building_classes`).
    /// `pos` снапится к центру полутайловой клетки ровно как в оригинале
    /// (`px := floor(px*2)/2+0.25`, gui/menu.inc/onmousedown.inc:244-247),
    /// футпринт проверяется на выход за карту, рельеф, чужие здания, тела
    /// юнитов и запас вокруг (`_misc_CanPlaceBuilding`, misc.script:4640).
    /// Отказ валидации или нехватка ресурсов — команда игнорируется целиком.
    /// Здание появляется ГОТОВЫМ (семантика редактора C3); строительство
    /// крестьянами — долг M4, см. docs/design/m4-buildings.md.
    PlaceBuilding { owner: u8, class: u16, pos: V2 },
    /// Заказ постройки крестьянами (`_player_ConstructBuildingList`,
    /// player.script:1478-1585) — боевая семантика, в отличие от
    /// `PlaceBuilding` (редактор ставит здание готовым).
    ///
    /// Создаёт ФУНДАМЕНТ (`hp = 10`, `built = false`), списывает цену ЦЕЛИКОМ
    /// и сразу — с учётом подорожания `costpercent` по числу уже имеющихся
    /// зданий класса (unit.script:5656-5690). Возврата нет никогда: парной
    /// `Return`-функции в скриптах не существует. Не хватило ресурсов или
    /// место занято — не происходит ВООБЩЕ ничего (player.script:1484).
    ///
    /// `builders` — кого послать строить; не-крестьяне и чужие юниты молча
    /// игнорируются (player.script:1164), лишние сверх числа точек строителя
    /// остаются при своих делах (unit.script:9349). Пустой список — здание
    /// всё равно создаётся и цена списывается (player.script:1562).
    Construct {
        owner: u8,
        class: u16,
        pos: V2,
        builders: Vec<UnitId>,
    },
    /// Послать крестьян достраивать уже существующий недострой (правый клик
    /// по фундаменту, control.script:236-241 → `_player_OrderUnitsToBuild`).
    Build {
        units: Vec<UnitId>,
        target: crate::building::BuildingId,
    },
    /// Найм юнитов класса `class` в зданиях списка
    /// (`_unit_ProduceUnit`, unit.script:10351-10460).
    /// `amount > 0` — столько единиц раскладывается по зданиям (каждая — в
    /// здание с самой короткой очередью); `amount <= -1` — бесконечный приказ
    /// в `|amount|` зданий (unit.script:10362-10366). Порядок раскладки задан
    /// порядком `buildings` В КОМАНДЕ, а не порядком выделения на клиенте:
    /// команда — часть реплея и сетевого потока, поэтому детерминизм не
    /// зависит от UI. Здания, которые не умеют нанимать класс, не достроены
    /// или мертвы, пропускаются; нехватка ресурсов — приказ не ставится.
    Produce {
        buildings: Vec<crate::building::BuildingId>,
        class: u16,
        amount: i32,
    },
    /// Отмена найма: `amount` единиц снимается с очередей списка (сначала
    /// конечные приказы у зданий с самой длинной очередью, затем бесконечные)
    /// с ПОЛНЫМ возвратом ресурсов (`_unit_CancelUnitProduction`,
    /// unit.script:5893-5991).
    CancelProduce {
        buildings: Vec<crate::building::BuildingId>,
        class: u16,
        amount: i32,
    },
    /// Точка сбора зданий (`_unit_SetRallyPoint`, unit.script:11750-11776):
    /// свежий юнит выходит в точку выхода и идёт сюда.
    SetRally {
        buildings: Vec<crate::building::BuildingId>,
        pos: V2,
    },
    /// Приказ группе: движение в goal; attack = attack-move (вступать в бой
    /// по пути). Один приказ = одна цель = один flow field. Отряды из списка
    /// двигаются целиком строем, свободная группа получает клетки сетки
    /// `_group_CalcColsRows` (group.script:43-88).
    ///
    /// **`dir` — фронт строя в точке приказа** (`_player_SetGroupPosition(...,
    /// dirX, dirZ, ...)`, player.script:495 ← onmousedown.inc:858). У
    /// оригинала он приходит из ПРОТЯЖКИ ПКМ: угол кисти
    /// (`GetPlayerStretchBrushGroupTargetAngle`) разворачивается из базы
    /// `(0,0,−1)` (onmousedown.inc:803-807) и едет в приказ каждому юниту
    /// (`TOrderInfo.dir`, writemove.inc:125).
    ///
    /// [`V2::ZERO`] = **«направление не задано»** — ровно так его выражает и
    /// оригинал: приказ без жеста проверяет `VectorLength(dirX, dirY, dirZ) =
    /// 0` и подставляет `normalize(точка приказа − центр группы)`, а при
    /// совпадении точки с центром — `(1, 0)` (ai.script:630-651). Отряд в
    /// вырожденном случае сохраняет свой текущий фронт `TSquad.fDirX/fDirZ`
    /// (`_squad_GetCentralPosAndDir`, squad.script:605-643 →
    /// player.script:578-582). Ненулевой `dir` нормализуется ядром
    /// (`VectorNormalize`, ai.script:651).
    Move {
        units: Vec<UnitId>,
        goal: V2,
        attack: bool,
        dir: V2,
    },
    /// Добывать ресурс: юниты списка получают приказ на объект `node`
    /// (`gc_obj_order_type_gainres`, dmscript.global:633). Смена цели
    /// обнуляет накопленные удары (unit.script:5541-5544). Мёртвый объект —
    /// команда игнорируется.
    Gather {
        units: Vec<UnitId>,
        node: crate::world::NodeId,
    },
    /// Отправить крестьян ВНУТРЬ шахты (ПКМ по своей шахте,
    /// `_player_OrderUnitsToGoInside`, player.script:1246-1356). Свободных
    /// мест меньше, чем кандидатов, — приказ получают ближайшие; не
    /// крестьяне, чужие юниты и полная шахта игнорируются.
    GoInside {
        units: Vec<UnitId>,
        target: crate::building::BuildingId,
    },
    /// Выпустить `amount` сидящих наружу (`_unit_OrderExitUnit`,
    /// unit.script:4499-4539): по одному раз в `exitMaxDelay`.
    ExitUnits {
        buildings: Vec<crate::building::BuildingId>,
        amount: u16,
    },
    /// Заказать апгрейд `upgrade` (индекс в `World::upgrade_defs`) в первой
    /// подходящей постройке списка (`_unit_MakeUpgrade`,
    /// unit.script:10225-10347). Цена списывается СРАЗУ.
    Upgrade {
        buildings: Vec<crate::building::BuildingId>,
        upgrade: u16,
    },
    /// Отменить апгрейд с полным возвратом ресурсов; прогресс теряется
    /// (`_unit_CancelUpgradePerform`, unit.script:5837-5890).
    CancelUpgrade {
        buildings: Vec<crate::building::BuildingId>,
    },
    /// Засеять поле мельницами списка (`_unit_DoSeedWheat`,
    /// unit.script:6470-6570). Приказ оригинала исполняется в тот же кадр и
    /// снимается (doprogressorders.inc:129-136), поэтому это команда, а не
    /// очередь: до 49 клеток по 5 золота, неоплаченные не создаются.
    SeedField {
        buildings: Vec<crate::building::BuildingId>,
    },
    /// Обмен на рынке (`WriteTrade` → `_res_MarketTradeResources`,
    /// writetrade.inc:6-38, res.script:318-344): продать `amount` единиц
    /// ресурса `sell`, получить ресурс `buy` по текущему курсу партии.
    ///
    /// Адресат сделки — ВЛАДЕЛЕЦ РЫНКА. В оригинале это игрок интерфейса
    /// (`GetPlayerHandleInterfaceIO`, eventunitcontrol.inc:365), а само здание
    /// в сделке не участвует вовсе; у нас команда приходит по сети, поэтому
    /// владелец берётся из здания, а не из поля пакета — подменить его нельзя.
    /// Живой достроенный рынок обязателен: осознанное отступление, разбор — в
    /// [`crate::market`] и `coverage/improvements.ron`
    /// (`market-validated-in-core`).
    ///
    /// Заявка больше остатка молча урезается (res.script:325-326);
    /// `amount <= 0` и неизвестный ресурс — команда игнорируется целиком.
    /// Курс двигает сделка ЛЮБОГО игрока: `gEconomy` один на партию
    /// (dmscript.global:2058).
    Trade {
        market: crate::building::BuildingId,
        /// Что продаём — индекс ресурса ядра (`RES_FOOD`..`RES_COAL`).
        sell: u8,
        /// Что покупаем.
        buy: u8,
        amount: i64,
    },
    /// Стоп выделенным — `_player_StopSelectedUnits`
    /// (`data/scripts/lib/player.script:559-605`), реализация —
    /// [`crate::World::stop_units`].
    ///
    /// У ОДИНОЧКИ это ровно `_unit_Stop` (`:570`): сброс очереди приказов и
    /// боевой цели. У ЧЛЕНА ОТРЯДА — больше: на каждый затронутый отряд идёт
    /// цепочка `_squad_GetCentralPosAndDir` (`:581`) →
    /// `_player_SetSquadPosition(..., bCenter = True, ...)` (`:582`) →
    /// `_player_StopSquad` (`:583`), поэтому бойцы, оставшись на месте с
    /// пустой очередью, получают отряду новый фронт, снятые «удержание» и
    /// «держать позицию» и пересобранные клетки строя. Разбор —
    /// `docs/design/nk114-stop-order.md`.
    ///
    /// Список ОДИН: отряды из него выводятся по [`crate::Unit::squad`], тогда
    /// как оригинал держит `gSelectedObjects` и `gSelectedSquads` раздельно
    /// (члены отряда в первый не попадают,
    /// `data/gui/menu.inc/onselection.inc:64`, `:121-137`). Здания сюда не
    /// кладутся вовсе — у них [`Command::StopBuildings`].
    Stop { units: Vec<UnitId> },
    /// Голый `_unit_ClearOrders` (`data/scripts/lib/unit.script:2870-2880`)
    /// одиночкам — ветка `G` по ОХРАНЯЮЩЕМУ юниту
    /// (`data/gui/menu.inc/onshortcut.inc:362`), кирпич N-K123.
    ///
    /// Отличие от [`Command::Stop`] (`_unit_Stop`, `unit.script:4767-4774`):
    /// сносится только очередь приказов, БЕЗ `_unit_SetSTO(…, 0)` (`:4771`) —
    /// боевая цель [`crate::Unit::chase`] сохраняется, и стрелок, уже ведущий
    /// огонь, огня не прекращает; стойка не трогается вовсе. Раскладки
    /// отряда, как у `Stop`, тут тоже нет: список у оригинала —
    /// `gSelectedObjects`, куда члены отряда не попадают (кирпич N-C113),
    /// а у нас отрядные просто получают тот же `_unit_ClearOrders`.
    ///
    /// Гейт `not orders[i].static` (`:2876`) исключений у нас не даёт: поле
    /// `static` во всём корпусе скриптов истинным ставит только ветка
    /// артиллерии КОМПЬЮТЕРНОГО игрока (`units/unit.inc/nothing.inc:288`,
    /// `static := bai`; присваивания `:344`, `:375`, `:419` лежат внутри
    /// блочного комментария `:338-430`), а бот в ядре парков — см. док модуля
    /// [`crate::orders`].
    ClearOrders { units: Vec<UnitId> },
    /// Приказ атаковать конкретную цель — юнита ИЛИ здание
    /// (`_unit_OrderAttack`, unit.script:7300-7360; ПКМ по врагу,
    /// control.script:225).
    ///
    /// Игнорируются: мёртвая цель, свои и союзники (`_unit_SelectedUnitsCanAttack`,
    /// unit.script:10137), а также юниты, чей `kmask` не берёт материал цели
    /// (`_unit_CanKill`, unit.script:193-198) — мушкетёр по каменной стене
    /// приказа не получает вовсе. `attmask` («принудительное оружие»: огненная
    /// стрела, граната) в ядре пока не моделируется, у класса ровно один слот
    /// оружия — долг, см. `docs/design/ya2-damage.md` §7.
    ///
    /// Приказ — настоящий `gc_obj_order_type_attackobj` в режиме
    /// **lock-target** (`bLockTrg = True`, player.script:1415, 1417): цель
    /// преследуется без предела дистанции (`allowChaseTarget := (dist <=
    /// searchradius) or bLockTarget`, unit.script:8088) и не меняется на
    /// более удобную по дороге (nothing.inc:200-201). Приказ насильно
    /// снимает «держать позицию» и включает «атаковать»
    /// (player.script:1404-1405, 1412-1413) и сносит очередь; вариант с
    /// Shift — [`Command::Enqueue`] с [`OrderRequest::Attack`].
    Attack {
        units: Vec<UnitId>,
        target: crate::world::Target,
    },
    /// Открыть/закрыть ворота (`_misc_OpenCloseGates`, miscext2.script:1637).
    /// Задержки нет, «кого пропускать» нет: это глобальный переключатель
    /// проходимости проёма, одинаковый для всех, включая врага.
    Gate {
        buildings: Vec<crate::building::BuildingId>,
        open: bool,
    },
    /// Сформировать отряд: офицер + барабанщик + солдаты ОДНОГО класса.
    /// Невалидный состав — команда игнорируется (как отказ оригинала).
    FormSquad {
        officer: UnitId,
        drummer: UnitId,
        soldiers: Vec<UnitId>,
        kind: FormationKind,
    },
    /// bstandground: стоять на месте, целей за пределами оружия не искать.
    /// Для юнитов в отрядах включает отрядный standground (путь к hold).
    StandGround { units: Vec<UnitId>, on: bool },
    /// Поворот строя на месте: у оригинала приказ движения ВСЕГДА несёт
    /// направление (writemove.inc:46-52 — единственное место смены fDir;
    /// поворот на месте = приказ в свой центр с нужным dir, ср. ПКМ-драг
    /// player.script:2350-2390 и _player_StandGroupToPosition:2485-2503).
    /// Отряды юнитов списка переформируются вокруг текущего центра с фронтом
    /// dir (сим нормализует; нулевой dir — команда игнорируется). Юниты вне
    /// отрядов игнорируются: у оригинала поворот — механика строя.
    Rotate { units: Vec<UnitId>, dir: V2 },
    // ---- пакет Я4 «Приказы и поведение» --------------------------------
    // Новые варианты приписаны В КОНЕЦ намеренно: порядок вариантов — это
    // дискриминант bincode, то есть формат реплея и сетевого пакета. Вставка
    // в середину переименовала бы все команды после себя и сделала бы сверку
    // «до/после» по старому корпусу голденов невозможной.
    /// Приказ в ХВОСТ очереди — ПКМ с зажатым Shift (`bClearOrders = False`,
    /// `addord = GetGUIShiftStateShift`, onmousedown.inc:858, 496;
    /// writemove.inc:122-123). Кладёт тот же приказ, что и обычные варианты,
    /// но не трогает уже стоящие: юнит доделает текущее и пойдёт дальше по
    /// списку. Очередь на 12 слотов, тринадцатый приказ теряется молча
    /// (unit.script:4358).
    Enqueue {
        units: Vec<UnitId>,
        order: OrderRequest,
    },
    /// Кнопки «Атаковать» / «Не атаковать» (`unit|enableattack`,
    /// `unit|disableattack`, hotkeys.cfg:113-118) — флаг `TObj.bsearchenemy`
    /// (dmscript.global:1727). НЕЗАВИСИМ от [`Command::StandGround`]: вместе
    /// они дают четыре кнопки HUD (showunitcontrol.inc:1475, 1492, 1494,
    /// 1495), а не три режима.
    SearchEnemy { units: Vec<UnitId>, on: bool },
    // ---- пакет Я7 «Победа и рамка матча» -------------------------------
    // Приписано В КОНЕЦ по той же причине, что варианты Я4: порядок вариантов
    // — это дискриминант bincode, то есть формат реплея и сетевого пакета.
    /// **Сдаться** (`_misc_Surrender`, miscext2.script:3849-3896) — вторая и
    /// последняя причина проиграть в Cossacks 3 после аннигиляции.
    ///
    /// Ставит `gMap.players[i].bleave := True` и
    /// `victorystate := gc_player_victorystate_lose` (:3891-3893). Присваивание
    /// БЕЗУСЛОВНОЕ: сдавшийся победитель становится проигравшим.
    ///
    /// Армию НЕ убивает: она вымирает пачками по квотам на каждой проверке
    /// живости, то есть раз в 8 или 24 секунды
    /// (`_misc_KillPlayerUnits`, miscext.script:1299-1425). Зато `bleave`
    /// мгновенно выводит игрока из шага 2 `_misc_CheckEndGame`, поэтому
    /// противник получает победу НА ТОМ ЖЕ ТИКЕ (спека §7.2).
    ///
    /// В оригинале точек входа шесть — от кнопки «Сдаться» в меню паузы до
    /// Alt+F4 и разрыва связи (спека §7.1); все они сводятся к этой команде.
    /// Ресурсы сдавшегося не обнуляются и союзнику не переходят (§3.1).
    /// Слот вне партии (`present = false`) команду игнорирует.
    Surrender { owner: u8 },
    // ---- Постановка стены (`sim.walls-build`) ---------------------------
    // Приписано В КОНЕЦ по той же причине, что варианты Я4 и Я7: порядок
    // вариантов — это дискриминант bincode, то есть формат реплея и пакета.
    /// **Построить стену** — двойной клик в режиме стены (`WriteWall`,
    /// onmousedown.inc:182-207 → writewall.inc:15-133).
    ///
    /// Несёт ВЕРШИНЫ ломаной в тайлах — те самые `floor(mx), floor(mz)`, что
    /// оригинал берёт с каждого клика (onmousedown.inc:171). Раскладку по
    /// клеткам (`ConnectToPoint`) и вариации (`CreateSprites`) считает ЯДРО:
    /// в оригинале их считает клиент и шлёт готовый список клеток
    /// (`readwall.inc:61-80`), но у нас детерминизм не может зависеть от
    /// клиента. Клиент рисует ту же ломаную чистыми [`crate::wall::line_cells`]
    /// и [`crate::wall::sprites`] — своей копии алгоритма ему заводить не надо.
    ///
    /// `class` — любой класс стены; ядро подменит его НАЦИОНАЛЬНЫМ вариантом
    /// игрока (у Украины частокол 2500 hp и 12 дерева против 1500 и 10,
    /// unit.script:2285-2296). Не стена, ворота, отказ требований
    /// (`нужен склад`, country.script:2947) или нехватка ресурсов на ОДИН
    /// сегмент (eventunitcontrol.inc:483) — команда игнорируется целиком.
    ///
    /// Цена сегментов НЕ списывается: во всём пути постройки стены нет ни
    /// одного `_res_AddResToPlayerByIndex` (спека §6.3) — см.
    /// [`crate::wall::SEGMENT_PRICE_CHARGED`].
    ///
    /// `builders` — кого послать строить; ВЕСЬ список отдаётся КАЖДОМУ
    /// сегменту (writewall.inc:132-133), а лишних разводит по соседям
    /// перенаправление (`_unit_GetNextWallForWork`).
    BuildWall {
        owner: u8,
        class: u16,
        /// Вершины ломаной в ТАЙЛАХ, в порядке кликов.
        vertices: Vec<(i32, i32)>,
        builders: Vec<UnitId>,
    },
    // ---- пакет «Ядро-2»: экономика и рамка партии ----------------------
    // Приписано В КОНЕЦ по той же причине, что варианты Я4/Я7: порядок
    // вариантов — дискриминант bincode, то есть формат реплея и пакета.
    /// **Передать ресурс союзнику** (`WriteTradeResources`,
    /// writetraderesources.inc целиком; панель `ShowTradeResources`).
    ///
    /// `amount := min(amount, gPlayer[from].res[res])` — клип по остатку
    /// (:12-13; токен `not` там — артефакт диалекта, читается как тождество,
    /// см. `coverage/behavior.ron`). Затем `+amount` получателю и `-amount`
    /// отправителю. Комиссии, кулдауна и ограничения по типу ресурса нет.
    ///
    /// Отрицательная сумма перенесена КАК ЕСТЬ (кроет у союзника): клип
    /// `min` её не режет, а исполнитель оригинала ally-ность ПОЛУЧАТЕЛЯ не
    /// проверяет — это делает панель (список = союзники,
    /// showtraderesources.inc:226-228).
    ///
    /// Ядро проверяет `from != to`, валидность слотов и **гейты кнопки**
    /// (`showmenu.inc:89-95`): у отправителя есть союзник и прошло 900
    /// игровых секунд — [`crate::ally_trade::allowed`], та же функция открыта
    /// клиенту, чтобы кнопка гасла синхронно. Разбор —
    /// `docs/design/nk12-capture-trade.md`.
    TransferResources {
        from: u8,
        to: u8,
        /// Индекс ресурса ядра (`RES_FOOD`..`RES_COAL`).
        res: u8,
        amount: i64,
    },
    /// **Ремонт своего здания** (`_player_OrderUnitsToBuild(..., bRepair =
    /// True)`, player.script:1099; ПКМ крестьянами по повреждённому зданию,
    /// onmousedown.inc:727-730). Чинят только крестьяне (гейт внутри), только
    /// достроенное и только повреждённое здание. Удар даёт плоские 20 hp
    /// бесплатно (спека `building-combat.md` §8). Потолок ремонтников = число
    /// точек строителя класса — как при стройке.
    Repair {
        units: Vec<UnitId>,
        target: crate::building::BuildingId,
    },
    // ---- пакет «Долги-Ядро-1»: стойки ----------------------------------
    // Приписано В КОНЕЦ по той же причине, что варианты Я4/Я7/Ядро-2: порядок
    // вариантов — дискриминант bincode, то есть формат реплея и пакета.
    /// Смена СТОЙКИ юнитов ([`crate::world::Stance`]).
    ///
    /// * `Guard` — хоткей `G` (`unit|guard`, hotkeys.cfg:104-111): рукопашник
    ///   держится у места (поиск ≤ 2.5, погоня ≤ 3.75 тайла). В оригинале это
    ///   приказ `gc_obj_order_type_guard` на 2 ближайших юнита
    ///   (`_player_OrderUnitsToGuard`, player.script:2397-2444); у нас — флаг
    ///   стойки, поэтому лимита «2 ближайших» и цели-охраняемого нет (разбор —
    ///   `docs/design/m5-region-gate.md`).
    /// * `Runaway` — юнит отходит от близкого врага (кайт мортиры). В оригинале
    ///   отход автоматический (`_unit_DoRunAway`); у нас его ставит игрок,
    ///   чтобы не переписать траектории голденов (см. [`crate::world::Stance`]).
    /// * `Normal` — снять стойку (`cancelguard`, onshortcut.inc:348-365).
    ///
    /// Guard/Runaway насильно снимают «держать позицию»; очередь приказов не
    /// трогается. Мёртвые и чужие юниты списка игнорируются.
    SetStance {
        units: Vec<UnitId>,
        stance: crate::world::Stance,
    },
    // ---- кирпич N-K18: обстрел точки ------------------------------------
    // Приписано В КОНЕЦ по той же причине, что варианты Я4/Я7/Ядро-2:
    // порядок вариантов — дискриминант bincode, то есть формат реплея и пакета.
    /// **Обстрел точки местности** (`_player_OrderUnitsToAttackPoint`,
    /// player.script:2446-2481; хоткей `R` → режим `attackpointmode`, ЛКМ по
    /// земле, onmousedown.inc:413-431).
    ///
    /// Приказ получают ТОЛЬКО объекты с `objprop.bartprepare`
    /// (player.script:2456). В поставке флаг присваивается ровно пять раз:
    /// `cannon` (unit.script:1724), `howitzer` (:1756), `framegun` (:1846) —
    /// и ДВА ЗДАНИЯ: португальский порт `<common>por` (:2171) и башня
    /// `<common>tow` (:2240). У `multicannon` (:1794-1822) и у мортиры его
    /// НЕТ. Здания у нас приказов не имеют вовсе, поэтому башенный обстрел
    /// точки в ядро пока не доехал (долг — `docs/design/nk18-attack-point.md`
    /// §3.2). Остальным из списка не происходит ничего: ни приказа, ни отказа,
    /// ни звука (`UnitsListCanAttackPoint` гейтит сам ВХОД в режим,
    /// onshortcut.inc:317).
    ///
    /// Тем, кому выдан, приказ насильно снимает «держать позицию» и включает
    /// «атаковать» (`bstandground := False`, `bsearchenemy := True`,
    /// player.script:2458-2459). Второй флаг тут не косметика: без него
    /// `_unit_TryAttackPoint` не исполняет приказ вовсе и снимает его
    /// (unit.script:7521, 7754-7757).
    ///
    /// Вариант с Shift — [`Command::Enqueue`] с [`OrderRequest::AttackPoint`]
    /// (`bClearOrders := not Shift`, onmousedown.inc:419).
    AttackPoint { units: Vec<UnitId>, point: V2 },
    // ---- кирпич N-K19: охрана как приказ --------------------------------
    // Приписано В КОНЕЦ по той же причине, что варианты Я4/Я7/Ядро-2/N-K18:
    // порядок вариантов — дискриминант bincode, то есть формат реплея и пакета.
    /// **Охрана объекта** (`_player_OrderUnitsToGuard`, player.script:2399-2444;
    /// хоткей `G` → режим `guardmode`, ЛКМ по НЕ-врагу, onmousedown.inc:392-402).
    ///
    /// Приказ получают не все из `units`, а **не больше двух** ближайших к
    /// цели, прошедших гейты (`gc_MaxGuardOrderCount = 2`,
    /// dmscript.global:158): не `bcapture` (крестьянин охранять не умеет), не
    /// здание, объект существует. Кого именно выберет ядро — считает ЧИСТАЯ
    /// [`crate::guard::recipients`]; клиент зовёт её же, чтобы снять выделение
    /// ровно с получивших приказ (`SetGameObjectPickedByHandle(goHnd, False)`,
    /// player.script:2435-2441).
    ///
    /// Цель — юнит ИЛИ здание ([`Target`]): у диспетчера охраны две
    /// дистанционные ветки именно по этому признаку (`_unit_IsBuilding`,
    /// miscext.script:501). Враг целью быть не может (onmousedown.inc:398).
    ///
    /// Приказ насильно снимает «держать позицию» (`bstandground := False`,
    /// player.script:2424); `bsearchenemy` он, в отличие от обстрела точки,
    /// НЕ трогает.
    ///
    /// Вариант с Shift — [`Command::Enqueue`] с [`OrderRequest::Guard`]
    /// (`bClearOrders := not Shift`, onmousedown.inc:400).
    Guard { units: Vec<UnitId>, target: Target },
    /// Снести СВОИ выделенные объекты — клавиша `Del`
    /// (`onshortcut.inc:1106-1139` → `WriteDeath`, `mode = 0`,
    /// `writedeath.inc:14-77`). Разбор и порядок проходов —
    /// [`crate::demolish::run`].
    ///
    /// `owner` — сторона, нажавшая клавишу: список у оригинала собирается
    /// обходом объектов НАЖАВШЕГО (`onshortcut.inc:1114`), поэтому чужое в
    /// него попасть не может, и у нас чужое молча выбрасывается.
    ///
    /// Вариант оригинала `Ctrl+Del` (`mode = 1`, мгновенный снос) не
    /// перенесён: он закрыт гейтом разработчика (`writedeath.inc:28`).
    Demolish {
        owner: u8,
        units: Vec<UnitId>,
        buildings: Vec<crate::building::BuildingId>,
    },
    // ---- кирпич N-K83: смена строя УЖЕ СОБРАННОГО отряда ----------------
    // Приписано В КОНЕЦ по той же причине, что варианты Я4/Я7/N-K18/N-K19:
    // порядок вариантов — дискриминант bincode, то есть формат реплея и пакета.
    /// **Сменить строй готового отряда** — те же клавиши `J`/`K`/`L`, что и у
    /// сборки, но при отряде, показанном в панели (`gint_gui_unitcontrolsquadind
    /// > -1`, `data/gui/menu.inc/onshortcut.inc:415-416`): ветка `:427-464` зовёт
    /// `_player_SetSquadFormation(plHnd, i, formInd, True, true)`
    /// (`data/gui/menu.inc/onshortcut.inc:450`, тело — `data/scripts/lib/player.script:792-886`).
    ///
    /// От [`Command::FormSquad`] отличается тем, что **состав не трогает**:
    /// меняются только маска, её бонусы и сетка, а `soldiers`, `officer`,
    /// `drummer` и `base_count` остаются прежними (`data/scripts/lib/player.script:801-812`
    /// не пишет ни `fList`, ни `fBaseCount`).
    ///
    /// Несёт ЮНИТОВ, а не индексы отрядов: множество отрядов ядро собирает
    /// само (`docs/spec/squad-management.md` §10). Строй меняется у ВСЕХ
    /// отрядов списка (`data/gui/menu.inc/onshortcut.inc:443-448`), но **маска считается один
    /// раз** — по первому отряду списка, который играет роль отряда из панели
    /// (`data/gui/menu.inc/onshortcut.inc:435`, `:441`), и одним индексом уходит всем.
    /// Юниты вне отрядов игнорируются, как и в оригинале: цикл идёт по
    /// отрядам, а не по выделенным юнитам.
    SetSquadFormation {
        units: Vec<UnitId>,
        kind: FormationKind,
    },
    // ---- кирпич N-K82: пополнение и роспуск отряда ----------------------
    // Приписано В КОНЕЦ по той же причине, что варианты Я4/Я7/N-K18/N-K19:
    // порядок вариантов — дискриминант bincode, то есть формат реплея и пакета.
    /// **Пополнить отряд** — кнопка панели «Пополнить отряд» и клавиша `F`
    /// (`squad|fill`, `data/game/var/hotkeys.cfg:97-98`; ветка
    /// `data/gui/menu.inc/onshortcut.inc:467-477` зовёт
    /// `_player_FillSquad(plHnd, fIndex, true, true)`, тело —
    /// `data/scripts/lib/player.script:996-1050`).
    ///
    /// Отряд ДОБИРАЕТ до штата свободных юнитов того же класса из 24 тайлов
    /// вокруг своего центра масс: `needCount = fBaseCount − число РЯДОВЫХ`
    /// (`data/scripts/lib/player.script:1011-1015`), поиск —
    /// `_unit_FindUnitsAndFillList(..., gc_gameplay_officersearchradius, ...,
    /// bSearchNearest = True, bSearchSquad = False, precise = 1, ...)`
    /// (`:1022`, тело — `data/scripts/lib/unit.script:6189-6276`).
    ///
    /// Это НЕ сборка отряда ([`Command::FormSquad`]) и не смена строя
    /// ([`Command::SetSquadFormation`]): маска, `base_count`, `kind` и бонусы
    /// остаются прежними — процедура зовёт `_player_SetSquadFormation` с УЖЕ
    /// СТОЯЩИМ `fFormation` и `bSetPosition = False` (`:1033`), то есть только
    /// заново раскладывает сетку, а приказ движения выдаёт отдельной строкой
    /// (`:1035-1037`).
    ///
    /// Несёт ЮНИТОВ, а не индекс отряда. Действует на ОДИН отряд — тот, что
    /// вернул бы `_player_GetFirstSelectedSquad`
    /// (`data/scripts/lib/player.script:728-738`): цикл там идёт по списку
    /// отрядов ИГРОКА, поэтому «первый» — это отряд с наименьшим индексом
    /// среди выделенных, а не первый в присланном списке.
    ///
    /// Пополнять некем (`addCount = 0`) или отряд полон (`needCount <= 0`) —
    /// мир не меняется вовсе: ни приказа, ни отказа, ни звука
    /// (`data/scripts/lib/player.script:1017`, `:1023`).
    FillSquad { units: Vec<UnitId> },
    /// **Распустить отряд** — кнопка панели «Распустить отряд»
    /// (`squad|disband`, `data/game/var/hotkeys.cfg:101-102`: клавиша ПУСТА,
    /// но запись живая — `registershortcuts.inc:214-215` регистрирует её как
    /// `nohotkey<i>`, и кнопка панели зовёт то же действие). Ветка
    /// `data/gui/menu.inc/onshortcut.inc:478-497` зовёт
    /// `_misc_DisbandSquad(plHnd, fIndex, true)`, тело —
    /// `data/scripts/lib/misc.script:2893-2935`.
    ///
    /// Члены (включая офицера и барабанщика) становятся свободными
    /// (`TSquad.Destroy` ставит `TObj.squad := -1`,
    /// `data/scripts/lib/classes.script:911-925`), бонусы строя гаснут сами —
    /// они читаются по `TObj.squad >= 0` (`miscext2.script:343-355`).
    /// **Приказы членов не трогаются**: процедура не ставит ни стоп, ни
    /// движение, и юнит, шедший в свою клетку, продолжит идти.
    ///
    /// Гейтов «нельзя в бою», «нельзя на марше», «нельзя в строю» у оригинала
    /// НЕТ; единственное исключение — обучающая миссия `tutcam/tutmis2`
    /// (`data/gui/menu.inc/onshortcut.inc:479`), которой у нас нет.
    ///
    /// Отряд выбирается так же, как у [`Command::FillSquad`] — первый по
    /// индексу среди отрядов присланных юнитов.
    DisbandSquad { units: Vec<UnitId> },
    // ---- кирпич N-K84: обстрел точки ЗДАНИЕМ ----------------------------
    // Приписано В КОНЕЦ по той же причине, что варианты Я4/Я7/N-K18/N-K19:
    // порядок вариантов — дискриминант bincode, то есть формат реплея и пакета.
    /// **Обстрел точки местности ЗДАНИЕМ** — та же `_player_OrderUnitsToAttackPoint`
    /// (`data/scripts/lib/player.script:2447-2481`), что и у
    /// [`Command::AttackPoint`], только адресат — башня или португальский порт.
    ///
    /// В оригинале это ОДНА процедура и ОДИН список хэндлов: выделение
    /// (`gSelectedObjects`) держит здания и юнитов вместе, а гейт у процедуры
    /// ровно один — `objprop.bartprepare` (`player.script:2456`); гейта «не
    /// здание» там нет (сравните с `_player_OrderUnitsToGuard`, `:2422`, где
    /// такой гейт есть). Флаг стои́т у башни `<common>tow`
    /// (`data/scripts/lib/unit.script:2240`) и у португальского порта
    /// `<common>por` (`:2171`) — второй потому, что ствол ему даётся только
    /// при `commonpor` (`:2156-2163`).
    ///
    /// У нас здания лежат в отдельном массиве, поэтому команда отдельная:
    /// дописать `buildings` в [`Command::AttackPoint`] значило бы сдвинуть
    /// раскладку уже существующего варианта. Клиент шлёт обе команды на один
    /// клик — заказ N-C…, см. `docs/design/nk84-building-attack-point.md` §6.
    ///
    /// Shift-варианта у зданий НЕТ: очередь приказов здания у нас разнесена по
    /// полям (`orders` — наём, `upgrade` — апгрейд, `attack_point` — обстрел),
    /// и «в хвост» класть некуда. Долг назван в §5 того же разбора.
    AttackPointBuildings {
        buildings: Vec<crate::building::BuildingId>,
        point: V2,
    },
    /// «Атаковать» / «Не атаковать» ЗДАНИЯМ — кирпич N-K112.
    ///
    /// Ветка `'enableattack'`/`'disableattack'` (`onshortcut.inc:366-395`)
    /// зовёт `_unit_ListSetSearchEnemy(plHnd, gSelectedObjects, bState, True)`
    /// (`unit.script:10531-10561`) по ВСЕМ выделенным объектам, и здания в
    /// `gSelectedObjects` лежат наравне с юнитами (`onselection.inc:135`,
    /// `:166`): `TObj(pobj).bsearchenemy := bState` пишется каждому без
    /// разбора. Выключенный флаг закрывает поиск (`building.inc/nothing.inc:426`)
    /// и отменяет активную атаку по цели или точке при исполнении приказа
    /// (`unit.script:8458,8468,8574–8580`). Здания у
    /// нас в отдельном массиве, отсюда отдельный дискриминант — тем же
    /// образцом, что [`Command::AttackPointBuildings`] и
    /// [`Command::StopBuildings`].
    SearchEnemyBuildings {
        buildings: Vec<crate::building::BuildingId>,
        on: bool,
    },
    /// «Стоп» ЗДАНИЯМ — кирпич N-K117.
    ///
    /// Приёмник приказа `units/global.inc/readstop.inc:19-20` гоняет по всему
    /// списку выделенных объектов один фильтр:
    ///
    /// ```text
    /// if (not _unit_IsBuilding(hnd)) or (_unit_GetUsage(hnd)=gc_obj_usage_tower) then
    /// _unit_Stop(hnd);
    /// ```
    ///
    /// (тот же фильтр в локальной ветке `_player_StopSelectedUnits`,
    /// player.script:569). То есть БАШНЯ — единственное здание, которое «стоп»
    /// слушает, и записано это отдельным условием, а не следует из общего
    /// правила. Опознаётся она по `usage = gc_obj_usage_tower`
    /// ([`crate::building::USAGE_TOWER`]), а НЕ по наличию оружия: стреляющий
    /// португальский порт `porpor` (`bartprepare`, unit.script:2171) под
    /// условие не подходит и приказ игнорирует.
    ///
    /// У нас здания лежат в отдельном массиве, поэтому команда отдельная — по
    /// той же причине и тем же образцом, что [`Command::AttackPointBuildings`]:
    /// дописать `buildings` в [`Command::Stop`] значило бы сдвинуть раскладку
    /// уже существующего варианта. Клиент эту команду пока НЕ ШЛЁТ: нажатие
    /// `S` отправляет только [`Command::Stop`] с юнитами
    /// (`crates/client/src/logic/orders.rs:745-749`). Чтобы механика стала
    /// видна игроку, на то же нажатие надо будет слать вторую команду с
    /// выделенными зданиями — как клиент уже делает для обстрела точки
    /// (N-K84); этот гэп закрывает кирпич N-C110.
    ///
    /// ДОЛГ. `_unit_Stop` (unit.script:4767-4774) начинается с
    /// `_unit_ClearOrders` (:2870-2880), а тот сносит ВСЕ нестатические
    /// приказы объекта (поле `static` во всём корпусе скриптов только
    /// присваивается `false` — unit.script:2654, 2791, 4367 — и потому
    /// защищает ноль приказов). У здания в том же массиве лежат наём
    /// (`gc_obj_order_type_produce`, unit.script:6051) и апгрейд
    /// (`gc_obj_order_type_performupgrade`, :6069), а денег `_unit_ClearOrder`
    /// (:2756-2808) не возвращает и `upgstate.inprogress` не гасит — это
    /// делает только явная отмена `_unit_CancelUpgradePerform` (:5837-5889).
    /// Значит «стоп» по башне с заказанным апгрейдом у оригинала СЖИГАЕТ
    /// деньги. Здесь это не перенесено: [`Command::StopBuildings`] трогает
    /// только боевое состояние башни (цель и точка обстрела). Отдельный
    /// кирпич — см. отчёт N-K117.
    StopBuildings {
        buildings: Vec<crate::building::BuildingId>,
    },
    // ---- десант (кирпич N-K81b, спека naval.md §6) -----------------------
    /// **Высадка**: ПКМ отрядом паромов по берегу — приказ движения в режиме
    /// `gc_obj_order_move_mode_landing` (dmscript.global:658). Решение
    /// «высадка или ход» принимает КЛИЕНТ на отпускании кнопки: точка,
    /// куда корабль не встанет, сдвигается к воде, а `dir` берётся от
    /// сдвинутой точки к клику (`onmousedown.inc:823-846`). Паром идёт в
    /// `goal`, доворачивается на `dir` и опускает аппарель
    /// ([`crate::transport::check_open_trap`]). Приписано В КОНЕЦ.
    Landing {
        units: Vec<UnitId>,
        goal: V2,
        dir: V2,
    },
    /// **Посадка на паром** — ПКМ по СВОЕМУ парому с опущенной аппарелью
    /// (`_player_OrderUnitsToGoInside`, player.script:1246-1356; гейты —
    /// `_unit_UnitsCanGoInside`, unit.script:10060-10090). Кандидаты
    /// сортируются по расстоянию, место получают первые `transport − inside`;
    /// поднятая аппарель — команда пуста. По кадру владельца 2026-09-04 ткнуть
    /// можно и в идущий паром — но без `bRally` посадки не будет.
    Board { units: Vec<UnitId>, target: UnitId },
    /// **Выгрузить всех** (`unit|unloadall`, тег 322, ячейка (0, 2) панели,
    /// `showunitcontrol.inc:1525`; обработчик — `onshortcut.inc:323-347`): у
    /// каждого выделенного парома с опущенной аппарелью и непустым трюмом
    /// весь список получает приказ выхода — по одному за `exitMaxDelay`,
    /// последний севший сходит первым ([`crate::transport::unload_all`]).
    UnloadAll { units: Vec<UnitId> },
    // ---- сборка отряда НАБОРОМ В МИРЕ (кирпич N-K88) ---------------------
    // Приписано В КОНЕЦ по той же причине, что и все варианты после Я4:
    // порядок вариантов — дискриминант bincode, то есть формат реплея и пакета.
    /// **Собрать отряд радиусом** — щелчок по иконке типа рядового на панели
    /// офицера (`data/gui/menu.inc/eventunitcontrol.inc:391-422`).
    ///
    /// Это НАСТОЯЩАЯ сборка оригинала, в отличие от [`Command::FormSquad`]:
    /// состав в команде не едет вовсе. Аргументы игрока — ровно семь полей
    /// (`eventunitcontrol.inc:408-415`), из них к миру относятся три: хендл
    /// «офицера» (`fofficer`, представитель панели —
    /// `showunitcontrol.inc:578`), sid типа рядового и индекс маски
    /// (`fsid`/`find`, разобранные из тега иконки `'<unitsid>|<maskSID>'`,
    /// `:393-397`); остальные — `fdrummer = 0`, `fposition = True`,
    /// `fbstate = False` и индекс игрока. Состав набирает МИР —
    /// `_unit_MakeSquadList` (`data/scripts/lib/unit.script:6280-6315`) из
    /// `WriteSquadNew` (`data/scripts/units/global.inc/writesquadnew.inc:43`),
    /// радиусом [`crate::squad::ASSEMBLY_RADIUS_TILES`] вокруг офицера;
    /// список, набранный панелью для гейта кнопки, ВЫБРАСЫВАЕТСЯ.
    ///
    /// Размер отряда выбирает клиент — маской: счётчик «сжать» переводит
    /// `LINE72` в `LINE36`, и в команду едет уже выбранная маска
    /// (`gint_gui_officer_formationsizedecrease`, `onshortcut.inc:77`, `:87`).
    /// Поэтому ядро маску НЕ подбирает (никакого `formation::pick`):
    /// `reqcount := gFormation[formInd].countunits` (`unit.script:6293`) —
    /// это и штат набора, и `fBaseCount` отряда (`player.script:929`, `937`).
    ///
    /// Отказ молчалив во всех трёх случаях (`unit.script:6291`, `:6313-6314`;
    /// строка `ErrorLog('MakeSquad, no drummer nearby…')` закомментирована
    /// `:6311-6312`): нет барабанщика рядом, набралось меньше штата, нет
    /// записи строя у этого офицера.
    AssembleSquad {
        /// `fofficer` — юнит, у которого открыта панель.
        officer: UnitId,
        /// Класс рядового (`fsid` тега иконки, `id` в `unit.script:6294`).
        soldier: u16,
        /// `find` — индекс маски в [`data::formation::CATALOG`]
        /// (`_misc_GetFormationIndexBySID`, `eventunitcontrol.inc:397`).
        formation: u16,
    },
    /// Индивидуальное улучшение юнита. За один вызов берётся последний
    /// подходящий объект выделения (unit.script:10249-10279).
    UpgradeUnit { units: Vec<UnitId>, upgrade: u16 },
    /// Отменить один совпавший приказ. В локальной ветке внешний цикл
    /// продолжает обход после совпадения (unit.script:10280-10292), поэтому
    /// при нескольких заказах выбирается первый. Хост передаёт список в
    /// обратном порядке для сетевой ветки (writeupgrade.inc:29-69).
    CancelUnitUpgrade { units: Vec<UnitId>, upgrade: u16 },
}
