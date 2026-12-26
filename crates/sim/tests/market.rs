//! Рынок: курс, объём сделки, сдвиг курса, возврат к номиналу.
//!
//! Планка сверки — `data`, спека `docs/spec/market.md`. Все числа взяты из
//! `data\scripts\lib\res.script` и `data\scripts\dmscript.global` Steam-копии,
//! ссылки `файл:строка` стоят у каждого.

use sim::economy::{RES_FOOD, RES_GOLD, RES_STONE, RES_WOOD};
use sim::market::TradeError;
use sim::{BuildingClass, BuildingId, Command, Footprint, Fx, Map, World, NUM_RESOURCES};

/// Класс рынка: `objprop.bmarket := True` (unit.script:2193), hp 4000
/// (unit.script:2191). Футпринт условный — геометрия сделке безразлична.
fn market_class() -> BuildingClass {
    let mut c = BuildingClass::simple("eurmar", 4000, Footprint::rect(4, 4));
    c.bmarket = true;
    c.price = [0, 450, 0, 0, 0, 0]; // unit.script:2192
    c
}

/// Здание того же размера, но НЕ рынок — для проверки отказа.
fn not_market() -> BuildingClass {
    BuildingClass::simple("eursto", 10_000, Footprint::rect(4, 4))
}

/// Мир с рынком игрока 0 в (8,8); классы: 0 — рынок, 1 — не рынок.
fn world_with_market(res: [i64; NUM_RESOURCES]) -> (World, BuildingId) {
    let mut w = World::new(1, Map::open(64, 64), Vec::new())
        .with_building_classes(vec![market_class(), not_market()]);
    w.set_resources(0, res);
    let id = w
        .place_building(0, 0, Map::tile_center(8, 8))
        .expect("рынок встал");
    (w, id)
}

fn rich() -> [i64; NUM_RESOURCES] {
    [1_000_000; NUM_RESOURCES]
}

/// Точное десятичное число как биты `Fx` — эталон, посчитанный независимо от
/// кода ядра.
fn bits(num: i128, den: i128) -> i64 {
    ((num << 32) / den) as i64
}

/// Допуск сравнения цен: перевод десятичной константы в `Fx` и сам пересчёт
/// усекают к нулю, каждый не больше чем на один младший бит (2⁻³²).
/// Измеренные судьёй Δ — 0 и 1 бит, поэтому допуск ровно 1.
fn near(actual: Fx, expected: i64, what: &str) {
    let d = (i128::from(actual.to_bits()) - i128::from(expected)).abs();
    assert!(
        d <= 1,
        "{what}: bits {} != {expected} (Δ {d} мл. битов Fx)",
        actual.to_bits()
    );
}

// ---- объём сделки --------------------------------------------------------

/// `_res_MarketCalculateBuyAmount` (res.script:311-316) — пол от точного
/// отношения `sellcost[A]/buycost[B]` на стартовых курсах. Таблица спеки §5.1:
/// сколько даёт продажа 1000 единиц.
#[test]
fn quote_table_on_start_prices() {
    let (w, _) = world_with_market(rich());
    // строки — что продаём, столбцы — что покупаем (food, wood, stone, gold, iron, coal)
    let table: [[i64; 6]; 6] = [
        [608, 304, 304, 80, 108, 108],     // food  (sellcostdef 15.200183635)
        [1200, 600, 600, 157, 214, 214],   // wood  (30)
        [836, 418, 418, 110, 149, 149],    // stone (20.900079585)
        [4400, 2200, 2200, 578, 785, 785], // gold  (110)
        [2400, 1200, 1200, 315, 428, 428], // iron  (60)
        [2400, 1200, 1200, 315, 428, 428], // coal  (60)
    ];
    for (sell, row) in table.iter().enumerate() {
        for (buy, expect) in row.iter().enumerate() {
            assert_eq!(
                w.market_quote(sell as u8, buy as u8, 1000),
                *expect,
                "1000 ресурса {sell} → ресурс {buy}"
            );
        }
    }
    // Спека §13.1: половина лота даёт ровно половину (частное 40.0002 → 40).
    assert_eq!(w.market_quote(RES_FOOD, RES_GOLD, 500), 40);
    // Пустая заявка — ноль, без паники.
    assert_eq!(w.market_quote(RES_FOOD, RES_GOLD, 0), 0);
    assert_eq!(w.market_quote(RES_FOOD, RES_GOLD, -100), 0);
    // Ресурса `none` у нас нет: индекс вне диапазона даёт ноль.
    assert_eq!(w.market_quote(9, RES_GOLD, 1000), 0);
}

/// `floor` в res.script:315 — вниз, а не к ближайшему: 1000 food за gold даёт
/// 80 при точном частном 80.00096..., а 1249 food — 18 золота при 18.99...
#[test]
fn quote_rounds_down_at_the_integer_boundary() {
    let (w, _) = world_with_market(rich());
    // 15.200183635/190 = 0.08000096650...; переход через целое ищем перебором.
    let mut prev = 0;
    for amount in 1..2000i64 {
        let q = w.market_quote(RES_FOOD, RES_GOLD, amount);
        assert!(q == prev || q == prev + 1, "объём растёт по единице");
        // Пол от точной дроби: сверяемся рациональной арифметикой по
        // ДЕСЯТИЧНЫМ числам res.script:195 и :219, а не по битам Fx.
        let exact = i128::from(amount) * 15_200_183_635 / (190 * 1_000_000_000);
        assert_eq!(i128::from(q), exact, "amount={amount}");
        prev = q;
    }
}

// ---- сдвиг курса ---------------------------------------------------------

/// Контрольный пример спеки §9 и §13.2: продажа 100 000 еды за золото на
/// стартовых курсах. `w = n/50000` (res.script:337, 340), цели — `*costmax`
/// у купленного и `*costmin` у проданного (res.script:338-342).
///
/// Вес стороны покупки — `buyamount` (8000), стороны продажи — `sellamount`
/// (100 000): в оригинале они РАЗНЫЕ.
#[test]
fn trade_moves_prices_exactly_as_res_script() {
    let (mut w, mar) = world_with_market([1_000_000, 0, 0, 0, 0, 0]);
    w.step(&[Command::Trade {
        market: mar,
        sell: RES_FOOD,
        buy: RES_GOLD,
        amount: 100_000,
    }]);

    // Объём: floor(100000*15.200183635/190) = 8000 (точное частное 8000.0966).
    assert_eq!(w.resources(0)[RES_GOLD as usize], 8000);
    assert_eq!(w.resources(0)[RES_FOOD as usize], 900_000);

    // Курс к моменту проверки уже прошёл ОДИН шаг возврата к номиналу
    // (`market::run` в конце тика), он не больше 1/800 разрыва. Направление
    // проверяем здесь, точные значения сдвига — ниже, на голой Economy.
    let e = w.economy();
    assert!(e.buy_cost(RES_GOLD) > Fx::from_num(196));
    assert!(e.sell_cost(RES_FOOD) < Fx::from_num(13));

    // План сделки — тот же, что применит команда.
    let (w2, mar2) = world_with_market([1_000_000, 0, 0, 0, 0, 0]);
    let plan = w2.can_trade(mar2, RES_FOOD, RES_GOLD, 100_000).unwrap();
    assert_eq!((plan.sell_amount, plan.buy_amount), (100_000, 8000));

    // Точные ожидания спеки §9 (рациональная форма, знаменатель 50000+n):
    // buycost[gold]'  = (190*50000 + 240*8000)   / 58000  = 196.89655172413794
    // sellcost[gold]' = (110*50000 + 140*8000)   / 58000  = 114.13793103448276
    // sellcost[food]' = (15.200183635*50000 + 10.6401285445*100000) / 150000
    //                 = 12.160146908
    // buycost[food]'  = (25*50000 + 20*100000)   / 150000 = 21.666666666666668
    let e = sim::market::Economy::default();
    let mut e2 = e.clone();
    e2.apply_trade(RES_FOOD, RES_GOLD, 100_000, 8000);
    near(
        e2.buy_cost(RES_GOLD),
        bits(11_420_000, 58_000),
        "buycost[gold]",
    );
    near(
        e2.sell_cost(RES_GOLD),
        bits(6_620_000, 58_000),
        "sellcost[gold]",
    );
    near(
        e2.sell_cost(RES_FOOD),
        bits(12_160_146_908, 1_000_000_000),
        "sellcost[food]",
    );
    near(
        e2.buy_cost(RES_FOOD),
        bits(3_250_000, 150_000),
        "buycost[food]",
    );
    // Цены прочих ресурсов сделка не трогает.
    assert_eq!(e2.buy_cost(RES_WOOD), e.buy_cost(RES_WOOD));
    assert_eq!(e2.sell_cost(RES_STONE), e.sell_cost(RES_STONE));
}

/// Купленный ресурс тянется к `*costmax`, проданный — к `*costmin`
/// (res.script:338-342), и ни один не выходит за границы: `(p+T·w)/(1+w)` —
/// выпуклая комбинация, отдельного клипа в оригинале нет (спека §8.2, п.4).
#[test]
fn prices_stay_inside_min_max_forever() {
    let (mut w, mar) = world_with_market([1_000_000_000_000, 0, 0, 0, 0, 0]);
    for _ in 0..200 {
        w.step(&[Command::Trade {
            market: mar,
            sell: RES_FOOD,
            buy: RES_GOLD,
            amount: 1_000_000,
        }]);
        let e = w.economy();
        for i in 0..NUM_RESOURCES as u8 {
            let p = e.price(i).unwrap();
            assert!(p.buy >= p.buy_min && p.buy <= p.buy_max, "buy {i}");
            assert!(p.sell >= p.sell_min && p.sell <= p.sell_max, "sell {i}");
        }
    }
    let e = w.economy();
    let food = e.price(RES_FOOD).unwrap();
    let gold = e.price(RES_GOLD).unwrap();
    // Еду продавали — её цены прижаты к нижним границам, золото покупали —
    // к верхним.
    assert!(food.sell < food.sell_def && food.buy < food.buy_def);
    assert!(gold.buy > gold.buy_def && gold.sell > gold.sell_def);
    assert!(food.sell >= food.sell_min, "10.6401285445 — пол цены еды");
    assert!(gold.buy <= gold.buy_max, "240 — потолок цены золота");
}

/// Обмен ресурса в себя: UI его запрещает (`bnotsameres`,
/// showunitcontrol.inc:1176), симуляция — нет. Тогда цены ресурса сначала
/// тянутся к `max` весом `buyamount`, потом к `min` весом `sellamount`,
/// ПОСЛЕДОВАТЕЛЬНО по уже обновлённому значению (спека §10).
#[test]
fn selling_a_resource_into_itself_is_a_loss_not_a_crash() {
    let (mut w, mar) = world_with_market([10_000, 0, 0, 0, 0, 0]);
    w.step(&[Command::Trade {
        market: mar,
        sell: RES_FOOD,
        buy: RES_FOOD,
        amount: 1_000,
    }]);
    // floor(1000*15.200183635/25) = 608 (спека §5.1, диагональ)
    assert_eq!(w.resources(0)[RES_FOOD as usize], 10_000 - 1_000 + 608);
}

// ---- курс общий на партию ------------------------------------------------

/// `gEconomy` индексируется ресурсом, не игроком (dmscript.global:2058):
/// сделка игрока 0 меняет курс, который в тот же тик получает игрок 1.
#[test]
fn rate_is_shared_by_the_whole_match() {
    let mut w = World::new(1, Map::open(64, 64), Vec::new())
        .with_building_classes(vec![market_class(), not_market()]);
    w.set_resources(0, [1_000_000, 0, 0, 0, 0, 0]);
    w.set_resources(1, [1_000_000, 0, 0, 0, 0, 0]);
    let a = w.place_building(0, 0, Map::tile_center(8, 8)).unwrap();
    let b = w.place_building(1, 0, Map::tile_center(24, 8)).unwrap();

    let before = w.can_trade(b, RES_FOOD, RES_GOLD, 100_000).unwrap();
    w.step(&[Command::Trade {
        market: a,
        sell: RES_FOOD,
        buy: RES_GOLD,
        amount: 100_000,
    }]);
    let after = w.can_trade(b, RES_FOOD, RES_GOLD, 100_000).unwrap();
    assert_eq!(before.buy_amount, 8000);
    assert!(
        after.buy_amount < before.buy_amount,
        "сделка соседа обязана ухудшить курс: было {}, стало {}",
        before.buy_amount,
        after.buy_amount
    );
    // Ресурсы игрока 1 при этом не тронуты.
    assert_eq!(w.resources(1)[RES_FOOD as usize], 1_000_000);
    assert_eq!(w.resources(1)[RES_GOLD as usize], 0);
}

// ---- крайние случаи ------------------------------------------------------

/// Заявка больше остатка молча урезается (res.script:325-326): 500 еды в
/// казне, заявка на миллион — списывается ровно 500, начисляется 40 золота
/// (спека §13.6).
#[test]
fn short_stock_is_silently_clipped() {
    let (mut w, mar) = world_with_market([500, 0, 0, 0, 0, 0]);
    w.step(&[Command::Trade {
        market: mar,
        sell: RES_FOOD,
        buy: RES_GOLD,
        amount: 1_000_000,
    }]);
    assert_eq!(w.resources(0)[RES_FOOD as usize], 0, "в минус не уходим");
    assert_eq!(w.resources(0)[RES_GOLD as usize], 40);
}

/// Ресурса нет вовсе — сделка пустая: ни ресурсов, ни движения курса
/// (вывод из res.script:325-342, спека §10).
#[test]
fn empty_trade_moves_nothing() {
    let (mut w, mar) = world_with_market([0; NUM_RESOURCES]);
    let before: Vec<Fx> = (0..NUM_RESOURCES as u8)
        .flat_map(|i| [w.economy().buy_cost(i), w.economy().sell_cost(i)])
        .collect();
    w.step(&[Command::Trade {
        market: mar,
        sell: RES_FOOD,
        buy: RES_GOLD,
        amount: 1_000_000,
    }]);
    let after: Vec<Fx> = (0..NUM_RESOURCES as u8)
        .flat_map(|i| [w.economy().buy_cost(i), w.economy().sell_cost(i)])
        .collect();
    assert_eq!(before, after, "пустая сделка курс не двигает");
    assert_eq!(w.resources(0), [0; NUM_RESOURCES]);
}

/// Отступление от оригинала (`coverage/improvements.ron`,
/// `market-validated-in-core`): ядро требует ЖИВОЙ ДОСТРОЕННЫЙ рынок.
#[test]
fn trade_requires_a_live_built_market() {
    let (mut w, mar) = world_with_market(rich());
    // Не рынок (класс 1 — склад).
    let sto = w.place_building(0, 1, Map::tile_center(24, 8)).unwrap();
    assert_eq!(
        w.can_trade(sto, RES_FOOD, RES_GOLD, 1000),
        Err(TradeError::NoMarket)
    );
    // Фундамент рынка — тоже отказ (`bbuilt`, showunitcontrol.inc:727).
    let found = w.place_foundation(0, 0, Map::tile_center(40, 8)).unwrap();
    assert_eq!(
        w.can_trade(found, RES_FOOD, RES_GOLD, 1000),
        Err(TradeError::NoMarket)
    );
    // Заявка с нулевым и отрицательным объёмом.
    assert_eq!(
        w.can_trade(mar, RES_FOOD, RES_GOLD, 0),
        Err(TradeError::BadAmount)
    );
    assert_eq!(
        w.can_trade(mar, RES_FOOD, RES_GOLD, -5),
        Err(TradeError::BadAmount)
    );
    // Ресурс вне диапазона (в оригинале индекс 0 = `none`, у нас его нет).
    assert_eq!(
        w.can_trade(mar, 6, RES_GOLD, 100),
        Err(TradeError::BadResource)
    );

    // Снесённый рынок: команда не делает НИЧЕГО.
    let before = w.resources(0);
    w.demolish_building(mar);
    w.step(&[Command::Trade {
        market: mar,
        sell: RES_FOOD,
        buy: RES_GOLD,
        amount: 1000,
    }]);
    assert_eq!(w.resources(0), before);
    // И через не-рынок тоже.
    w.step(&[Command::Trade {
        market: sto,
        sell: RES_FOOD,
        buy: RES_GOLD,
        amount: 1000,
    }]);
    assert_eq!(w.resources(0), before);
}

// ---- возврат к номиналу --------------------------------------------------

/// `_res_ProcessEconomy` (res.script:287-307): шаг за тик равен
/// `(def − p) * max(100, dlt) / 80000`. При спокойной экономике `dlt <= 100`,
/// то есть шаг — ровно 1/800 разрыва (2.5 % в секунду).
#[test]
fn normalization_step_is_one_eight_hundredth_of_the_gap() {
    let (mut w, mar) = world_with_market([1_000_000, 0, 0, 0, 0, 0]);
    w.step(&[Command::Trade {
        market: mar,
        sell: RES_FOOD,
        buy: RES_GOLD,
        amount: 100_000,
    }]);
    let p = *w.economy().price(RES_GOLD).unwrap();
    let (before, def) = (p.buy.to_bits(), p.buy_def.to_bits());
    assert!(before > def, "золото покупали — цена выше номинала");
    w.step(&[]);
    let after = w.economy().price(RES_GOLD).unwrap().buy.to_bits();
    // dlt считается по ПРИРОСТУ ресурсов; сделка ресурсы уменьшила, поэтому
    // прирост клипается снизу единицей (res.script:262) и множитель = 100.
    let expect = i128::from(before) + (i128::from(def) - i128::from(before)) * 100 / 80_000;
    assert_eq!(i128::from(after), expect, "шаг возврата");
}

/// Полураспад отклонения при `dlt <= 100`: `ln2 / ln(800/799) = 554.1` тика,
/// усечение к нулю чуть замедляет сходимость (спека §9, §13.5).
/// Проверяется диапазоном, а не точкой: точное число зависит от того, где
/// начали, ровно на единицу.
#[test]
fn deviation_half_life_is_about_555_ticks() {
    let (mut w, mar) = world_with_market([1_000_000, 0, 0, 0, 0, 0]);
    w.step(&[Command::Trade {
        market: mar,
        sell: RES_FOOD,
        buy: RES_GOLD,
        amount: 100_000,
    }]);
    let p = *w.economy().price(RES_GOLD).unwrap();
    let gap0 = i128::from(p.buy.to_bits()) - i128::from(p.buy_def.to_bits());
    assert!(gap0 > 0);
    let mut ticks = 0u32;
    loop {
        w.step(&[]);
        ticks += 1;
        let cur = w.economy().price(RES_GOLD).unwrap();
        let gap = i128::from(cur.buy.to_bits()) - i128::from(cur.buy_def.to_bits());
        if gap * 2 <= gap0 {
            break;
        }
        assert!(ticks < 2000, "цена не сходится к номиналу");
    }
    assert!(
        (554..=560).contains(&ticks),
        "полураспад {ticks} тиков, ожидалось около 555"
    );
}

/// Цена сходится к номиналу и останавливается — без осцилляции (спека §13.5).
///
/// «Останавливается» здесь не значит «попадает в `def` бит-в-бит». Шаг
/// возврата усекается к нулю (спека §8.5в), поэтому, когда разрыв становится
/// меньше `80000/max(100,dlt)` младших битов `Fx`, шаг обнуляется и цена
/// замирает НЕ ДОЙДЯ. Потолок остатка — 800 битов = 800/2³² ≈ 1.9·10⁻⁷
/// абсолютной величины (на цене еды 25 это 7.5·10⁻⁹ относительных); на
/// `floor(amount·sellcost/buycost)` это влияет только при заявках порядка
/// сотен миллионов. Разбор — docs/design/m4-market.md.
#[test]
fn price_settles_next_to_default_and_stops() {
    let (mut w, mar) = world_with_market([1_000_000, 0, 0, 0, 0, 0]);
    w.step(&[Command::Trade {
        market: mar,
        sell: RES_FOOD,
        buy: RES_GOLD,
        amount: 100_000,
    }]);
    for _ in 0..20_000 {
        w.step(&[]);
    }
    // Потолок остатка: шаг зануляется при |def − p| * m < 80000, а m >= 100.
    const RESIDUAL: i128 = 80_000 / 100;
    for kind in [RES_FOOD, RES_GOLD] {
        let p = w.economy().price(kind).unwrap();
        for (cur, def, what) in [(p.buy, p.buy_def, "buy"), (p.sell, p.sell_def, "sell")] {
            let d = (i128::from(cur.to_bits()) - i128::from(def.to_bits())).abs();
            assert!(d < RESIDUAL, "{what} ресурса {kind}: остаток {d} битов");
        }
    }
    // Ещё сотня тиков — цена стоит ровно на месте, осцилляции нет.
    let before = *w.economy().price(RES_GOLD).unwrap();
    for _ in 0..100 {
        w.step(&[]);
    }
    assert_eq!(*w.economy().price(RES_GOLD).unwrap(), before);
}

/// `_res_CalcDeltaResources` (res.script:252-268): `garr_res_dlt` — целое
/// экспоненциальное сглаживание прироста, `Lerp(a, b, 1/20) = (a*19+b)/20`
/// с округлением к ближайшему (допущение Д3), приток клипается в [1, 1000].
#[test]
fn delta_smoothing_matches_lerp_and_clamp() {
    let mut w = World::new(1, Map::open(32, 32), Vec::new());
    assert_eq!(w.economy().delta(RES_FOOD), 0, "старт (res.script:184)");

    // Тик 1: у игрока появилась 1000 еды ⇒ прирост 1000 (в клипе),
    // dlt = round((0*19 + 1000)/20) = 50.
    w.set_resources(0, [1000, 0, 0, 0, 0, 0]);
    w.step(&[]);
    assert_eq!(w.economy().delta(RES_FOOD), 50);

    // Тик 2: прироста нет ⇒ ClampInt(0, 1, 1000) = 1,
    // dlt = round((50*19 + 1)/20) = round(47.55) = 48.
    w.step(&[]);
    assert_eq!(w.economy().delta(RES_FOOD), 48);

    // Тик 3: прирост 5000 клипается сверху тысячей,
    // dlt = round((48*19 + 1000)/20) = round(95.6) = 96.
    w.set_resources(0, [6000, 0, 0, 0, 0, 0]);
    w.step(&[]);
    assert_eq!(w.economy().delta(RES_FOOD), 96);

    // Долгий покой сводит dlt к ДЕСЯТИ и ниже не опускает: это неподвижная
    // точка целочисленного Lerp при клипе притока снизу единицей —
    // round((10*19 + 1)/20) = round(9.55) = 10 (res.script:262). На скорость
    // возврата это не влияет: множитель всё равно max(100, dlt).
    for _ in 0..500 {
        w.step(&[]);
    }
    assert_eq!(w.economy().delta(RES_FOOD), 10);

    // Сумма берётся по ВСЕМ 12 слотам (res.script:261): прирост у слота 7
    // виден так же, как у слота 0.
    let mut w = World::new(1, Map::open(32, 32), Vec::new());
    w.set_resources(7, [1000, 0, 0, 0, 0, 0]);
    w.step(&[]);
    assert_eq!(w.economy().delta(RES_FOOD), 50);
}

// ---- снапшот и детерминизм ----------------------------------------------

/// Курс — часть состояния: он входит в снапшот и в state-hash, а
/// сохранение/загрузка посреди партии не меняет ни одной цены (спека §13.7).
#[test]
fn economy_survives_the_snapshot_and_changes_the_hash() {
    let (mut w, mar) = world_with_market(rich());
    let clean = sim::snapshot::state_hash(&w);
    w.step(&[Command::Trade {
        market: mar,
        sell: RES_FOOD,
        buy: RES_GOLD,
        amount: 100_000,
    }]);
    let traded = sim::snapshot::state_hash(&w);
    assert_ne!(clean, traded, "сделка обязана менять state-hash");

    let bytes = sim::snapshot::save(&w).unwrap();
    let mut restored = sim::snapshot::load(&bytes).unwrap();
    assert_eq!(sim::snapshot::state_hash(&restored), traded);
    for i in 0..NUM_RESOURCES as u8 {
        assert_eq!(
            restored.economy().price(i),
            w.economy().price(i),
            "цены {i}"
        );
    }
    // И дальше шагает бит-в-бит так же.
    for _ in 0..50 {
        w.step(&[]);
        restored.step(&[]);
    }
    assert_eq!(
        sim::snapshot::state_hash(&w),
        sim::snapshot::state_hash(&restored)
    );
}

/// Порядок сделок в тике фиксирован порядком команд, и результат
/// воспроизводим: та же последовательность — тот же hash, обратная — другой
/// (спека §13.8).
#[test]
fn trade_order_is_deterministic_and_order_dependent() {
    let run = |reverse: bool| {
        let (mut w, mar) = world_with_market(rich());
        let a = Command::Trade {
            market: mar,
            sell: RES_FOOD,
            buy: RES_GOLD,
            amount: 100_000,
        };
        let b = Command::Trade {
            market: mar,
            sell: RES_WOOD,
            buy: RES_GOLD,
            amount: 100_000,
        };
        w.step(&if reverse { vec![b, a] } else { vec![a, b] });
        (sim::snapshot::state_hash(&w), w.resources(0))
    };
    assert_eq!(run(false), run(false), "повтор даёт то же самое");
    assert_ne!(run(false).0, run(true).0, "порядок сделок наблюдаем");
}

// ---- данные оригинала: само здание рынка --------------------------------

/// Параметры зданий-рынков (unit.script:2189-2203) на РЕАЛЬНЫХ классах из
/// `extracted/buildings.ron`. Заодно проверяется, что `objprop.bmarket`
/// доехал до ядра и стоит ровно у четырёх моделей: во всей `data` флаг
/// присваивается один раз (unit.script:2193).
#[test]
fn real_market_buildings_match_unit_script() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extracted/buildings.ron");
    let Ok(db) = sim::classgen::BuildingDb::load(&path) else {
        eprintln!("skip: {} не сгенерирован", path.display());
        return;
    };
    let classes = sim::classgen::build_buildings(&db);
    let markets: Vec<&BuildingClass> = classes.iter().filter(|c| c.bmarket).collect();
    let sids: Vec<&str> = markets.iter().map(|c| c.sid.as_str()).collect();
    assert_eq!(sids, ["eurmar", "rusmar", "spamar", "turmar"]);

    let at = |sid: &str| -> &BuildingClass {
        &classes[sim::classgen::building_index(&classes, sid).expect(sid) as usize]
    };
    // eur/rus: 4000 hp, buildtime 750, 450 дерева (unit.script:2191-2192).
    for sid in ["eurmar", "rusmar"] {
        assert_eq!(at(sid).maxhp, 4000, "{sid}: hp");
        assert_eq!(at(sid).buildtime, 750, "{sid}: buildtime");
        assert_eq!(at(sid).price, [0, 450, 0, 0, 0, 0], "{sid}: цена");
    }
    // spa: тот же hp (`default`), buildtime 500 (unit.script:2196).
    assert_eq!(at("spamar").maxhp, 4000);
    assert_eq!(at("spamar").buildtime, 500);
    assert_eq!(at("spamar").price, [0, 450, 0, 0, 0, 0]);
    // tur: 4500 hp, buildtime по умолчанию 750, +150 камня (unit.script:2200-2201).
    assert_eq!(at("turmar").maxhp, 4500);
    assert_eq!(at("turmar").buildtime, 750);
    assert_eq!(at("turmar").price, [0, 450, 150, 0, 0, 0]);
    // buildtime → тики: 750 * 10 / 32 с × 20 тиков/с = 4687 (спека §9: 4687.5).
    assert_eq!(at("eurmar").build_ticks, 4687);
}
