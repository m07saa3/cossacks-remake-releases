//! Найм юнитов в зданиях: очередь приказов производства, списание и возврат
//! ресурсов, прогресс и выход юнита.
//!
//! Реверс (пути от `data\` Steam-копии; спека — `docs/spec/unit-production.md`):
//!
//! * приказ `gc_obj_order_type_produce = 4` (dmscript.global:634) живёт в
//!   очереди приказов ЗДАНИЯ: `gc_obj_MaxOrderCount = 12` слотов
//!   (dmscript.global:113), `amount = -1` = бесконечное производство
//!   (`gc_obj_order_produce_infinite`, dmscript.global:660);
//! * постановка — `_unit_OrderProduce` (unit.script:5995-6053): приказы
//!   одного `produceid` СЛИВАЮТСЯ в один слот; конечный заказ платит всю
//!   сумму в момент заказа (по одному `_unit_ApplyCostByID` на единицу,
//!   unit.script:6045-6050), бесконечный не платит ничего;
//! * бесконечный платит по одной единице в начале каждой штуки
//!   (`doprogressorders.inc:210-211`);
//! * раскладка заказа по выделенным зданиям и отмена — `_unit_ProduceUnit`
//!   (unit.script:10351-10527): здание с минимальной очередью при заказе, с
//!   максимальной — при отмене; здание, где уже есть бесконечный приказ на
//!   этот же id, исключается (`bcurinfinite`, unit.script:10400-10416);
//! * отмена и возврат — `_unit_CancelUnitProduction` (unit.script:5893-5991):
//!   возврат считается по `restype` (снимок `counter.all` на момент заказа,
//!   unit.script:6017), поэтому наёмник возвращает ровно то, что стоил;
//! * цена с учётом удорожания — `_unit_GetCostByID` (unit.script:5652-5690):
//!   `floor(price * (costpercent/100)^count)`, клип множителя 20000, у
//!   наёмника — 2;
//! * прогресс и рождение — `doprogressorders.inc:120-371`: тикает только
//!   приказ слота 0, `progress += Δt/buildtime`, точка выхода = позиция
//!   здания + ПОСЛЕДНЯЯ точка `ExitPoints` (`doprogressorders.inc:253-266`),
//!   дальше `_unit_OrderLeave` в rally-точку;
//! * разрушение здания возвращает всю очередь владельцу
//!   (`ondeath.inc:8-24`).
//!
//! # Осознанные расхождения (docs/design/m4-production.md)
//!
//! 1. Прогресс — ЦЕЛОЕ число тиков, а не дробная доля: `Δt/buildtime` с
//!    фиксированным тиком 1/20 с даёт ровно `build_ticks` тиков на единицу
//!    (все `buildtime` оригинала кратны 32 кадрам ⇒ целые тики).
//! 2. Коэффициент сложности ИИ (`doprogressorders.inc:224-230`) и откат
//!    прогресса у ИИ при враге рядом (`:235-239`) не переносятся: ИИ в ядре
//!    нет.
//! 3. Гейт «место у порта» (`GetPortPlaceIsFree`, doprogressorders.inc:203)
//!    не реализован — корабельного слоя в ядре нет. Лимит артиллерии и
//!    доступность закрыты задачей `sim.access-control` (`crate::access`),
//!    лимит населения (`bFarmOk`) — задачей `sim.population-limit`
//!    (`crate::population`).
//! 4. `_player_CheckAccessControlRequirements` живёт в `crate::access`. Заказ
//!    принимается только при `ok` — как в обработчике клика оригинала
//!    (eventunitcontrol.inc:531-532); отмена проверки не требует (там же).
//! 5. `bPayed`/`bConverted` оригинала объявлены вне цикла отмены и не
//!    сбрасываются (unit.script:5897-5899) — «в пользу игрока». Считаем их на
//!    каждую единицу отдельно (рекомендация спеки §5.4).
//! 6. Расталкивание rally-точки (`FindBestPosition`, nothing.inc:212-291) не
//!    переносится: `rallytmp*` оригинала у нас тождественно `rally`. Поиск же
//!    ресурса крестьянином у rally (`bCheckRes`, unit.script:4286-4291)
//!    перенесён — кирпич N-K13c, см. [`spawn_produced`] и
//!    [`crate::economy::rally_resource`].

use crate::access;
use crate::building::{Building, BuildingId};
use crate::class::{UnitClass, NUM_RESOURCES};
use crate::fx::{Fx, V2};
use crate::world::{Order, World};
use serde::{Deserialize, Serialize};

/// Слотов очереди в здании (`gc_obj_MaxOrderCount`, dmscript.global:113).
pub const MAX_ORDERS: usize = 12;

/// `gc_obj_order_produce_infinite` (dmscript.global:660).
pub const INFINITE: i32 = -1;

/// Резерв еды: бесконечное производство встаёт, если еды меньше 500 и юнит
/// стоит еду (`doprogressorders.inc:199-200`).
pub const INFINITE_FOOD_RESERVE: i64 = 500;

/// `gc_MaxObjCount` — потолок объектов на всех игроков (dmscript.global:110),
/// проверяется перед рождением (`doprogressorders.inc:160-164`).
pub const MAX_OBJ_COUNT: usize = 32_000;

/// Потолок единиц в одной команде найма/отмены. У оригинала его нет, но
/// панель больше 100 за клик не заказывает (Ctrl+Alt, eventunitcontrol.inc:
/// 517-528) — ограничение защищает тик от команды с мусорным `amount`.
pub const MAX_BATCH: u32 = 100;

/// 100 % в сотых процента — база `objprop.costpercent` (classes.script:3661).
pub const COST_PERCENT_BASE: u32 = 10_000;

/// Клип множителя цены (`_unit_GetCostByID`, unit.script:5676).
pub(crate) const COST_MODIFIER_CAP: i32 = 20_000;
/// Клип для наёмника (unit.script:5674-5675).
const COST_MODIFIER_CAP_MERCENARY: i32 = 2;

/// Строка таблицы найма нации: «это здание умеет нанимать этот класс».
/// `gCountry[cid].fixedproduce[i].build[j]` (country.script:2911-3116);
/// `x`,`y` — ячейка в сетке кнопок панели (нужна клиенту, не симуляции).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProduceEntry {
    /// Индекс класса в [`World::classes`].
    pub class: u16,
    pub x: u8,
    pub y: u8,
    /// Членский флаг нации `enabled` (`_country_AddMember`,
    /// country.script:332-333; проверка — player.script:349). Отключённый
    /// объект нация показать может, а нанять — нет: так у Испании закрыт общий
    /// `pikeman` (country.script:2685) при своём `pikemanspa`
    /// (country.script:2908).
    pub enabled: bool,
    /// Требования к найму — `country.accesscontrol` (country.script:519-521),
    /// до трёх на запись. Проверка — `_player_CheckAccessControlRequirements`
    /// (player.script:382-441).
    pub requirements: Vec<crate::access::Requirement>,
}

impl ProduceEntry {
    /// Запись без требований и разрешённая — как `_country_AddFixedProduce`
    /// без обёртки с access control (country.script:465-475).
    pub fn new(class: u16, x: u8, y: u8) -> ProduceEntry {
        ProduceEntry {
            class,
            x,
            y,
            enabled: true,
            requirements: Vec::new(),
        }
    }
}

/// Приказ найма в очереди здания — `TOrderInfo` оригинала (§5.1 спеки).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProduceOrder {
    /// `produceid`: индекс класса в [`World::classes`].
    pub class: u16,
    /// Сколько осталось; [`INFINITE`] = бесконечно.
    pub amount: i32,
    /// `restype`: `counter.all[cid][id]` на момент заказа — по нему считается
    /// возврат при `costpercent <> 100` (unit.script:6017).
    pub restype: i64,
    /// Накоплено тиков (оригинал: доля 0..1 от `buildtime`).
    pub progress: u32,
}

impl ProduceOrder {
    pub fn is_infinite(&self) -> bool {
        self.amount == INFINITE
    }
}

// ---- Цена -------------------------------------------------------------

/// Живые юниты класса своей нации у игрока (unit.script:3847, 3969, 5658).
pub fn unit_count(w: &World, owner: u8, class: u16) -> i64 {
    w.alive_by_cid(owner, w.player(owner).nation, class)
}

/// Парный наёмник: их счётчики складываются (unit.script:5664-5669).
fn paired_mercenary(sid: &str) -> Option<&'static str> {
    match sid {
        "archerdip" => Some("archerturdip"),
        "archerturdip" => Some("archerdip"),
        "dragoon18dip" => Some("lightcavalrydip"),
        "lightcavalrydip" => Some("dragoon18dip"),
        _ => None,
    }
}

/// `pow(base, exp)` в fixed-point возведением в квадрат, с клипом `cap`
/// (переполнение = «уже больше потолка»). Для цены рыболова нужна отдельная
/// точность: на границе целого младшие разряды меняют результат floor.
pub(crate) fn pow_capped(base: Fx, exp: u64, cap: Fx) -> Fx {
    let mut result = Fx::ONE;
    let mut b = base;
    let mut e = exp;
    while e > 0 {
        if e & 1 == 1 {
            match result.checked_mul(b) {
                Some(v) => result = v,
                None => return cap,
            }
            if result > cap {
                return cap;
            }
        }
        e >>= 1;
        if e > 0 {
            match b.checked_mul(b) {
                Some(v) => b = v,
                None => return cap,
            }
        }
    }
    result
}

/// Множитель цены при `count` уже имеющихся экземплярах
/// (`_unit_GetCostByID`, unit.script:5656-5677).
fn cost_modifier(w: &World, owner: u8, cid: u8, class: u16, count: i64) -> Fx {
    let Some(cl) = w.classes.get(class as usize) else {
        return Fx::ONE;
    };
    if cl.cost_percent == COST_PERCENT_BASE || cl.cost_percent == 0 {
        return Fx::ONE;
    }
    let mut count = count.max(0);
    let cap = if cl.mercenary {
        // Парный наёмник учитывается в счётчике (unit.script:5660-5672).
        if let Some(pair) = paired_mercenary(&cl.sid) {
            if let Some(pi) = w.classes.iter().position(|c| c.sid == pair) {
                count += w.alive_by_cid(owner, cid, pi as u16);
            }
        }
        Fx::from_num(COST_MODIFIER_CAP_MERCENARY)
    } else {
        Fx::from_num(COST_MODIFIER_CAP)
    };
    // costpercent/100 = cost_percent (сотые процента) / 10000.
    let base = Fx::from_num(cl.cost_percent) / Fx::from_num(COST_PERCENT_BASE);
    pow_capped(base, count as u64, cap)
}

/// Множитель цены от опций карты (`_player_ApplyMapSettings`,
/// player.script:2694-2774): `cannons = expensive` умножает цену артиллерии на
/// `gc_gameplay_expensivecannonskoef = 10` (:2730), `marketdip = expensivemercs`
/// — цену наёмника на `gc_gameplay_expensivemercskoef = 3` (:2760). Оригинал
/// правит `objbase.price` разово при старте; у нас классы общие, поэтому
/// множитель применяется на месте расчёта цены (одинаково у всех игроков).
/// Целый, поэтому `price × koef` точно, без float.
///
/// Живёт он в [`crate::upgrade::price_of`] (базовая цена `objbase`), а не
/// здесь: оригинал умножает `objbase.price` на старте матча, то есть ДО
/// апгрейдов `priceperc`.
pub(crate) fn map_price_koef(w: &World, cl: &UnitClass) -> i64 {
    let mut k = 1;
    if w.cannons_option() == 2 && cl.is_artillery() {
        k *= 10;
    }
    if w.marketdip_option() == 4 && cl.mercenary {
        k *= 3;
    }
    k
}

/// Округление до заданного числа значащих битов, при равенстве — к чётному.
fn round_significant(value: u128, bits: u32) -> u128 {
    let shift = (u128::BITS - value.leading_zeros()).saturating_sub(bits);
    if shift == 0 {
        return value;
    }
    let high = value >> shift;
    let half = 1 << (shift - 1);
    let remainder = value - (high << shift);
    let up = remainder > half || (remainder == half && high & 1 != 0);
    (high + u128::from(up)) << shift
}

/// Цена рыболова (unit.script:1867, 5654–5684). Вход и выход Pow и вход
/// Floor — 32-разрядные (cossacks.exe:0x60e430–0x60e43f, 0x60e1ef–0x60e1f2).
/// Внутри целой степени x87 умножает с 64 значащими битами
/// (0x4a6456–0x4a6466, 0x4a649a–0x4a64a9, начальное слово 0x1332 по 0x8f2024).
fn fishing_cost(price: [i64; NUM_RESOURCES], count: i64) -> [i64; NUM_RESOURCES] {
    // 105/100 в диапазоне [1, 2): ближайшее кратное 2^-23.
    let base = ((105u128 << 23) + 50) / 100;
    // Пара (мантисса, степень двойки) задаёт мантисса × 2^(степень−63).
    // Нормализация после каждого произведения оставляет место для следующего.
    let multiply = |(a, ea): (u128, u32), (b, eb): (u128, u32)| {
        let product = round_significant(a * b, 64);
        let shift = u128::BITS - product.leading_zeros() - 64;
        (product >> shift, ea + eb + shift - 63)
    };
    let mut power = (base << 40, 0);
    let mut result = (1u128 << 63, 0);
    let mut n = count.max(0);
    let cap = (COST_MODIFIER_CAP as u128) << 63;
    while n > 0 {
        if n & 1 != 0 {
            result = multiply(result, power);
        }
        n >>= 1;
        if n == 0 {
            break;
        }
        power = multiply(power, power);
        // Если уже сама следующая степень выше потолка, она или ещё
        // большая степень обязательно войдёт в результат.
        if power.0 << power.1 >= cap {
            return price.map(|p| p * i64::from(COST_MODIFIER_CAP));
        }
    }
    let modifier = round_significant(result.0 << result.1, 24).min(cap);
    price.map(|p| (round_significant(p as u128 * modifier, 24) >> 63) as i64)
}

/// Цена найма при `count` уже имеющихся экземплярах:
/// `floor(objbase.price[i] * costmodifier)` (unit.script:5679-5688).
///
/// База — `objbase` ИГРОКА ([`crate::upgrade::price_of`]): в ней уже учтены и
/// удорожание опциями карты ([`map_price_koef`]), и апгрейды `priceperc`.
/// Порядок операций оригинала сохранён целиком: `koef` (старт матча) →
/// `Round(× (1+pct/100))` (каждый апгрейд, от текущего) → `floor(×
/// costmodifier)` (здесь).
pub fn unit_cost_for_count(w: &World, owner: u8, class: u16, count: i64) -> [i64; NUM_RESOURCES] {
    cost_for_count(w, owner, w.player(owner).nation, class, count)
}

fn cost_for_count(w: &World, owner: u8, cid: u8, class: u16, count: i64) -> [i64; NUM_RESOURCES] {
    if w.classes.get(class as usize).is_none() {
        return [0; NUM_RESOURCES];
    }
    let price = crate::upgrade::unit_price_for_cid(w, owner, cid, class);
    let cl = &w.classes[class as usize];
    // У рыболова costpercent = 105 (unit.script:1867), в классе — сотые процента.
    if cl.usage == crate::naval::USAGE_FISHER && cl.cost_percent == 10_500 {
        return fishing_cost(price, count);
    }
    let m = cost_modifier(w, owner, cid, class, count);
    if m == Fx::ONE {
        return price;
    }
    let mut out = [0i64; NUM_RESOURCES];
    for (slot, p) in out.iter_mut().zip(price.iter()) {
        *slot = (Fx::from_num(*p) * m).floor().to_num::<i64>();
    }
    out
}

/// Текущая цена найма для собственной нации игрока без привязки к зданию.
pub fn unit_cost(w: &World, owner: u8, class: u16) -> [i64; NUM_RESOURCES] {
    current_cost(w, owner, w.player(owner).nation, class)
}

/// Цена в конкретном здании: плательщик — текущий владелец, счётчик
/// `counter.all[cid][id]` — по нации здания (unit.script:5658, 6002, 10435).
pub fn unit_cost_at(w: &World, b: &Building, class: u16) -> [i64; NUM_RESOURCES] {
    current_cost(w, b.owner, b.cid, class)
}

fn current_cost(w: &World, owner: u8, cid: u8, class: u16) -> [i64; NUM_RESOURCES] {
    let count = match w.classes.get(class as usize) {
        Some(cl) if cl.cost_percent != COST_PERCENT_BASE && cl.cost_percent != 0 => {
            w.alive_by_cid(owner, cid, class)
        }
        _ => 0,
    };
    cost_for_count(w, owner, cid, class, count)
}

/// Тиков на выпуск одной единицы глазами игрока.
///
/// Оригинал копит `progress += deltatime/objbase.buildtime`
/// (building.inc/doprogressorders.inc:221) и выпускает при `progress >= 1`,
/// то есть тиков нужно `ceil(buildtime / Δt)`; `buildtimeperc` растягивает
/// именно `objbase.buildtime`. У нас база уже в тиках
/// ([`crate::UnitClass::build_ticks`]), поэтому множитель ложится на неё,
/// а вверх округляет тот же `ceil`. Без апгрейда множитель равен единице и
/// число не меняется ни на тик.
pub fn hire_ticks_for(w: &World, owner: u8, class: u16) -> u32 {
    let base = w
        .classes
        .get(class as usize)
        .map_or(0, |c| c.build_ticks)
        .max(1);
    let scale = crate::upgrade::buildtime_scale_of(w, owner, false, class);
    if scale == Fx::ONE {
        return base;
    }
    let ticks = (Fx::from_num(base) * scale).ceil().to_num::<i64>();
    ticks.clamp(1, i64::from(u32::MAX)) as u32
}

/// `_unit_ApplyCostByID` (unit.script:5726-5762): списать цену одной штуки.
/// Проверка «хватает ли» — обязанность вызывающего (как в оригинале).
fn apply_cost(w: &mut World, bi: usize, class: u16) {
    let b = &w.buildings[bi];
    let owner = b.owner;
    let cost = unit_cost_at(w, b, class);
    for (k, amount) in cost.iter().enumerate() {
        w.add_resource(owner, k as u8, -*amount);
    }
    // Юнит — не здание, значит `resonunits` (unit.script:5752-5759).
    w.stat_mut(owner)
        .add_spent(crate::stats::Spend::Units, &cost, 1);
}

/// Возврат за одну штуку по снимку счётчика `restype` (unit.script:5929-5977).
///
/// **Статистика при возврате РАСТЁТ, а не падает** (unit.script:5969-5977):
/// цикл возврата ресурсов (:5960-5968) дословно повторён вторым циклом уже по
/// `stat.resonunits`, и знак там тот же — плюс. То есть у оригинала отмена
/// найма НАКРУЧИВАЕТ «потрачено на производство воинов»; сравните с отменой
/// апгрейда (unit.script:5869-5883), где знак честно минусовой. Перенесено
/// буквально (ADR-0011): это наблюдаемое число экрана итогов.
fn refund(w: &mut World, bi: usize, class: u16, restype: i64) {
    let b = &w.buildings[bi];
    let owner = b.owner;
    let cost = cost_for_count(w, owner, b.cid, class, restype);
    for (k, amount) in cost.iter().enumerate() {
        w.add_resource(owner, k as u8, *amount);
    }
    w.stat_mut(owner)
        .add_spent(crate::stats::Spend::Units, &cost, 1);
}

/// `_unit_CanApplyCostByID` (unit.script:5721-5724) — хватает ли на 1 штуку.
///
/// Надбавка ИИ (`food += 300`, `gold += 25`, unit.script:5704-5710) живёт
/// ВНУТРИ самой функции оригинала и потому касается любого её вызывающего, а не
/// только застройки: и постановки приказа игроком (unit.script:10435), и оплаты
/// очередной единицы бесконечного заказа (doprogressorders.inc:186, 210). У
/// человека цена не меняется (кирпич N-K62).
pub fn can_afford(w: &World, owner: u8, class: u16) -> bool {
    let cost = unit_cost(w, owner, class);
    w.can_apply_cost(owner, &cost)
}

/// Хватает ли средств на одну единицу в этом здании, включая надбавку ИИ.
pub fn can_afford_at(w: &World, b: &Building, class: u16) -> bool {
    w.can_apply_cost(b.owner, &unit_cost_at(w, b, class))
}

// ---- Очередь ----------------------------------------------------------

/// Умеет ли здание нанимать этот класс (таблица нации `fixedproduce`).
fn can_produce(w: &World, bi: usize, class: u16) -> bool {
    let b = &w.buildings[bi];
    w.building_classes
        .get(b.class as usize)
        .is_some_and(|bc| bc.production_for(b.cid).iter().any(|e| e.class == class))
}

/// Здание готово принимать приказы найма.
fn building_ready(w: &World, bi: usize, class: u16) -> bool {
    let b = &w.buildings[bi];
    b.alive && b.built && can_produce(w, bi, class)
}

/// Длина очереди здания глазами `_unit_ProduceUnit` (unit.script:10385-10415).
/// `order` = True при заказе (считаются и чужие приказы, и бесконечные),
/// False при отмене (только конечные приказы этого класса).
/// Второе значение — есть ли бесконечный приказ на этот же класс
/// (`bcurinfinite`: такое здание из раскладки исключается вовсе).
fn queue_load(w: &World, bi: usize, class: u16, order: bool) -> (i64, bool) {
    let mut same = 0i64;
    let mut misc = 0i64;
    let mut infinite = 0i64;
    let mut infinite_misc = 0i64;
    let mut same_infinite = false;
    for o in &w.buildings[bi].orders {
        if o.is_infinite() {
            if o.class == class {
                same_infinite = true;
                infinite += 1;
            } else {
                infinite_misc += 1;
            }
        } else if o.class == class {
            same += i64::from(o.amount);
        } else {
            misc += i64::from(o.amount);
        }
    }
    let load = if order {
        same + misc + infinite + infinite_misc
    } else {
        same
    };
    (load, same_infinite)
}

/// Выбор здания под очередную единицу (unit.script:10374-10426): при заказе —
/// минимальная очередь, при отмене — максимальная среди непустых; в обоих
/// случаях первое подходящее в порядке списка (строгое `<`/`>`).
fn pick_building(w: &World, list: &[usize], class: u16, order: bool) -> Option<usize> {
    let mut best: Option<(usize, i64)> = None;
    for bi in list {
        if !building_ready(w, *bi, class) {
            continue;
        }
        let (load, same_infinite) = queue_load(w, *bi, class, order);
        if same_infinite {
            continue;
        }
        let better = match best {
            None => order || load > 0,
            Some((_, b)) => {
                if order {
                    load < b
                } else {
                    load > 0 && load > b
                }
            }
        };
        if better {
            best = Some((*bi, load));
        }
    }
    best.map(|(bi, _)| bi)
}

/// Живые здания списка (в порядке команды — он часть детерминированного
/// потока команд, а не порядка выделения на клиенте).
fn resolve(w: &World, ids: &[BuildingId]) -> Vec<usize> {
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        if w.building(*id).is_some() && !out.contains(&(id.index as usize)) {
            out.push(id.index as usize);
        }
    }
    out
}

/// Команда «нанять»: `_unit_ProduceUnit(..., bState = True)`
/// (unit.script:10351-10460). `amount > 0` — столько единиц раскладывается по
/// зданиям; `amount <= -1` — бесконечный приказ в `|amount|` зданий
/// (unit.script:10362-10366).
pub(crate) fn produce(w: &mut World, buildings: &[BuildingId], class: u16, amount: i32) {
    if amount == 0 || class as usize >= w.classes.len() {
        return;
    }
    let list = resolve(w, buildings);
    let infinite = amount <= INFINITE;
    let count = amount.unsigned_abs().min(MAX_BATCH);
    for _ in 0..count {
        let Some(bi) = pick_building(w, &list, class, true) else {
            break;
        };
        // Доступность (`_player_CheckAccessControlRequirements`,
        // player.script:326-449): заказ идёт только при `ok`, как в обработчике
        // клика по иконке (eventunitcontrol.inc:531-532). Отмена проверку
        // обходит (там же, `not bLeftButton`) — `cancel` её и не спрашивает.
        if !access::check_produce_at(w, bi, class).allows_order() {
            break;
        }
        // bcheckres = True для приказа игрока: не хватает — приказ не ставится
        // и ничего не списывается (unit.script:10435-10457). Оригинал в этом
        // случае продолжает цикл (только пишет лог), но ресурсы за итерацию не
        // меняются — выход эквивалентен.
        if !can_afford_at(w, &w.buildings[bi], class) {
            break;
        }
        order_produce(w, bi, class, if infinite { INFINITE } else { 1 });
    }
}

/// Команда «отменить»: `_unit_ProduceUnit(..., bState = False)`
/// (unit.script:10461-10510) — сначала конечные приказы у зданий с самой
/// длинной очередью, затем второй проход добивает бесконечные.
pub(crate) fn cancel(w: &mut World, buildings: &[BuildingId], class: u16, amount: i32) {
    // amount = 0 — ничего не отменяем: в оригинале цикл `for i:=0 to amount-1`
    // при нуле не исполняется, а второй проход гасится условием
    // `amountproceed < amount` (unit.script:10478). Симметрично `produce`,
    // который на нуле выходит сразу: иначе испорченная команда из сети
    // отменяла бы единицу и возвращала за неё ресурсы.
    if amount == 0 {
        return;
    }
    let list = resolve(w, buildings);
    let want = amount.unsigned_abs().min(MAX_BATCH);
    let mut done = 0u32;
    while done < want {
        let Some(bi) = pick_building(w, &list, class, false) else {
            break;
        };
        cancel_unit_production(w, bi, class, 1, false);
        done += 1;
    }
    // Второй проход: бесконечные приказы (unit.script:10478-10510).
    while done < want {
        let next = list.iter().copied().find(|bi| {
            building_ready(w, *bi, class)
                && w.buildings[*bi]
                    .orders
                    .iter()
                    .any(|o| o.class == class && o.is_infinite())
        });
        let Some(bi) = next else { break };
        cancel_unit_production(w, bi, class, 1, false);
        done += 1;
    }
}

/// `_unit_OrderProduce` (unit.script:5995-6053): слияние по `produceid`,
/// списание за конечный заказ, постановка в первый свободный слот.
fn order_produce(w: &mut World, bi: usize, class: u16, amount: i32) {
    let b = &w.buildings[bi];
    let cp = w.classes[class as usize].cost_percent;
    let flat_price = cp == COST_PERCENT_BASE || cp == 0;
    // counter.all[ordercid][orderid] на момент заказа (unit.script:6002, 6051).
    let unitcount = if flat_price {
        0
    } else {
        w.alive_by_cid(b.owner, b.cid, class)
    };

    let mut orders = std::mem::take(&mut w.buildings[bi].orders);
    let mut merged = false;
    let mut exit = false;
    // Сколько единиц оплатить: `_unit_ApplyCostByID` зовётся по разу на
    // единицу (unit.script:6027-6030), а counter.all между вызовами не
    // меняется, поэтому цена одна и та же — платим одним проходом ниже.
    let mut pay = 0i32;
    // Обход слотов сверху вниз, как в оригинале (unit.script:6005).
    for i in (0..orders.len()).rev() {
        if orders[i].class != class {
            continue;
        }
        if amount == INFINITE && orders[i].amount > 0 {
            // Конечный заказ превращается в бесконечный с возвратом за уже
            // оплаченные единицы (unit.script:6011-6015).
            let n = orders[i].amount;
            w.buildings[bi].orders = orders;
            cancel_unit_production(w, bi, class, n, true);
            return;
        }
        if flat_price || unitcount == orders[i].restype {
            if orders[i].is_infinite() && amount > 0 {
                // Бесконечный приказ уже стоит — конечный не добавляется.
                exit = true;
                break;
            }
            orders[i].amount = if amount == INFINITE {
                INFINITE
            } else {
                orders[i].amount + amount
            };
            if amount != INFINITE {
                pay += amount;
            }
            merged = true;
        }
    }
    w.buildings[bi].orders = orders;
    if exit || merged {
        for _ in 0..pay {
            apply_cost(w, bi, class);
        }
        return;
    }
    if amount != INFINITE {
        for _ in 0..amount {
            apply_cost(w, bi, class);
        }
    }
    // `_unit_AddOrder` кладёт приказ в первый свободный слот; свободного нет —
    // приказ молча теряется, а деньги уже списаны (unit.script:4335-4358,
    // 6045-6051). Поведение оригинала, см. спеку §11.
    if w.buildings[bi].orders.len() < MAX_ORDERS {
        w.buildings[bi].orders.push(ProduceOrder {
            class,
            amount,
            restype: unitcount,
            progress: 0,
        });
    }
}

/// `_unit_CancelUnitProduction` (unit.script:5893-5991): снять `amount`
/// единиц с приказов этого класса, вернув ресурсы.
/// `convert_to_infinite` — служебный режим превращения конечного приказа в
/// бесконечный (вызывается из [`order_produce`]).
pub(crate) fn cancel_unit_production(
    w: &mut World,
    bi: usize,
    class: u16,
    amount: i32,
    convert_to_infinite: bool,
) {
    for _ in 0..amount.unsigned_abs() {
        let mut orders = std::mem::take(&mut w.buildings[bi].orders);
        let mut refunds: Vec<i64> = Vec::new();
        let mut remove: Vec<usize> = Vec::new();
        // Слоты сверху вниз; оригинал обрабатывает ВСЕ слоты этого класса за
        // одну итерацию (break в цикле нет) — повторяем.
        for j in (0..orders.len()).rev() {
            if orders[j].class != class {
                continue;
            }
            let mut payed = orders[j].amount > 0 || orders[j].progress > 0;
            let mut converted = false;
            if convert_to_infinite && (orders[j].amount == 0 || orders[j].amount == 1) {
                if orders[j].progress > 0 {
                    payed = false;
                }
                converted = true;
            }
            if orders[j].amount > 0 {
                orders[j].amount -= 1;
            }
            if orders[j].amount == 0 {
                if convert_to_infinite {
                    orders[j].amount = INFINITE;
                } else {
                    // Прогресс текущей единицы теряется (unit.script:5926-5927).
                    orders[j].progress = 0;
                }
            }
            if payed {
                refunds.push(orders[j].restype);
            }
            if !converted && (orders[j].amount == 0 || orders[j].is_infinite()) {
                remove.push(j);
            }
        }
        // remove собран по убыванию индекса — удаление безопасно.
        for j in remove {
            orders.remove(j);
        }
        w.buildings[bi].orders = orders;
        for restype in refunds {
            refund(w, bi, class, restype);
        }
    }
}

/// Разрушение (или потеря) здания: вся очередь возвращается владельцу
/// (`ondeath.inc:8-24`; при захвате — ПРЕЖНЕМУ владельцу,
/// miscext.script:1121-1136).
pub(crate) fn refund_queue(w: &mut World, bi: usize) {
    // Классы очереди в порядке слотов сверху вниз, как в ondeath.inc.
    let orders: Vec<(u16, i32)> = w.buildings[bi]
        .orders
        .iter()
        .rev()
        .map(|o| (o.class, o.amount))
        .collect();
    for (class, amount) in orders {
        if amount != 0 {
            cancel_unit_production(w, bi, class, amount.abs().max(1), false);
        }
    }
    w.buildings[bi].orders.clear();
}

// ---- Тик --------------------------------------------------------------

/// Гейт «лимит населения» (`bFarmOk`, doprogressorders.inc:142-152): прогресс
/// стоит, пока `farmused < cap`. Ресурсы за уже поставленный заказ при этом НЕ
/// возвращаются — разбор в [`crate::population`].
///
/// `farm` приходит из таблицы, снятой один раз в начале фазы ([`Limits`]);
/// `farmused` спрашивается заново на каждое здание, потому что рождение внутри
/// фазы его двигает.
fn population_ok(w: &World, owner: u8, farm: i64) -> bool {
    crate::population::ok_with_farm(w, owner, farm)
}

/// Потолки игроков, производные ТОЛЬКО от списка зданий: `gPlayer[pl].farm`
/// (жильё) и `artlimit[ind]` (артдепо). Раньше каждый из них считался ПОЛНЫМ
/// проходом по зданиям на КАЖДОЕ здание с очередью — то есть O(зданий²) за
/// тик; теперь один проход на фазу (кирпич N-P8).
///
/// Снимать их разом законно потому, что фаза производства меняет только
/// очереди зданий и рождает юнитов: ни `alive`, ни `built`, ни `owner`, ни
/// `class` здания ни одна её ветка не трогает.
struct Limits {
    farm: [i64; crate::world::MAX_PLAYERS],
    art: [[i64; access::NUM_ARTILLERY_TYPES]; crate::world::MAX_PLAYERS],
}

impl Limits {
    fn take(w: &World) -> Limits {
        Limits {
            farm: crate::population::farm_all(w),
            art: access::art_limits_all(w),
        }
    }

    fn farm_of(&self, owner: u8) -> i64 {
        self.farm.get(owner as usize).copied().unwrap_or(0)
    }
}

/// Фаза производства: прогресс очередей зданий и рождение юнитов.
/// Порядок обхода — по возрастанию индекса здания (детерминизм).
pub(crate) fn run(w: &mut World) {
    // Глобальный потолок объектов (doprogressorders.inc:160-164).
    let mut total = w.alive_count();
    // Потолки жилья и артдепо — один раз на фазу и только если очередь вообще
    // нашлась: в мире без найма фаза по-прежнему не платит ни за один проход.
    let mut limits: Option<Limits> = None;
    for bi in 0..w.buildings.len() {
        if !w.buildings[bi].alive || !w.buildings[bi].built || w.buildings[bi].orders.is_empty() {
            continue;
        }
        let limits = limits.get_or_insert_with(|| Limits::take(w));
        // Тикает только приказ слота 0 (doprogressorders.inc:120).
        let order = w.buildings[bi].orders[0];
        if order.amount == 0 {
            w.buildings[bi].orders.remove(0);
            continue;
        }
        let owner = w.buildings[bi].owner;
        let class = order.class;
        let start = order.progress == 0;

        // Гейты. Любой закрытый гейт останавливает прогресс целиком:
        // приказ висит, уже списанные ресурсы не возвращаются (спека §7).
        // `bArtOk` (doprogressorders.inc:154-169) стоит здесь ОТДЕЛЬНО от
        // общей проверки доступности — как в оригинале: остальные её ветки
        // прогресс не трогают вовсе, они срабатывают только на завершении
        // единицы (doprogressorders.inc:280-290).
        if !population_ok(w, owner, limits.farm_of(owner))
            || total >= MAX_OBJ_COUNT
            || !access::art_ok_with(w, owner, class, &limits.art)
        {
            continue;
        }
        // Верфь: место у стапеля (`GetPortPlaceIsFree`,
        // building.inc/doprogressorders.inc:16-49). Спрашивается ТОЛЬКО на
        // старте единицы (`bStart`, :139, вызов :202-203) и молча стопорит заказ — отклика
        // игроку нет (спека `naval.md` §11.8). Перенос буквальный, вместе с
        // вывернутым условием оригинала — см. [`crate::naval::port_place_is_free`].
        if start && !crate::naval::port_place_is_free(w, bi) {
            continue;
        }
        if start && order.is_infinite() {
            // Бесконечный заказ платит за каждую единицу в её начале
            // (doprogressorders.inc:184-211).
            let cost = unit_cost_at(w, &w.buildings[bi], class);
            if !w.can_apply_cost(owner, &cost) {
                continue;
            }
            let food = cost[crate::economy::RES_FOOD as usize];
            if w.resources(owner)[crate::economy::RES_FOOD as usize] < INFINITE_FOOD_RESERVE
                && food > 0
            {
                continue;
            }
            apply_cost(w, bi, class);
        }

        let need = hire_ticks_for(w, owner, class);
        let progress = order.progress + 1;
        if progress < need {
            w.buildings[bi].orders[0].progress = progress;
            continue;
        }

        // Единица готова (doprogressorders.inc:247-331).
        let mut done = w.buildings[bi].orders[0];
        if !done.is_infinite() {
            done.amount -= 1;
        }
        done.progress = 0;
        w.buildings[bi].orders[0] = done;

        // Требование пропало за время производства (снесли кузницу, упёрлись в
        // `unitlock` десятым паромом): остаток очереди отменяется С ВОЗВРАТОМ,
        // и только после выпуска ТЕКУЩЕЙ единицы (doprogressorders.inc:280-290).
        // Ветка сценария оттуда (`gScenario.bactive`, :280) не переносится —
        // сценариев в ядре нет.
        //
        // Лимита артиллерии в этом списке НЕТ, и не по недосмотру: в оригинале
        // `bArtOk` охраняет весь блок сверху (:205), а проверка доступности
        // лежит внутри него (:281) — значит на завершении единицы лимит
        // заведомо не превышен, и ветка `artlimit` тут мертва (разбор —
        // docs/design/m4-access-control.md §4.2). Наш порт наследует это
        // структурно: `art_ok` считается в начале итерации здания, а рождение
        // юнита идёт после проверки, и между ними ничто не меняет счётчики.
        let cancelled = done.amount != 0 && !access::check_produce_at(w, bi, class).is_ok();
        if cancelled {
            // `_unit_ProduceUnit(..., amount, bState = False)`: у бесконечного
            // приказа `amount = -1` превращается в 1 (unit.script:10362-10366).
            let n = if done.is_infinite() { 1 } else { done.amount };
            cancel_unit_production(w, bi, class, n, false);
        } else if done.amount == 0 {
            w.buildings[bi].orders.remove(0);
        } else if done.is_infinite() {
            // Бесконечный приказ уходит в конец очереди, чтобы дать ход другим
            // заказам (doprogressorders.inc:292-313).
            //
            // Гейт `lastInd > 0` — оттуда же (`:308`). `lastInd` в оригинале —
            // индекс ПЕРВОГО свободного слота; при полной очереди цикл
            // `:300-307` не находит ни одного `gc_obj_order_type_none` и
            // оставляет объявленный ноль. Тогда ротации нет вовсе: цикл держит
            // голову дальше, а остальные одиннадцать заказов не двигаются.
            // Слот 0 занят самим приказом, поэтому `lastInd > 0` — это ровно
            // «свободный слот есть».
            if w.buildings[bi].orders.len() < MAX_ORDERS {
                w.buildings[bi].orders.remove(0);
                w.buildings[bi].orders.push(done);
            }
        }
        spawn_produced(w, bi, class);
        total += 1;
    }
}

/// Направление рождения (`sim.object-direction` §3.5, §4.3). Оригинал —
/// `_unit_OrderLeave` (unit.script:4445-4451). Функция там ОДНА на оба выхода
/// из здания, поэтому угол считает и найм ([`spawn_produced`]), и выпуск
/// крестьянина из шахты ([`crate::mine`], `_unit_GoOutside`,
/// unit.script:4476-4477):
///
/// ```text
/// var angle : Float;                                  // := 0
/// if (not TObj(pTrgObj).bRally) and (eCount > 1) then
///    _unit_GetExitPoint(trgHnd, eCount-1, true, x,  y,  z );
///    _unit_GetExitPoint(trgHnd, eCount-2, true, x1, y1, z1);
///    angle := _misc_VectorAngle(1, 0, x-x1, z-z1);
/// ```
///
/// То есть направление — вектор от ПРЕДПОСЛЕДНЕЙ точки выхода к ПОСЛЕДНЕЙ
/// («из двери наружу»), а НЕ от центра здания к точке выхода: до N-K13
/// здесь стоял второй вариант, потому что класс не хранил предпоследней
/// точки. Точки лежат в МИРОВЫХ осях и зданию не поворачиваются
/// (unit.script:4196 — `rotate and _unit_IsUnit`), поэтому разность
/// смещений равна разности мировых точек и позиция здания в формулу не
/// входит вовсе.
///
/// Два гейта оригинала — дословно:
///
/// * `eCount > 1` — точек меньше двух (в том числе `exitCount = 0`, когда
///   юнит рождается в центре здания): `exit_point_prev = None`, угол не
///   считается;
/// * `not bRally` (ТРЕТИЙ потребитель `brally`, unit.script:4446) — игрок
///   поставил точку сбора: `angle` остаётся нулём, а ноль у оригинала
///   значит «доворот НЕ ЗАКАЗАН», а не «смотреть на +X»
///   (`docs/spec/object-direction.md` §3.5). Юнит выходит с дефолтом
///   рождения (`World::default_facing`).
pub(crate) fn leave_facing(w: &World, bi: usize) -> V2 {
    if w.buildings[bi].rally_set {
        return V2::ZERO;
    }
    // Смещения последней и предпоследней точек выхода (мировые оси, из класса
    // здания). Разность считается по СМЕЩЕНИЯМ, а не по мировым точкам: у
    // клампа на краю карты (`exit_point`) собственной пары нет.
    let Some(bc) = w.building_classes.get(w.buildings[bi].class as usize) else {
        return V2::ZERO;
    };
    match bc.exit_point_prev {
        Some(prev) => (bc.exit_point - prev).norm(),
        None => V2::ZERO,
    }
}

/// Поставить новорождённому КОРИДОР выхода — приказ
/// `gc_obj_order_type_leavebuilding` впереди всех прочих
/// (`_unit_OrderLeave`, `unit.script:4441-4455`).
///
/// Приказ ставится ПОСЛЕДНИМ по времени и ПЕРВЫМ по очереди: рали-Move или
/// добыча уже лежат в слотах, коридор встаёт перед ними и снимается сам, когда
/// юнит пройдёт последнюю точку выхода ([`crate::birth`]).
///
/// Коридора нет, если у класса меньше двух точек выхода: у оригинала ветка
/// врезки точек в трек начинается с `exitCount` и при нуле-одной точке ей
/// нечего врезать (`progress/progress.inc/nothing.inc:219-266`). Тогда юнит
/// просто стои́т там, где родился, — прежнее поведение.
pub(crate) fn leave_building(w: &mut World, bi: usize, id: crate::world::UnitId) {
    let building = crate::building::BuildingId {
        index: bi as u32,
        generation: w.buildings[bi].generation,
    };
    let enough = w
        .building_classes
        .get(w.buildings[bi].class as usize)
        .is_some_and(|bc| bc.exit_points.len() >= 2);
    if !enough {
        return;
    }
    if let Some(u) = w.unit_mut(id) {
        crate::orders::add(
            u,
            Order::LeaveBuilding {
                building,
                // Путь ещё не посчитан: юнит невидим и стои́т в наружной
                // точке выхода — ровно там, где его создал `w.spawn`.
                index: u8::MAX,
                stand: 0,
            },
            false,
            true,
        );
        // `move_walk` включается уже на постановке приказа. Цепочка:
        // `_unit_AddOrder` кладёт приказ `leavebuilding`
        // (`lib/unit.script:4454`) → диспетчер приказа в ветке
        // `leavebuilding` ставит `bDoPosition := True`
        // (`lib/miscext.script:453`) → `if (bDoPosition) and (not bExecute)`
        // (`:613`) → `_unit_SetTagStates(hnd, gc_statetag_execute_move)`
        // (`:632`, ветка `bResetAction` — `:623-629`) → тот же тик
        // `OnTagStates` ставит `gc_statetag_move_walk`
        // (`units/unit.inc/ontagstates.inc:682-685`). То есть весь коридор,
        // включая невидимую фазу «путь ещё не пришёл», юнит идёт, а не стои́т
        // (кирпич N-K101).
        u.walking = true;
    }
}

/// Точка выхода здания: позиция + ПОСЛЕДНЯЯ точка `ExitPoints`
/// (doprogressorders.inc:253-266). `exit_point` класса пуст (нули) — центр
/// здания, как и в оригинале при `exitCount = 0`.
pub fn exit_point(w: &World, bi: usize) -> V2 {
    let b = &w.buildings[bi];
    // ВЕРФЬ выпускает корабль не из ворот, а на воду: `_unit_OrderLeave`
    // переопределяет позицию точкой порта, если `usage = gc_obj_usage_port`
    // (unit.script:4438-4439), и то же делает завершение заказа
    // (doprogressorders.inc:269-270). Точки выхода у портов в
    // `objcustom.cfg` нет вовсе (ни у одного из пяти), поэтому без этой ветки
    // корабль рождался бы в ЦЕНТРЕ верфи.
    if let Some(water) = crate::naval::port_point_of(w, bi) {
        return w.map.clamp(water);
    }
    let off = w
        .building_classes
        .get(b.class as usize)
        .map(|bc| bc.exit_point)
        .unwrap_or(V2::ZERO);
    w.map.clamp(b.pos() + off)
}

/// Рождение юнита: появляется в точке выхода и идёт в rally-точку
/// (`_unit_OrderLeave` + `_unit_GetBuildingExitData`, unit.script:4272-4456).
///
/// `TObj.brally` читается здесь ДВАЖДЫ, и это два разных правила оригинала:
/// доворот «из двери наружу» заказывается только при `not bRally`
/// (unit.script:4446) и поиск ресурса — только при `bRally` (см. ниже).
///
/// `bCheckRes` (`TObj.brally`, player.script:3505, doprogressorders.inc:364):
/// если игрок ТОЧКУ СТАВИЛ и родился КРЕСТЬЯНИН, у точки ищется ресурс
/// (unit.script:4286-4291). Нашёлся — юнит остаётся в точке выхода и получает
/// приказ добывать (`_unit_OrderGainResource`, doprogressorders.inc:368-369);
/// не нашёлся — идёт в саму точку сбора, как и всякий другой юнит.
fn spawn_produced(w: &mut World, bi: usize, class: u16) {
    let owner = w.buildings[bi].owner;
    let exit = exit_point(w, bi);
    // ВРЕМЕННАЯ точка сбора, а не сама `rally`: `_unit_GetBuildingExitData`
    // читает `rallytmpx/rallytmpy` (unit.script:4280-4281) — и для цели
    // выхода, и как центр поиска ресурса крестьянину. Сдвиг ей раздаёт
    // [`crate::rally`]; без него вся очередь найма приходит в одну точку.
    let rally = w.map.clamp(w.buildings[bi].rally_tmp);
    let rally_set = w.buildings[bi].rally_set;
    // WriteNew берёт cid по uid здания (doprogressorders.inc:318–331,
    // writenew.inc:20–25, unit.inc/initial.inc:207–224).
    let id = w.spawn_with_cid(owner, w.buildings[bi].cid, class, exit);
    // Рыболов остаётся на точке спуска без OrderLeave и без rally
    // (doprogressorders.inc:351–359, player.script:3498–3499).
    if w.classes[class as usize].usage == crate::naval::USAGE_FISHER {
        return;
    }
    // Направление рождения — общее с выходом из шахты: [`leave_facing`].
    let out = leave_facing(w, bi);
    if out != V2::ZERO {
        if let Some(u) = w.unit_mut(id) {
            u.facing = out;
        }
    }
    // `bCheckRes`: крестьянин у поставленной точки сбора уходит добывать.
    if rally_set && w.classes[class as usize].is_peasant() {
        if let Some(node) = crate::economy::rally_resource(w, exit, rally) {
            // `_unit_AddOrder(..., bClearOrders = False, bDoFirst = False)`
            // (unit.script:5546): приказ добычи ДОПИСЫВАЕТСЯ, точкой приказа
            // и видом ресурса служит сам найденный объект.
            w.order_gather(&[id], node, false);
            leave_building(w, bi, id);
            return;
        }
    }
    // Приказ движения ставится ДО коридора выхода, а не после: он приходит с
    // `clear = true` (как `_unit_AddOrder(..., bClearOrders = True)`,
    // unit.script:4453) и, будучи выданным вторым, стирал бы только что
    // выданный `LeaveBuilding`. Порядок оригинала — коридор В ГОЛОВЕ очереди,
    // цель `rallytmp` за ним; тот же порядок у ветки крестьянина выше
    // (добыча, потом `leave_building` с `first = true`).
    //
    // До N-K23 строки стояли наоборот, и промаха не было видно ровно потому,
    // что ветка включалась лишь при `rally != exit`, то есть при ПОСТАВЛЕННОЙ
    // игроком точке сбора: юнит с точкой сбора выходил из здания без коридора
    // — сразу играбельным и сквозь стену.
    if rally != exit {
        if let Some(u) = w.unit_mut(id) {
            crate::orders::add(
                u,
                Order::Move {
                    goal: rally,
                    field: rally,
                    loose_slot: false,
                    attack: false,
                    arrived: false,
                    // Фронт приказа — ТОТ ЖЕ `angle`, что и у доворота
                    // рождения: у оригинала он один на весь приказ
                    // `leavebuilding` (unit.script:4445-4454). Дойти до
                    // переставленной точки сбора можно только при `bRally`,
                    // а тогда `angle = 0` — «доворот не заказан»
                    // ([`crate::rotate::step_toward`] с нулевой целью не
                    // крутит и сразу считает приказ исполненным).
                    dir: out,
                    landing: false,
                    runaway: false,
                },
                true,
                false,
            );
        }
    }
    leave_building(w, bi, id);
}
