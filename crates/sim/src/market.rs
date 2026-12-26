//! Рынок: обмен ресурсов и плавающий курс.
//!
//! Спека — `docs/spec/market.md`, планка сверки `data`. Пути ссылок — от
//! `data\` Steam-копии; `res.script` = `scripts\lib\res.script`,
//! `dmscript.global` = `scripts\dmscript.global`.
//!
//! # Что это
//!
//! У каждого ресурса две цены в абстрактных единицах: `buycost` (сколько
//! «стоит» купить единицу) и `sellcost` (сколько «дают» за проданную). Курс
//! пары «продаю A → покупаю B» = `sellcost[A] / buycost[B]`; разница между
//! `buycost` и `sellcost` одного ресурса и есть комиссия — отдельного числа
//! комиссии в скриптах нет (спека §8.6).
//!
//! **Курс один на всю партию.** Массив `gEconomy` индексируется ТОЛЬКО типом
//! ресурса, не игроком (`gEconomy = TEconomy[gc_ResCount]`,
//! dmscript.global:2058), поэтому сделка любого игрока двигает курс всем
//! сразу. Отсюда и место хранения: [`Economy`] лежит в [`crate::World`]
//! целиком, а не в [`crate::PlayerState`].
//!
//! # Реверс
//!
//! * `_res_InitEconomy` (res.script:178-250) — стартовые цены, см. [`Economy`];
//! * `_res_MarketCalculateBuyAmount` (res.script:311-316) — сколько дадут:
//!   `floor(amount*sellcost[sell]/buycost[buy])`, единственное округление;
//! * `_res_MarketTradeResources` (res.script:318-344) — сама сделка и сдвиг
//!   курса, см. [`trade`];
//! * `_res_ProcessEconomy` (res.script:270-309) — возврат цен к номиналу,
//!   вызывается каждый тик прогресса (nothing.inc:71-84);
//! * `_res_CalcDeltaResources` (res.script:252-268) — сглаженный приток
//!   ресурсов у всех 12 слотов, множитель скорости нормализации.
//!
//! # Целые вместо Float
//!
//! Оригинал считает курс во Float. Показатель сделки точен —
//! `gc_economy_exp = 0.00002 = 1/50000` (dmscript.global:810), — поэтому
//! пересчёт выражается целыми над битами `Fx` через `i128`, без единого числа
//! с плавающей точкой (спека §8.5):
//!
//! ```text
//! объём:  buyamount = amount * bits(sellcost[sell]) / bits(buycost[buy])
//! сдвиг:  bits(p') = (bits(p)*50000 + bits(T)*n) / (50000 + n)
//! возврат: bits(p) += (bits(def) - bits(p)) * max(100, dlt) / 80000
//! ```
//!
//! Все деления усекают к нулю; расхождение с точной дробью не больше одного
//! младшего бита `Fx` (2⁻³²) на операцию.
//!
//! # Осознанные отступления
//!
//! 1. **Ядро требует живой достроенный рынок** — [`trade`] отказывает, если
//!    здание команды мертво, недостроено или не рынок. Оригинал не проверяет
//!    НИЧЕГО (writetrade.inc:13-16, readtrade.inc:18-29): проверка живёт в
//!    интерфейсе (`bshowmarket`, showunitcontrol.inc:648). У нас команды
//!    приходят по сети от недоверенного клиента. Решение владельца
//!    2026-08-07, след с ценой — `coverage/improvements.ron`, запись
//!    `market-validated-in-core`.
//! 2. **Ресурса `none` у нас нет.** В оригинале `gc_ResCount = 7`, индекс 0 —
//!    `gc_resource_type_none` (dmscript.global:791), и `gEconomy[0]` даже
//!    инициализируется (res.script:233-241). Сделка с ним всё равно пустая:
//!    `gPlayer.res[0]` равен нулю всегда. В ядре ресурсов шесть
//!    ([`NUM_RESOURCES`]), выразить такую сделку нечем — команда с индексом
//!    вне диапазона отбрасывается.
//! 3. **Отрицательный `amount` отбрасывается на входе.** Оригинал его не
//!    валидирует нигде, и при `amount < 0` знаменатель `1+w` может обнулиться,
//!    после чего цены улетают (спека §10). Воспроизводить нечего: это дыра, а
//!    не механика.
//! 4. **Статистика `stat.resbuy`/`stat.ressell` (res.script:335-336)** —
//!    ведётся, см. [`crate::stats`]: долг записи `sim.statistics` закрыт.
//! 5. **Мёртвые поля `buytime`/`selltime`** (`TEconomy`, dmscript.global:1928,
//!    1931) не перенесены: единственный код, который их читал, закомментирован
//!    (res.script:279-286).

use crate::building::BuildingId;
use crate::class::NUM_RESOURCES;
use crate::fx::Fx;
use crate::world::{World, MAX_PLAYERS};
use serde::{Deserialize, Serialize};

/// `1/gc_economy_exp`: вес сделки `gc_economy_exp = 0.00002`
/// (dmscript.global:810) — точная дробь `1/50000`, поэтому весь сдвиг курса
/// считается целыми (спека §8.5б).
pub const TRADE_WEIGHT_DEN: i128 = 50_000;

/// Знаменатель шага возврата к номиналу за тик:
/// `deltatime*0.025*max(1, dlt*0.01)` при `deltatime = 1/20`
/// (res.script:291) = `max(100, dlt)/80000`.
pub const NORMALIZE_DEN: i128 = 80_000;

/// Нижняя граница множителя скорости: `MaxFloat(1, garr_res_dlt*0.01)`
/// (res.script:291) — то же самое, что `max(100, dlt)` в числителе.
pub const DLT_FLOOR: i64 = 100;

/// `ClampInt(r - garr_res_trg[i], 1, 1000)` (res.script:262).
pub const DLT_CLAMP: (i64, i64) = (1, 1000);

/// Знаменатель сглаживания притока: `Lerp(..., deltatime)` при `deltatime`
/// в тиках (res.script:262) — 20 тиков в секунде.
pub const SMOOTH_DEN: i64 = crate::TICK_RATE as i64;

/// Точное десятичное значение → `Fx`. Числитель/знаменатель — целые, деление
/// над битами: `bits = (num << 32) / den`. Усечение к нулю, ошибка < 2⁻³².
fn fx(num: i128, den: i128) -> Fx {
    debug_assert!(den > 0);
    Fx::from_bits(((num << 32) / den) as i64)
}

/// Цены одного ресурса — `TEconomy` оригинала (dmscript.global:1923-1936) без
/// мёртвых `buytime`/`selltime` и без `buyexp`/`sellexp` (у всех ресурсов они
/// равны `gc_economy_exp`, res.script:243-246 — константа [`TRADE_WEIGHT_DEN`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourcePrice {
    pub buy_min: Fx,
    pub buy_def: Fx,
    pub buy_max: Fx,
    pub sell_min: Fx,
    pub sell_def: Fx,
    pub sell_max: Fx,
    /// Текущая цена покупки.
    pub buy: Fx,
    /// Текущая цена продажи.
    pub sell: Fx,
}

impl ResourcePrice {
    /// `buycost := buycostdef; sellcost := sellcostdef` (res.script:247-248).
    fn new(buy: [Fx; 3], sell: [Fx; 3]) -> Self {
        ResourcePrice {
            buy_min: buy[0],
            buy_def: buy[1],
            buy_max: buy[2],
            sell_min: sell[0],
            sell_def: sell[1],
            sell_max: sell[2],
            buy: buy[1],
            sell: sell[1],
        }
    }
}

/// Курс партии: цены всех ресурсов плюс сглаженный приток (`garr_res_dlt`,
/// `garr_res_trg` — dmscript.global:2344-2345). Часть [`crate::World`],
/// значит снапшота и state-hash.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Economy {
    prices: [ResourcePrice; NUM_RESOURCES],
    /// `garr_res_dlt[i]` — целочисленное экспоненциальное сглаживание
    /// прироста ресурса у ВСЕХ слотов игроков (res.script:262).
    dlt: [i64; NUM_RESOURCES],
    /// `garr_res_trg[i]` — сумма ресурса на прошлом тике (res.script:263).
    trg: [i64; NUM_RESOURCES],
}

impl Default for Economy {
    /// `_res_InitEconomy` (res.script:178-250). Дробные значения записаны в
    /// оригинале произведениями и приведены здесь точными десятичными
    /// (спека §5, допущение Д1):
    ///
    /// | ресурс | buy min/def/max | sell min/def/max | ссылка |
    /// |---|---|---|---|
    /// | food | 20 / 25 / 40 | 10.6401285445 / 15.200183635 / 19.7602387255 | res.script:187-197 |
    /// | wood | 40 / 50 / 60 | 20 / 30 / 40 | res.script:200-205 |
    /// | stone | 40 / 50 / 60 | 15.67505968875 / 20.900079585 / 26.12509948125 | res.script:208-215 |
    /// | gold | 140 / 190 / 240 | 80 / 110 / 140 | res.script:218-223 |
    /// | iron | 100 / 140 / 180 | 40 / 60 / 80 | res.script:226-231 |
    /// | coal | 100 / 140 / 180 | 40 / 60 / 80 | res.script:226-231 |
    ///
    /// `sellcostdef` еды — `18.24095*0.8333` (res.script:195; строка 193 с
    /// 18.24095 тут же перетирается — «patch ideas»), границы `*0.7` и `*1.3`
    /// (res.script:196-197). У камня — `19.29725*1.08306` (res.script:213),
    /// границы `*0.75` и `*1.25` (res.script:214-215). Железо и уголь
    /// записаны как `80+20 / 100+40 / 120+60` (res.script:226-228).
    fn default() -> Self {
        let int = |v: i64| Fx::from_num(v);
        // 15.200183635 = 18.24095*0.8333 (res.script:195)
        const FOOD_SELL_DEF: (i128, i128) = (15_200_183_635, 1_000_000_000);
        // 20.900079585 = 19.29725*1.08306 (res.script:213)
        const STONE_SELL_DEF: (i128, i128) = (20_900_079_585, 1_000_000_000);
        let food_sell = [
            // *0.7 (res.script:196) = 10.6401285445
            fx(FOOD_SELL_DEF.0 * 7, FOOD_SELL_DEF.1 * 10),
            fx(FOOD_SELL_DEF.0, FOOD_SELL_DEF.1),
            // *1.3 (res.script:197) = 19.7602387255
            fx(FOOD_SELL_DEF.0 * 13, FOOD_SELL_DEF.1 * 10),
        ];
        let stone_sell = [
            // *0.75 (res.script:214) = 15.67505968875
            fx(STONE_SELL_DEF.0 * 75, STONE_SELL_DEF.1 * 100),
            fx(STONE_SELL_DEF.0, STONE_SELL_DEF.1),
            // *1.25 (res.script:215) = 26.12509948125
            fx(STONE_SELL_DEF.0 * 125, STONE_SELL_DEF.1 * 100),
        ];
        let ints = |a: i64, b: i64, c: i64| [int(a), int(b), int(c)];
        Economy {
            prices: [
                // food (res.script:186-198)
                ResourcePrice::new(ints(20, 25, 40), food_sell),
                // wood (res.script:199-206)
                ResourcePrice::new(ints(40, 50, 60), ints(20, 30, 40)),
                // stone (res.script:207-216)
                ResourcePrice::new(ints(40, 50, 60), stone_sell),
                // gold (res.script:217-224)
                ResourcePrice::new(ints(140, 190, 240), ints(80, 110, 140)),
                // iron (res.script:225-232)
                ResourcePrice::new(ints(100, 140, 180), ints(40, 60, 80)),
                // coal — та же ветка `gc_resource_type_iron, gc_resource_type_coal`
                ResourcePrice::new(ints(100, 140, 180), ints(40, 60, 80)),
            ],
            // `garr_res_dlt[i]:=0; garr_res_trg[i]:=0` (res.script:184)
            dlt: [0; NUM_RESOURCES],
            trg: [0; NUM_RESOURCES],
        }
    }
}

impl Economy {
    /// Цены ресурса; индекс вне диапазона — `None`.
    pub fn price(&self, kind: u8) -> Option<&ResourcePrice> {
        self.prices.get(kind as usize)
    }

    /// `gEconomy[i].buycost`.
    pub fn buy_cost(&self, kind: u8) -> Fx {
        self.prices[kind as usize % NUM_RESOURCES].buy
    }

    /// `gEconomy[i].sellcost`.
    pub fn sell_cost(&self, kind: u8) -> Fx {
        self.prices[kind as usize % NUM_RESOURCES].sell
    }

    /// `garr_res_dlt[i]` — множитель скорости возврата к номиналу.
    pub fn delta(&self, kind: u8) -> i64 {
        self.dlt[kind as usize % NUM_RESOURCES]
    }

    /// `garr_res_trg[i]` (res.script:263) — снимок суммы ресурса по ВСЕМ 12
    /// слотам, сделанный курсом в конце прошлого тика.
    ///
    /// Наблюдаемая величина порядка тика: курс считает её ПОСЛЕ содержания
    /// армии (`upkeep::run`, `progress.inc:146-147`), поэтому снимок обязан
    /// совпадать с суммой казны уже за вычетом расхода
    /// (`docs/spec/consume-famine.md` §7.1 п. 2, §10.9б).
    pub fn total(&self, kind: u8) -> i64 {
        self.trg[kind as usize % NUM_RESOURCES]
    }

    /// `_res_MarketCalculateBuyAmount` (res.script:311-316):
    /// `floor(amount * sellcost[sell] / buycost[buy])`.
    ///
    /// Считается целыми над битами `Fx`: масштаб 2³² сокращается, деление в
    /// Rust усекает к нулю, что при `amount >= 0` и есть `floor`.
    /// Неизвестный ресурс или `amount <= 0` — ноль.
    pub fn quote(&self, sell: u8, buy: u8, amount: i64) -> i64 {
        let (Some(s), Some(b)) = (self.price(sell), self.price(buy)) else {
            return 0;
        };
        if amount <= 0 {
            return 0;
        }
        let (s, b) = (i128::from(s.sell.to_bits()), i128::from(b.buy.to_bits()));
        if b <= 0 {
            // Недостижимо: buycostmin у всех ресурсов положителен.
            return 0;
        }
        let out = i128::from(amount) * s / b;
        out.clamp(0, i128::from(i64::MAX)) as i64
    }

    /// Сдвиг одной цены к цели `target` с весом `n` (спека §8.2):
    /// `p' = (p + T*w)/(1+w)`, где `w = n/50000`. Это выпуклая комбинация `p`
    /// и `T` при `n >= 0`, поэтому отдельного клипа по `min`/`max` не нужно —
    /// его нет и в оригинале.
    fn shift(p: &mut Fx, target: Fx, n: i64) {
        debug_assert!(n >= 0, "вес сделки не может быть отрицательным");
        let n = i128::from(n.max(0));
        let bits = i128::from(p.to_bits()) * TRADE_WEIGHT_DEN + i128::from(target.to_bits()) * n;
        *p = Fx::from_bits((bits / (TRADE_WEIGHT_DEN + n)) as i64);
    }

    /// Сдвиг курса после сделки — вторая половина `_res_MarketTradeResources`
    /// (res.script:337-342). Порядок дословный: сначала ОБЕ цены купленного
    /// ресурса с весом `buy_amount` (к `*costmax`), потом ОБЕ цены проданного
    /// с весом `sell_amount` (к `*costmin`).
    ///
    /// Веса у сторон РАЗНЫЕ (`buyamount` против `sellamount`) — это не опечатка
    /// оригинала, а его арифметика. Опечатка там другая: res.script:340 берёт
    /// `sellexp` у **buyres**, а не у `sellres`. В шиппящейся игре это ни на
    /// что не влияет — все `exp` равны `gc_economy_exp` (res.script:243-246),
    /// — но если бы значения разошлись, повторять надо было бы именно так.
    ///
    /// Публична ради тестов планки `data`: сдвиг курса проверяется на голом
    /// [`Economy`], без тика мира (иначе к результату успевает примешаться шаг
    /// возврата к номиналу). Изменить курс матча этим нельзя — `&mut Economy`
    /// из [`World`] наружу не отдаётся.
    pub fn apply_trade(&mut self, sell: u8, buy: u8, sell_amount: i64, buy_amount: i64) {
        let (s, b) = (sell as usize, buy as usize);
        let (max_buy, max_sell) = (self.prices[b].buy_max, self.prices[b].sell_max);
        Self::shift(&mut self.prices[b].buy, max_buy, buy_amount);
        Self::shift(&mut self.prices[b].sell, max_sell, buy_amount);
        // Продажа ресурса в себя (sell == buy) допустима: UI её запрещает
        // (`bnotsameres`, showunitcontrol.inc:1176), симуляция — нет. Тогда
        // второй шаг идёт по УЖЕ ОБНОВЛЁННОЙ цене — как в оригинале.
        let (min_sell, min_buy) = (self.prices[s].sell_min, self.prices[s].buy_min);
        Self::shift(&mut self.prices[s].sell, min_sell, sell_amount);
        Self::shift(&mut self.prices[s].buy, min_buy, sell_amount);
    }
}

/// Округление к ближайшему, «.5» — к чётному (семантика `Round` Delphi;
/// спека §11, допущение Д3). `n >= 0`, `d > 0`.
fn round_half_even(n: i64, d: i64) -> i64 {
    debug_assert!(n >= 0 && d > 0);
    let (q, r) = (n / d, n % d);
    let twice = 2 * r;
    if twice > d || (twice == d && q % 2 != 0) {
        q + 1
    } else {
        q
    }
}

/// `_res_ProcessEconomy(deltatime)` (res.script:270-309) — один тик:
/// сглаживание притока, затем возврат цен к номиналу.
///
/// Ставится в тике ПОСЛЕ всех начислений ресурсов: в оригинале приток
/// считается по уже сложившимся `gPlayer[j].res[i]` (res.script:261).
pub(crate) fn run(w: &mut World) {
    // ---- _res_CalcDeltaResources (res.script:252-268) --------------------
    // Условие «раз в секунду» в оригинале закомментировано (`gflt_res_dlt>0{1}`,
    // res.script:256), то есть пересчёт идёт каждый тик.
    for i in 0..NUM_RESOURCES {
        // Сумма по ВСЕМ 12 слотам (gc_MaxPlayerCount, res.script:261) —
        // включая пустые: у них нули.
        let mut r: i64 = 0;
        for owner in 0..MAX_PLAYERS {
            r = r.saturating_add(w.resources(owner as u8)[i]);
        }
        let e = w.economy_mut();
        let c = r.saturating_sub(e.trg[i]).clamp(DLT_CLAMP.0, DLT_CLAMP.1);
        // Lerp(a, b, t) = a + (b-a)*t при t = 1/20 ⇒ (a*19 + b)/20.
        e.dlt[i] = round_half_even(e.dlt[i] * (SMOOTH_DEN - 1) + c, SMOOTH_DEN);
        e.trg[i] = r;
    }

    // ---- возврат к номиналу (res.script:287-307) -------------------------
    let e = w.economy_mut();
    for i in 0..NUM_RESOURCES {
        // dt = max(100, dlt)/80000 за тик; ветки «выше номинала» и «ниже» в
        // оригинале раздельные, но знак разности учитывает их обе, а третий и
        // четвёртый `if` недостижимы при dt <= 1/80 (спека §8.3).
        let m = i128::from(e.dlt[i].max(DLT_FLOOR));
        let p = &mut e.prices[i];
        normalize(&mut p.buy, p.buy_def, p.buy_min, p.buy_max, m);
        normalize(&mut p.sell, p.sell_def, p.sell_min, p.sell_max, m);
    }
}

/// Один шаг возврата цены к номиналу с клипом в `[min, max]`
/// (`Clamp(...)`, res.script:294, 298).
fn normalize(p: &mut Fx, def: Fx, min: Fx, max: Fx, m: i128) {
    let cur = i128::from(p.to_bits());
    let step = (i128::from(def.to_bits()) - cur) * m / NORMALIZE_DEN;
    let next = (cur + step).clamp(i128::from(min.to_bits()), i128::from(max.to_bits()));
    *p = Fx::from_bits(next as i64);
}

/// Почему сделка не состоялась. Возвращается ради клиента и тестов: сама
/// команда при отказе не делает НИЧЕГО (частичных списаний не бывает).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TradeError {
    /// Индекс ресурса вне 0..[`NUM_RESOURCES`] (у нас нет `gc_resource_type_none`).
    BadResource,
    /// `amount <= 0` — оригинал такую заявку не валидирует, мы отбрасываем.
    BadAmount,
    /// Здание мертво, недостроено или не рынок (`objprop.bmarket`,
    /// unit.script:2193). Осознанное отступление, см. док модуля.
    NoMarket,
}

/// Что даст сделка: владелец рынка, урезанный объём продажи и объём покупки.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TradePlan {
    /// Владелец рынка — он и есть адресат сделки.
    pub owner: u8,
    /// `sellamount` после урезания по остатку (res.script:325-326).
    pub sell_amount: i64,
    /// `buyamount` по ТЕКУЩЕМУ курсу (res.script:327).
    pub buy_amount: i64,
}

/// Полный вердикт сделки — ровно тот, что применит [`crate::Command::Trade`].
/// Проверка чистая, без эффектов: существует ради клиента (предпросмотр
/// панели рынка) и ради того, чтобы своей копии правил в клиенте не было.
pub fn check(
    w: &World,
    market: BuildingId,
    sell: u8,
    buy: u8,
    amount: i64,
) -> Result<TradePlan, TradeError> {
    if (sell as usize) >= NUM_RESOURCES || (buy as usize) >= NUM_RESOURCES {
        return Err(TradeError::BadResource);
    }
    if amount <= 0 {
        return Err(TradeError::BadAmount);
    }
    // Отступление от оригинала: живой достроенный рынок обязателен.
    let owner = match w.building(market) {
        Some(b) if b.built => {
            let bc = &w.building_classes[b.class as usize];
            if !bc.bmarket {
                return Err(TradeError::NoMarket);
            }
            b.owner
        }
        _ => return Err(TradeError::NoMarket),
    };
    let stock = w.resources(owner)[sell as usize];
    let sell_amount = amount.min(stock.max(0));
    Ok(TradePlan {
        owner,
        sell_amount,
        buy_amount: w.economy().quote(sell, buy, sell_amount),
    })
}

/// `_res_MarketTradeResources` (res.script:318-344) — сделка одного игрока.
///
/// Порядок дословный: объём считается по СТАРЫМ ценам (res.script:327), потом
/// начисляются ресурсы (res.script:331-332), потом двигается курс
/// (res.script:337-342). Внутри одной сделки курс не «съезжает».
///
/// Заявка больше остатка молча урезается до остатка (res.script:325-326) —
/// сообщения игроку в оригинале нет (спека §11, допущение Д7). Пустая сделка
/// (ресурса нет вовсе либо курс дал ноль) курс не двигает: веса нулевые, а
/// `(p + T*0)/(1+0) = p`.
///
/// Возврат — сколько куплено (`Result := buyamount`, res.script:343).
pub(crate) fn trade(
    w: &mut World,
    market: BuildingId,
    sell: u8,
    buy: u8,
    amount: i64,
) -> Result<i64, TradeError> {
    let plan = check(w, market, sell, buy, amount)?;
    w.add_resource(plan.owner, buy, plan.buy_amount);
    w.add_resource(plan.owner, sell, -plan.sell_amount);
    // `stat.resbuy[buyres] += buyamount; stat.ressell[sellres] += sellamount`
    // (res.script:335-336) — обе строки стоят ДО сдвига курса и считаются по
    // объёмам сделки, а не по заявке.
    w.stat_mut(plan.owner)
        .add_trade(sell, buy, plan.sell_amount, plan.buy_amount);
    w.economy_mut()
        .apply_trade(sell, buy, plan.sell_amount, plan.buy_amount);
    Ok(plan.buy_amount)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Точное десятичное число как биты `Fx` — эталон тестов, посчитанный
    /// НЕЗАВИСИМО от кода модуля (числа взяты из спеки, не из [`Economy`]).
    fn bits(num: i128, den: i128) -> i64 {
        ((num << 32) / den) as i64
    }

    /// Допуск сравнений цен: усечение к нулю в переводе константы и в самом
    /// пересчёте даёт не больше пары младших битов `Fx` (2⁻³² каждый).
    fn near(actual: Fx, expected: i64, what: &str) {
        let d = (i128::from(actual.to_bits()) - i128::from(expected)).abs();
        assert!(
            d <= 4,
            "{what}: bits {} != {expected} (Δ {d})",
            actual.to_bits()
        );
    }

    /// Стартовые курсы — таблица спеки §5 (res.script:186-248).
    #[test]
    fn start_prices_match_res_script() {
        let e = Economy::default();
        let int = |v: i64| Fx::from_num(v);
        // Целые значения обязаны совпасть ТОЧНО.
        for (kind, buy, sell) in [
            (crate::economy::RES_WOOD, [40, 50, 60], [20, 30, 40]),
            (crate::economy::RES_GOLD, [140, 190, 240], [80, 110, 140]),
            (crate::economy::RES_IRON, [100, 140, 180], [40, 60, 80]),
            (crate::economy::RES_COAL, [100, 140, 180], [40, 60, 80]),
        ] {
            let p = e.price(kind).unwrap();
            assert_eq!(
                (p.buy_min, p.buy_def, p.buy_max),
                (int(buy[0]), int(buy[1]), int(buy[2])),
                "buy {kind}"
            );
            assert_eq!(
                (p.sell_min, p.sell_def, p.sell_max),
                (int(sell[0]), int(sell[1]), int(sell[2])),
                "sell {kind}"
            );
        }
        // Еда: buy целый, sell — произведение res.script:195-197.
        let f = e.price(crate::economy::RES_FOOD).unwrap();
        assert_eq!(
            (f.buy_min, f.buy_def, f.buy_max),
            (int(20), int(25), int(40))
        );
        near(
            f.sell_def,
            bits(15_200_183_635, 1_000_000_000),
            "food sell def",
        );
        near(
            f.sell_min,
            bits(106_401_285_445, 10_000_000_000),
            "food sell min",
        );
        near(
            f.sell_max,
            bits(197_602_387_255, 10_000_000_000),
            "food sell max",
        );
        // Камень: res.script:213-215.
        let s = e.price(crate::economy::RES_STONE).unwrap();
        assert_eq!(
            (s.buy_min, s.buy_def, s.buy_max),
            (int(40), int(50), int(60))
        );
        near(
            s.sell_def,
            bits(20_900_079_585, 1_000_000_000),
            "stone sell def",
        );
        near(
            s.sell_min,
            bits(1_567_505_968_875, 100_000_000_000),
            "stone sell min",
        );
        near(
            s.sell_max,
            bits(2_612_509_948_125, 100_000_000_000),
            "stone sell max",
        );
        // Текущие цены на старте = номинал (res.script:247-248).
        for i in 0..NUM_RESOURCES {
            let p = &e.prices[i];
            assert_eq!((p.buy, p.sell), (p.buy_def, p.sell_def), "ресурс {i}");
        }
        // Приток обнулён (res.script:184).
        assert_eq!(e.dlt, [0; NUM_RESOURCES]);
        assert_eq!(e.trg, [0; NUM_RESOURCES]);
    }

    /// Округление `Round` — к ближайшему, «.5» к чётному (допущение Д3).
    #[test]
    fn round_is_half_to_even() {
        assert_eq!(round_half_even(10, 20), 0, "0.5 → 0 (чётное)");
        assert_eq!(round_half_even(30, 20), 2, "1.5 → 2 (чётное)");
        assert_eq!(round_half_even(11, 20), 1);
        assert_eq!(round_half_even(9, 20), 0);
        assert_eq!(round_half_even(50, 20), 2, "2.5 → 2");
        assert_eq!(round_half_even(70, 20), 4, "3.5 → 4");
    }
}
