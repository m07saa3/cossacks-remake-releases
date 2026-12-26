//! Рынок бота — `_ai_DoTrade` (`EAI:3006-3163`), кирпич N-K35.
//!
//! `EAI` = `data/scripts/units/global.inc/progresseconomicai.inc`, `G` =
//! `data/scripts/dmscript.global` (те же сокращения, что в
//! [`crate::ai_eco`]). Спека — `docs/spec/ai-skirmish.md` §5.9.
//!
//! Процедура — прямолинейный список правил «продай излишек / докупи
//! недостающее», исполняемый СВЕРХУ ВНИЗ каждый заход экономики. Порядок
//! значим дважды: каждая сделка сразу меняет остатки игрока (следующее
//! условие читает уже новые) и двигает КУРС ([`crate::market`]), поэтому
//! правила перенесены строка в строку, а не пересобраны в таблицу.
//!
//! # Что перенесено
//!
//! * **Разовые сделки старта** (`EAI:3008-3038`) под флагом
//!   [`crate::ai::bot_flag::TRADE_COAL_ONCE`]: «Тысячи» — уголь в дерево и
//!   камень (Россия и Алжир добирают едой, Украина вместо этого продаёт
//!   золото за дерево), «Нормальные» — 1000 угля за еду (Украина 500).
//! * **Сброс излишков** (`EAI:3041-3058`, `EAI:3083-3091`) и **голод**
//!   (`EAI:3059-3065`).
//! * **Национальные ветки быстрого развития** (`EAI:3066-3082`) — Украина,
//!   Турция, Алжир.
//! * **Поздняя игра** `TimeFromStart > 15` (`EAI:3092-3152`): «век» для
//!   Европы, целевые уровни золота/железа/угля и бросок ГПСЧ, размазывающий
//!   продажу камня по трём ресурсам.
//! * **«Не голодать»** (`EAI:3153-3162`): при еде меньше 100 продаётся ТРЕТЬ
//!   самого большого запаса.
//! * Гейт вызова (`EAI:3187-3193`) — в [`crate::ai_eco::pass`].
//!
//! Ловушка §3.6 спеки соблюдена: `not` перед ЧИСЛОМ у интерпретатора GSC —
//! чтение значения, а не отрицание. То есть `if (not res[stone]>220000)`
//! читается «камня больше 220000», а `if not res[gold] < reqGold` — «золота
//! меньше потребности».
//!
//! # Расхождения
//!
//! 1. **Сделке нужен КОНКРЕТНЫЙ рынок.** Оригинал торгует от лица игрока
//!    (`_res_MarketTradeResources(plHnd, …)`, `res.script:320`) и здания не
//!    спрашивает вовсе — гейт «рынок есть» стои́т снаружи (`EAI:3187`). У нас
//!    [`crate::market::trade`] требует живой достроенный рынок (расхождение
//!    заведено пакетом Я1б), поэтому здесь берётся ПЕРВЫЙ такой рынок бота
//!    ([`bot_market`]) — в детерминированном порядке `w.buildings`.
//!    Наблюдаемо это то же самое: и курс, и казна общие для игрока, здание в
//!    сделке ни на что не влияет.
//! 2. **Заявка ноль.** `_res_MarketTradeResources` с `amount = 0` в оригинале
//!    отрабатывает вхолостую (`sellamount = 0`, веса нулевые, курс на месте),
//!    у нас [`crate::market::check`] отвечает `BadAmount`. Итог тождествен —
//!    ни ресурсов, ни курса; ошибка здесь молча глотается ([`sell`]).
//! 3. **Гейт и сделка считают рынок ПО-РАЗНОМУ.** Гейт (`trade_gate` в
//!    [`crate::ai_eco::pass`]) спрашивает роль `ai_role::MARKET` у
//!    ДОСТРОЕННЫХ зданий, [`bot_market`] — флаг класса `bmarket`, тот же, что
//!    проверяет [`crate::market::check`]. У собранного реестра это одно и то
//!    же здание; разойтись они могут только на кривых данных (роль рынка без
//!    `bmarket`), и тогда `do_trade` выйдет в первой же строке — не совершив
//!    ни одной сделки и не взведя даже `trade_coal_once`.
//! 4. **`bprocess`** (`EAI:53`, `EAI:3191`) — «не сетевой клиент и не
//!    реплей». В lockstep-модели симуляция у всех одна и та же, поэтому
//!    условие тождественно истинно (так же читают его остальные ветки бота).
//!
//! * **Ветка «Миллионы»** (`EAI:3195-3212`; кирпич N-K70) — сброс 600000
//!   железа и угля и 400000 камня на первых минутах. Она стои́т ВНЕ
//!   `_ai_DoTrade`, сразу за её вызовом, и живёт здесь же:
//!   [`millions_gate`] и [`do_millions_dump`].
//!
//! # Чего здесь НЕТ (долг)
//!
//! * Долгов по самой процедуре не осталось.
//!
//! # Мелочи, которые стоит помнить
//!
//! * `_ai_GetUnitCount(gc_ai_unit_ba18)` (`EAI:3089`) считается по
//!   ДОСТРОЕННЫМ зданиям роли ([`Enum::count`]) — как и везде в нашем срезе.
//!   Что недостроенное здание в `unitsamount` не попадает, видно не из
//!   `EAI:1702`, а из ветки «рождения» (`EAI:1842-1857`): инкремент там стои́т
//!   под `not bbuilding` (`EAI:1851-1854`). Разбор — у поля
//!   [`crate::ai_eco::Enum::roles`].

use crate::ai::bot_flag;
use crate::ai_eco::{nation_is_europe, time_from_start, Enum, RoleTable};
use crate::ai_eco::{CID_ALG, CID_ENG, CID_RUS, CID_TUR, CID_UKR};
use crate::ai_upg::{unit_current_upg_level, upg, upgrade_done};
use crate::building::BuildingId;
use crate::economy::{RES_COAL, RES_FOOD, RES_GOLD, RES_IRON, RES_STONE, RES_WOOD};
use crate::start::{RESOURCE_START_NORMAL, RESOURCE_START_THOUSANDS};
use crate::world::World;
use data::nation::ai_role;

/// `_ai_GetTimeFromStart(plind) > 15` (`EAI:3092`) — минуты от инициализации
/// бота, гейт поздней игры. Собственного таймера у процедуры нет: она
/// исполняется КАЖДЫЙ заход экономики (`EAI:3191`), то есть раз в
/// [`crate::ai::AI_PERIOD`] тиков.
const LATE_GAME_MINUTES: u64 = 15;

/// Гейт вызова (`EAI:3187-3188`): «рынок есть и ресурсы не миллионы» ИЛИ
/// «рынок есть, миллионы и прошло больше 30 минут».
///
/// Дизъюнкция оригинала свёрнута по общему множителю `markets > 0` —
/// `(m and not M) or (m and M and t>30)` = `m and (not M or t>30)`; clippy
/// иначе справедливо ругается на неминимальное условие.
pub(crate) fn trade_gate(markets: i32, millions: bool, minutes: u64) -> bool {
    markets > 0 && (!millions || minutes > MILLIONS_DELAY_MINUTES)
}

/// `_ai_GetTimeFromStart(plind) > 30` (`EAI:3188`) — на «Миллионах» бот
/// садится за рынок только через полчаса.
const MILLIONS_DELAY_MINUTES: u64 = 30;

// ---- ветка «Миллионы» (`EAI:3195-3212`) ---------------------------------

/// `_ai_GetTimeFromStart(plind) < 10` (`EAI:3197`) — сброс работает только в
/// первые десять минут партии.
const MILLIONS_DUMP_MINUTES: u64 = 10;

/// `_ai_GetTimeFromStart(plInd) < 7` (`EAI:3210`) — камень сбрасывают ещё
/// раньше, в первые семь минут.
const MILLIONS_STONE_MINUTES: u64 = 7;

/// Гейт ветки «Миллионы» (`EAI:3196-3197`): бот европейской нации на уровне
/// ресурсов «Миллионы», рынок уже есть, и прошло меньше десяти минут.
///
/// `bai` — это «игрок бот» (заход экономики бывает только у бота), `bprocess`
/// — расхождение 4 в шапке модуля.
pub(crate) fn millions_gate(europe: bool, millions: bool, minutes: u64, markets: i32) -> bool {
    europe && millions && minutes < MILLIONS_DUMP_MINUTES && markets > 0
}

/// Сброс стартовых «миллионов» (`EAI:3195-3212`) — хвост
/// `_ai_MainConstructionIdeasScript`, СРАЗУ за вызовом `_ai_DoTrade`
/// (`EAI:3187-3193`) и до конца процедуры (`EAI:3215`).
///
/// ```text
/// iron  > 900000 -> продать 600000 железа за золото       EAI:3200-3202
/// coal  > 900000 -> продать 600000 угля за золото         EAI:3205-3207
/// t < 7 и stone > 500000 -> продать 400000 камня          EAI:3210-3211
/// ```
///
/// **Две мёртвые ветки оригинала.** Внутренние `if _ai_NationIsEurope(cid)`
/// (`EAI:3201`, `EAI:3206`) стоя́т ПОД внешним гейтом, который уже требует
/// Европу (`EAI:3197`), поэтому `else`-ветки «железо в камень» (`EAI:3204`) и
/// «уголь в дерево» (`EAI:3209`) недостижимы ни при какой нации. Не
/// переносим и фиксируем: воспроизводить нечего.
///
/// **С `_ai_DoTrade` эта ветка не пересекается по времени.** Торговля на
/// «Миллионах» открывается только после 30-й минуты
/// (`EAI:3188`, [`trade_gate`]), а сброс живёт до 10-й.
pub(crate) fn do_millions_dump(w: &mut World, bot: u8) {
    let Some(market) = bot_market(w, bot) else {
        return;
    };
    // `EAI:3200`
    if res(w, bot, RES_IRON) > 900_000 {
        sell(w, market, RES_IRON, RES_GOLD, 600_000); // `EAI:3202`
    }
    // `EAI:3205`
    if res(w, bot, RES_COAL) > 900_000 {
        sell(w, market, RES_COAL, RES_GOLD, 600_000); // `EAI:3207`
    }
    // `EAI:3210`
    if time_from_start(w, bot) < MILLIONS_STONE_MINUTES && res(w, bot, RES_STONE) > 500_000 {
        sell(w, market, RES_STONE, RES_GOLD, 400_000); // `EAI:3211`
    }
}

/// `_ai_DoTrade` (`EAI:3006-3163`).
///
/// `roles` и `st` — окружение захода из [`crate::ai_eco`]: по ним считаются
/// `_ai_GetUnitCurrentUpgLevel` (`EAI:3067`, `EAI:3069`) и
/// `_ai_GetUnitCount(ba18)` (`EAI:3089`).
pub(crate) fn do_trade(w: &mut World, bot: u8, roles: &RoleTable, st: &Enum) {
    let Some(market) = bot_market(w, bot) else {
        return;
    };
    let cid = w.player(bot).nation;
    let europe = nation_is_europe(cid);
    let start = w.map_options().resource_start;

    // ---- разовые сделки старта (`EAI:3008-3038`) -------------------------
    if !w.player(bot).ai().flag(bot_flag::TRADE_COAL_ONCE) {
        // `EAI:3012`
        if start == RESOURCE_START_THOUSANDS {
            if cid == CID_RUS || cid == CID_ALG {
                sell(w, market, RES_COAL, RES_WOOD, 3000); // `EAI:3016`
                sell(w, market, RES_COAL, RES_STONE, 1500); // `EAI:3017`
                sell(w, market, RES_GOLD, RES_FOOD, 1500); // `EAI:3018`
            } else if cid != CID_UKR {
                sell(w, market, RES_COAL, RES_WOOD, 3000); // `EAI:3023`
                sell(w, market, RES_COAL, RES_STONE, 1500); // `EAI:3024`
            } else {
                // `EAI:3027-3028`: третья ветка проверяет `cid = cid_ukr`
                // ещё раз — после `cid <> cid_ukr` она тождественно истинна.
                sell(w, market, RES_GOLD, RES_WOOD, 2500);
            }
            set_traded(w, bot); // `EAI:3029`
        }
        // `EAI:3031`: НЕ `else`, а второй самостоятельный `if`. При
        // «Миллионах» не срабатывает ни один, флаг остаётся снятым, и блок
        // бесплодно проверяется каждый заход. Перенесено как есть.
        if start == RESOURCE_START_NORMAL {
            // `EAI:3033-3036`
            let amount = if cid != CID_UKR { 1000 } else { 500 };
            sell(w, market, RES_COAL, RES_FOOD, amount);
            set_traded(w, bot); // `EAI:3037`
        }
    }

    // ---- сброс излишков (`EAI:3041-3058`) --------------------------------
    // `EAI:3041`
    if res(w, bot, RES_STONE) > 220_000 && res(w, bot, RES_GOLD) < 100_000 && cid != CID_UKR {
        sell(w, market, RES_STONE, RES_GOLD, 220_000); // `EAI:3042`
    }
    // `EAI:3043`
    if res(w, bot, RES_GOLD) < 50_000 && cid != CID_UKR {
        if res(w, bot, RES_WOOD) > 300_000 {
            sell(w, market, RES_WOOD, RES_GOLD, 200_000); // `EAI:3046`
        }
        if res(w, bot, RES_FOOD) > 300_000 {
            sell(w, market, RES_FOOD, RES_GOLD, 200_000); // `EAI:3048`
        }
    }
    // `EAI:3050-3054`: на водной карте камня держат вдвое больше.
    // `bIsWaterMap` (`EAI:55`) — это `_misc_IsWaterMap` (`misc.script:5464-5467`,
    // `terraintype` в 2..4), но у оригинала есть ЖЁСТКАЯ подмена: в сценарии с
    // именем карты `scemis10`, `netmis2` или `netmis5` флаг ставится в `True`
    // независимо от рельефа (`EAI:57-64`, комментарий автора — «hard code»).
    // К случайным картам это отношения не имеет, поэтому не перенесено.
    let stone_amount = if w.map_options().water_map() {
        65_000
    } else {
        30_000
    };
    // `EAI:3055`
    if res(w, bot, RES_STONE) > stone_amount && europe && !upgrade_done(w, bot, upg::CENTURY) {
        sell(w, market, RES_STONE, RES_GOLD, stone_amount); // `EAI:3056`
    }
    // `EAI:3057`
    if res(w, bot, RES_WOOD) > 35_000 && europe && !upgrade_done(w, bot, upg::CENTURY) {
        sell(w, market, RES_WOOD, RES_GOLD, 35_000); // `EAI:3058`
    }

    // ---- голод (`EAI:3059-3065`) ----------------------------------------
    if w.player(bot).famine() {
        if res(w, bot, RES_WOOD) > 5_000 {
            sell(w, market, RES_WOOD, RES_FOOD, 5_000); // `EAI:3062`
        }
        if res(w, bot, RES_STONE) > 5_000 {
            sell(w, market, RES_STONE, RES_FOOD, 5_000); // `EAI:3064`
        }
    }

    // ---- национальные ветки быстрого развития (`EAI:3066-3082`) ----------
    // Уровни и «сделан ли апгрейд» считаются ОДИН раз на все четыре ветки:
    // `_ai_GetUnitCurrentUpgLevel` (`AIL:2081-2104`) и `_ai_UpgradeIsDoneById`
    // (`EAI:344-348`) — чистые чтения, сделки их ответ не меняют, поэтому
    // вынос за условия наблюдаемо тождествен построчному вызову оригинала.
    let east = cid == CID_UKR || cid == CID_TUR || cid == CID_ALG;
    let musk17 = unit_current_upg_level(w, bot, roles, ai_role::MUSK17, 1);
    let reitar = unit_current_upg_level(w, bot, roles, ai_role::REITAR, 1);
    // `EAI:3067`
    if cid == CID_UKR
        && musk17 == 5
        && res(w, bot, RES_GOLD) > 40_000
        && res(w, bot, RES_COAL) < 40_000
    {
        sell(w, market, RES_GOLD, RES_COAL, 10_000); // `EAI:3068`
    }
    // `EAI:3069`
    if east
        && (musk17 < 6 || reitar < 6)
        && res(w, bot, RES_GOLD) > 40_000
        && res(w, bot, RES_IRON) < 20_000
    {
        sell(w, market, RES_GOLD, RES_IRON, 10_000); // `EAI:3070`
    }
    // `EAI:3071` и `EAI:3077`: общий гейт «конница ещё не докачана».
    let horse_pending =
        !upgrade_done(w, bot, upg::HORSE) || !upgrade_done(w, bot, upg::HORSESWORDS);
    if east && res(w, bot, RES_FOOD) > 100_000 && horse_pending {
        sell(w, market, RES_FOOD, RES_GOLD, 20_000); // `EAI:3073`
        sell(w, market, RES_FOOD, RES_IRON, 30_000); // `EAI:3074`
        sell(w, market, RES_FOOD, RES_COAL, 50_000); // `EAI:3075`
    }
    if east && res(w, bot, RES_STONE) > 100_000 && horse_pending {
        sell(w, market, RES_STONE, RES_GOLD, 25_000); // `EAI:3079`
        sell(w, market, RES_STONE, RES_IRON, 30_000); // `EAI:3080`
        sell(w, market, RES_STONE, RES_COAL, 45_000); // `EAI:3081`
    }

    // ---- излишки еды и европейские излишки (`EAI:3083-3091`) -------------
    if res(w, bot, RES_FOOD) > 150_000 {
        sell(w, market, RES_FOOD, RES_GOLD, 100_000); // `EAI:3084`
    }
    if europe {
        if res(w, bot, RES_STONE) > 500_000 {
            sell(w, market, RES_STONE, RES_GOLD, 400_000); // `EAI:3088`
        }
        // `EAI:3089`
        if res(w, bot, RES_WOOD) > 200_000 && st.count(ai_role::BA18) < 3 {
            sell(w, market, RES_WOOD, RES_GOLD, 200_000); // `EAI:3090`
        }
    }

    // ---- поздняя игра (`EAI:3092-3152`) ----------------------------------
    let minutes = time_from_start(w, bot);
    if minutes > LATE_GAME_MINUTES {
        late_game(w, bot, market, cid, europe, start, minutes);
    }

    // ---- «не голодать» (`EAI:3153-3162`) ---------------------------------
    if res(w, bot, RES_FOOD) < 100 {
        // `EAI:3157-3160`: старт с дерева, обход ВВЕРХ по номерам ресурсов
        // (`gc_resource_type_wood..coal`, `G:793-797`), сравнение СТРОГОЕ —
        // ничья остаётся за меньшим номером.
        let mut best = RES_WOOD;
        for k in RES_WOOD..=RES_COAL {
            if res(w, bot, k) > res(w, bot, best) {
                best = k;
            }
        }
        // `EAI:3161`: треть запаса; `div` Паскаля — усечение к нулю, как `/`.
        let third = res(w, bot, best) / 3;
        sell(w, market, best, RES_FOOD, third);
    }
}

/// Хвост `_ai_DoTrade` под `TimeFromStart > 15` (`EAI:3092-3152`).
fn late_game(
    w: &mut World,
    bot: u8,
    market: BuildingId,
    cid: u8,
    europe: bool,
    start: u8,
    minutes: u64,
) {
    // `EAI:3095`: «век» — Европе на «Тысячах» с золотом на руках.
    if start == RESOURCE_START_THOUSANDS
        && europe
        && res(w, bot, RES_GOLD) > 20_000
        && !upgrade_done(w, bot, upg::CENTURY)
    {
        if res(w, bot, RES_FOOD) < 60_000 {
            sell(w, market, RES_GOLD, RES_FOOD, 5_000); // `EAI:3098`
        }
        if res(w, bot, RES_IRON) < 19_000 && cid == CID_ENG {
            sell(w, market, RES_GOLD, RES_IRON, 5_000); // `EAI:3100`
        }
    }

    // `EAI:3103-3105`: три потребности считаются ОДИНАКОВО.
    let req = (minutes as i64 / 10) * 1000 + 1000;
    // `EAI:3106-3129`: не хватает ресурса — продать 5000 камня, а если камня
    // мало, то 5000 дерева. `else` буквальный (`EAI:3110`, `:3118`, `:3126`):
    // при камне больше 10000 дерево не трогается вовсе. Три блока подряд
    // отличаются только покупаемым ресурсом.
    for kind in [RES_GOLD, RES_IRON, RES_COAL] {
        if res(w, bot, kind) < req {
            if res(w, bot, RES_STONE) > 10_000 {
                sell(w, market, RES_STONE, kind, 5_000);
            } else if res(w, bot, RES_WOOD) > 10_000 {
                sell(w, market, RES_WOOD, kind, 5_000);
            }
        }
    }

    // `EAI:3131`: камня завались — продаём его крупно, а ЧТО купить, решает
    // бросок, взвешенный нехваткой (у золота вес двойной).
    if res(w, bot, RES_STONE) > 200_000 {
        // `EAI:3133-3135`
        let req_big = (5 * (minutes as i64 / 10) * 1000 + 1000).min(65_000);
        // `EAI:3136-3138`
        let d_gold = (req_big - res(w, bot, RES_GOLD)).max(0);
        let d_iron = (req_big - res(w, bot, RES_IRON)).max(0);
        let d_coal = (req_big - res(w, bot, RES_COAL)).max(0);
        let total = d_gold * 2 + d_iron + d_coal; // `EAI:3139`
                                                  // `EAI:3140`: ГПСЧ трогается ТОЛЬКО здесь — при нулевом весе броска
                                                  // нет вовсе, и поток не сдвигается.
        if total > 0 {
            // `EAI:3142`: `floor(RandomExt*total)` из `[0, total)` — это
            // ровно `rng.range(total)` (то же тождество, что в N-K45).
            let rnd = w.rng.range(total as u64) as i64;
            if rnd < d_gold * 2 {
                sell(w, market, RES_STONE, RES_GOLD, 150_000); // `EAI:3144`
            } else if rnd < d_gold * 2 + d_iron {
                sell(w, market, RES_STONE, RES_IRON, 150_000); // `EAI:3147`
            } else {
                sell(w, market, RES_STONE, RES_COAL, 150_000); // `EAI:3149`
            }
        }
    }
}

/// Остаток ресурса игрока (`gPlayer[plind].res[k]`). Читается ЗАНОВО перед
/// каждым условием: сделка выше уже могла его изменить.
fn res(w: &World, bot: u8, kind: u8) -> i64 {
    w.resources(bot)[kind as usize]
}

/// `_res_MarketTradeResources(plHnd, sellres, buyres, amount)`
/// (`res.script:320-344`). Отказ проверки (рынка нет, заявка пустая) —
/// холостой ход, как в оригинале (расхождение 2 в шапке).
fn sell(w: &mut World, market: BuildingId, from: u8, to: u8, amount: i64) {
    let _ = crate::market::trade(w, market, from, to, amount);
}

/// `bFlags[gc_ai_flag_trade_coal_once] := True` (`EAI:3029`, `EAI:3037`).
fn set_traded(w: &mut World, bot: u8) {
    w.player_mut(bot)
        .ai
        .set_flag(bot_flag::TRADE_COAL_ONCE, true);
}

/// Рынок бота для сделки — расхождение 1 в шапке модуля.
///
/// Первый живой ДОСТРОЕННЫЙ рынок в порядке `w.buildings` (порядок появления,
/// он же детерминированный порядок обхода). `bmarket` — тот же признак,
/// который проверяет [`crate::market::check`].
fn bot_market(w: &World, bot: u8) -> Option<BuildingId> {
    w.buildings
        .iter()
        .enumerate()
        .find(|(_, b)| {
            b.alive && b.built && b.owner == bot && w.building_classes[b.class as usize].bmarket
        })
        .map(|(i, b)| BuildingId {
            index: i as u32,
            generation: b.generation,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai_eco::CID_SCO;
    use crate::building::{BuildingClass, Footprint};
    use crate::class::NUM_RESOURCES;
    use crate::fx::V2;
    use crate::map::Map;
    use crate::start::{MapOptions, RESOURCE_START_MILLIONS};

    /// Мир под торговлю: бот с ДОСТРОЕННЫМ рынком и казной по 10000.
    /// `resource_start` задаётся отдельно — от него зависит разовая сделка
    /// старта (`EAI:3012`, `EAI:3031`).
    fn trade_world(cid: u8, start: u8) -> World {
        let mut c =
            BuildingClass::simple(&data::nation::market_sid(cid), 1000, Footprint::rect(2, 2));
        c.price = [0; NUM_RESOURCES];
        c.bmarket = true;
        let mut w = World::new(7, Map::open(64, 64), Vec::new());
        w.building_classes = vec![c];
        w.start_match(&[0, 1]);
        w.player_mut(0).bot = true;
        w.player_mut(0).nation = cid;
        let o = MapOptions {
            resource_start: start,
            ..MapOptions::default()
        };
        w.set_map_options(o);
        w.set_resources(0, [10_000; NUM_RESOURCES]);
        let id = crate::construction::construct_at(&mut w, 0, 0, V2::from_int(20, 20), &[], true)
            .expect("рынок встал");
        w.buildings[id.index as usize].built = true;
        w
    }

    /// Заход торговли с окружением, как в [`crate::ai_eco::pass`].
    fn trade(w: &mut World) {
        let st = crate::ai_eco::enumerate(w, 0);
        let cid = w.player(0).nation;
        let roles = crate::ai_eco::role_table(w, cid);
        do_trade(w, 0, &roles, &st);
        // Купленное ложится в накопитель `setres` и становится тратимым только
        // после `WriteRes` (`writeres.inc:87-91`, [`crate::treasury`]); в тике
        // мира это случается через ≤ 2 тика, здесь — руками, чтобы проверки
        // читали ту же тратимую казну, что и бот.
        w.write_res();
    }

    fn res_of(w: &World, k: u8) -> i64 {
        w.resources(0)[k as usize]
    }

    /// `EAI:3012-3029`: на «Тысячах» бот один раз сбрасывает 3000 угля в
    /// дерево и 1500 в камень — и больше никогда (флаг `trade_coal_once`,
    /// `EAI:3010`, `EAI:3029`).
    #[test]
    fn thousands_start_dumps_coal_once() {
        let mut w = trade_world(0, RESOURCE_START_THOUSANDS);
        trade(&mut w);
        assert_eq!(res_of(&w, RES_COAL), 10_000 - 4500, "3000 + 1500 угля");
        assert!(res_of(&w, RES_WOOD) > 10_000, "дерево куплено");
        assert!(res_of(&w, RES_STONE) > 10_000, "камень куплен");
        assert!(w.player(0).ai().flag(bot_flag::TRADE_COAL_ONCE));

        let coal = res_of(&w, RES_COAL);
        trade(&mut w);
        assert_eq!(res_of(&w, RES_COAL), coal, "второй заход уголь не трогает");
    }

    /// `EAI:3014-3018`: Россия (и Алжир) к тем же двум сделкам добавляет
    /// ТРЕТЬЮ — 1500 золота за еду. Австрия из ветки `EAI:3021-3024` этого не
    /// делает.
    #[test]
    fn russia_also_buys_food_for_gold() {
        let mut w = trade_world(CID_RUS, RESOURCE_START_THOUSANDS);
        trade(&mut w);
        assert_eq!(res_of(&w, RES_GOLD), 10_000 - 1500, "золото ушло за еду");

        let mut aus = trade_world(0, RESOURCE_START_THOUSANDS);
        trade(&mut aus);
        assert_eq!(res_of(&aus, RES_GOLD), 10_000, "у Австрии этой сделки нет");
    }

    /// `EAI:3021-3028`: Украина на «Тысячах» уголь не продаёт вовсе — она
    /// отдаёт 2500 золота за дерево.
    #[test]
    fn ukraine_trades_gold_instead_of_coal() {
        let mut w = trade_world(CID_UKR, RESOURCE_START_THOUSANDS);
        trade(&mut w);
        assert_eq!(res_of(&w, RES_COAL), 10_000, "уголь на месте");
        assert_eq!(res_of(&w, RES_GOLD), 10_000 - 2500, "продано золото");
    }

    /// `EAI:3031-3037`: на «Нормальных» продаётся 1000 угля за еду, у Украины
    /// вдвое меньше.
    #[test]
    fn normal_start_sells_coal_for_food() {
        let mut w = trade_world(0, RESOURCE_START_NORMAL);
        trade(&mut w);
        assert_eq!(res_of(&w, RES_COAL), 10_000 - 1000);

        let mut ukr = trade_world(CID_UKR, RESOURCE_START_NORMAL);
        trade(&mut ukr);
        assert_eq!(res_of(&ukr, RES_COAL), 10_000 - 500, "Украина продаёт 500");
    }

    /// `EAI:3010`, `EAI:3029`, `EAI:3037`: на «Миллионах» разовая сделка не
    /// срабатывает ни в одной ветке и флаг остаётся СНЯТЫМ — блок бесплодно
    /// проверяется каждый заход.
    #[test]
    fn millions_start_never_arms_the_once_flag() {
        let mut w = trade_world(0, RESOURCE_START_MILLIONS);
        trade(&mut w);
        assert_eq!(res_of(&w, RES_COAL), 10_000, "сделки нет");
        assert!(!w.player(0).ai().flag(bot_flag::TRADE_COAL_ONCE));
    }

    /// `EAI:3055-3056`: европейская нация до «века» держит не больше 30000
    /// камня (`EAI:3054`), излишек уходит в золото. На ВОДНОЙ карте порог и
    /// объём вдвое больше — 65000 (`EAI:3052`).
    #[test]
    fn europe_dumps_stone_until_century() {
        let mut w = trade_world(0, RESOURCE_START_MILLIONS);
        w.set_resources(0, [10_000, 10_000, 40_000, 10_000, 10_000, 10_000]);
        trade(&mut w);
        assert_eq!(res_of(&w, RES_STONE), 40_000 - 30_000, "продано 30000");

        let mut sea = trade_world(0, RESOURCE_START_MILLIONS);
        let mut o = sea.map_options();
        o.terrain_type = 2; // `_misc_IsWaterMap` (misc.script:5464-5467)
        sea.set_map_options(o);
        sea.set_resources(0, [10_000, 10_000, 40_000, 10_000, 10_000, 10_000]);
        trade(&mut sea);
        assert_eq!(
            res_of(&sea, RES_STONE),
            40_000,
            "на воде порог 65000 — 40000 камня излишком не считаются"
        );
    }

    /// `EAI:3153-3161`: еды меньше 100 — продаётся ТРЕТЬ самого большого
    /// запаса. Ничья достаётся МЕНЬШЕМУ номеру ресурса (`EAI:3159`,
    /// сравнение строгое), то есть дереву.
    #[test]
    fn starving_bot_sells_a_third_of_the_biggest_stock() {
        let mut w = trade_world(0, RESOURCE_START_MILLIONS);
        // Еда 50, дерево 9000, камень 9000 — ничья, остальные меньше.
        w.set_resources(0, [50, 9_000, 9_000, 100, 100, 100]);
        trade(&mut w);
        assert_eq!(res_of(&w, RES_WOOD), 9_000 - 3_000, "треть дерева");
        assert_eq!(
            res_of(&w, RES_STONE),
            9_000,
            "камень не тронут: ничья за деревом"
        );
        assert!(res_of(&w, RES_FOOD) > 50, "еда куплена");
    }

    /// `EAI:3059-3064`: при голоде дерево и камень выше 5000 идут в еду.
    #[test]
    fn famine_sells_wood_and_stone_for_food() {
        let mut w = trade_world(0, RESOURCE_START_MILLIONS);
        w.set_resources(0, [10_000, 6_000, 6_000, 10_000, 10_000, 10_000]);
        w.player_mut(0).famine = true;
        trade(&mut w);
        assert_eq!(res_of(&w, RES_WOOD), 1_000, "5000 дерева в еду");
        assert_eq!(res_of(&w, RES_STONE), 1_000, "5000 камня в еду");
    }

    /// `EAI:3092`: до 15-й минуты поздний блок молчит, после — покупает
    /// недостающее золото за камень (`EAI:3106-3109`, потребность
    /// `req = 1000` на первой десятиминутке).
    #[test]
    fn late_game_buys_gold_for_stone() {
        let mut w = trade_world(0, RESOURCE_START_MILLIONS);
        // Дерева тоже больше 10000 — значит тест пиннит и ПОРЯДОК веток
        // (`EAI:3108-3112`): камень раньше дерева, `else` буквальный.
        w.set_resources(0, [10_000, 20_000, 20_000, 500, 10_000, 10_000]);
        trade(&mut w);
        assert_eq!(res_of(&w, RES_STONE), 20_000, "15 минут ещё не прошло");

        // `_ai_GetTimeFromStart` — целые минуты от `init_tick` (1200 тиков).
        w.tick = 16 * 20 * 60;
        trade(&mut w);
        assert_eq!(
            res_of(&w, RES_STONE),
            20_000 - 5_000,
            "5000 камня за золото"
        );
        assert_eq!(
            res_of(&w, RES_WOOD),
            20_000,
            "дерево не трогали: сработал `else`"
        );
    }

    /// `EAI:3140-3149`: вес нехватки решает, ЧТО купить за камень. При
    /// нулевой нехватке золота и железа весь вес у угля, и обе границы
    /// (`rnd < dGold*2`, `rnd < dGold*2+dIron`) ложны при ЛЮБОМ броске —
    /// тест пиннит границы, а не сам ГПСЧ.
    ///
    /// Нация — Шотландия (`EAI:313-316`: не Европа и не «восток»), чтобы до
    /// броска не сработали европейские сбросы камня (`EAI:3055`, `EAI:3087`);
    /// золота ровно 100000, поэтому молчит и `EAI:3041`.
    #[test]
    fn stone_surplus_goes_where_the_weight_is() {
        let mut w = trade_world(CID_SCO, RESOURCE_START_MILLIONS);
        // 16-я минута: `req = 2000` (`EAI:3103`), `reqBig = 6000`
        // (`EAI:3133`). Камня больше 200000 (`EAI:3131`), золота и железа
        // выше `reqBig`, угля ровно `req` — не мало для `EAI:3122`, но мало
        // для `EAI:3138`.
        w.set_resources(0, [10_000, 500, 300_000, 100_000, 70_000, 2_000]);
        w.tick = 16 * 20 * 60;
        trade(&mut w);
        assert!(res_of(&w, RES_COAL) > 2_000, "куплен уголь");
        assert_eq!(
            res_of(&w, RES_STONE),
            300_000 - 150_000,
            "продано ровно 150000 камня"
        );
    }

    /// `EAI:3187-3188`: без рынка не торгуют вовсе, а на «Миллионах» — только
    /// после 30-й минуты. Гейт пиннится отдельно от сделок: он живёт в
    /// [`crate::ai_eco::pass`], где сцены дороже.
    #[test]
    fn the_gate_needs_a_market_and_waits_out_the_millions() {
        assert!(!trade_gate(0, false, 99), "рынка нет — торговли нет");
        assert!(trade_gate(1, false, 0), "не миллионы — торгуют сразу");
        assert!(
            !trade_gate(1, true, 30),
            "миллионы: ровно 30 минут ещё рано"
        );
        assert!(trade_gate(1, true, 31), "миллионы: после 30-й минуты можно");
    }

    // ---- ветка «Миллионы» (кирпич N-K70) ---------------------------------

    /// Заход сброса с гейтом, как в [`crate::ai_eco::pass`].
    fn dump(w: &mut World) {
        let st = crate::ai_eco::enumerate(w, 0);
        let cid = w.player(0).nation;
        if millions_gate(
            crate::ai_eco::nation_is_europe(cid),
            w.map_options().millions(),
            time_from_start(w, 0),
            st.count(ai_role::MARKET),
        ) {
            do_millions_dump(w, 0);
        }
        // Догон казны — по той же причине, что и в `trade`.
        w.write_res();
    }

    /// Казна «Миллионов»: столько-то каждого ресурса.
    fn set_bank(w: &mut World, food: i64, stone: i64, iron: i64, coal: i64) {
        w.set_resources(0, [food, 10_000, stone, 10_000, iron, coal]);
    }

    /// `EAI:3200-3207`: железо и уголь свыше 900000 уходят по 600000 в
    /// золото.
    #[test]
    fn millions_dump_sells_iron_and_coal_for_gold() {
        let mut w = trade_world(0, RESOURCE_START_MILLIONS);
        set_bank(&mut w, 10_000, 100_000, 1_000_000, 1_000_000);
        let gold = res_of(&w, RES_GOLD);
        dump(&mut w);
        assert_eq!(res_of(&w, RES_IRON), 400_000, "600000 железа продано");
        assert_eq!(res_of(&w, RES_COAL), 400_000, "600000 угля продано");
        assert!(res_of(&w, RES_GOLD) > gold, "золото куплено");
        assert_eq!(res_of(&w, RES_STONE), 100_000, "камня мало — не трогаем");
    }

    /// `EAI:3200`, `EAI:3205`: порог СТРОГИЙ. Сцена стои́т РЯДОМ с границей:
    /// ровно 900000 не сбрасывается, 900001 — уже да.
    #[test]
    fn the_dump_threshold_is_strict() {
        let mut edge = trade_world(0, RESOURCE_START_MILLIONS);
        set_bank(&mut edge, 10_000, 100_000, 900_000, 900_000);
        dump(&mut edge);
        assert_eq!(res_of(&edge, RES_IRON), 900_000, "ровно порог — стои́м");
        assert_eq!(res_of(&edge, RES_COAL), 900_000);

        let mut over = trade_world(0, RESOURCE_START_MILLIONS);
        set_bank(&mut over, 10_000, 100_000, 900_001, 900_001);
        dump(&mut over);
        assert_eq!(
            res_of(&over, RES_IRON),
            300_001,
            "на единицу больше — сброс"
        );
    }

    /// `EAI:3210`: камень сбрасывают только до 7-й минуты и только свыше
    /// 500000. Сцена рядом с границей: 6 минут — сброс, 7 — уже нет.
    #[test]
    fn the_stone_dump_stops_at_seven_minutes() {
        let mut w = trade_world(0, RESOURCE_START_MILLIONS);
        set_bank(&mut w, 10_000, 600_000, 10_000, 10_000);
        w.tick = 6 * 20 * 60;
        dump(&mut w);
        assert_eq!(
            res_of(&w, RES_STONE),
            200_000,
            "шестая минута — 400000 ушло"
        );

        let mut late = trade_world(0, RESOURCE_START_MILLIONS);
        set_bank(&mut late, 10_000, 600_000, 10_000, 10_000);
        late.tick = 7 * 20 * 60;
        dump(&mut late);
        assert_eq!(res_of(&late, RES_STONE), 600_000, "седьмая — уже нет");
    }

    /// `EAI:3197`: вся ветка живёт первые десять минут. Сцена рядом с
    /// границей: девятая минута сбрасывает, десятая — нет.
    #[test]
    fn after_ten_minutes_the_dump_is_over() {
        let mut w = trade_world(0, RESOURCE_START_MILLIONS);
        set_bank(&mut w, 10_000, 100_000, 1_000_000, 10_000);
        w.tick = 9 * 20 * 60;
        dump(&mut w);
        assert_eq!(res_of(&w, RES_IRON), 400_000, "девятая минута — сброс");

        let mut late = trade_world(0, RESOURCE_START_MILLIONS);
        set_bank(&mut late, 10_000, 100_000, 1_000_000, 10_000);
        late.tick = 10 * 20 * 60;
        dump(&mut late);
        assert_eq!(res_of(&late, RES_IRON), 1_000_000, "десятая — поздно");
    }

    /// `EAI:3197`: гейт требует ЕВРОПУ, поэтому внутренние `else` оригинала
    /// (`EAI:3204`, `EAI:3209`) недостижимы. Украина с теми же миллионами не
    /// сбрасывает НИЧЕГО — ни в камень, ни в дерево.
    #[test]
    fn a_non_european_never_dumps() {
        let mut w = trade_world(CID_UKR, RESOURCE_START_MILLIONS);
        set_bank(&mut w, 10_000, 600_000, 1_000_000, 1_000_000);
        w.tick = 0;
        dump(&mut w);
        assert_eq!(res_of(&w, RES_IRON), 1_000_000, "железо на месте");
        assert_eq!(res_of(&w, RES_COAL), 1_000_000, "уголь на месте");
        assert_eq!(res_of(&w, RES_STONE), 600_000, "камень на месте");
    }

    /// `EAI:3197`: рыночный вход гейта — без рынка сброса нет, даже когда
    /// сошлось всё остальное (Европа, «Миллионы», первая минута, полная
    /// казна).
    ///
    /// Тест РЕГРЕССИОННЫЙ, а не киллер: `markets > 0` в [`millions_gate`] и
    /// ранний выход [`bot_market`] проверяют одно и то же, и недостроенный
    /// рынок гасит обе двери сразу (такой же случай, что с гейтом `EAI:3649`
    /// в кирпиче N-K54).
    #[test]
    fn without_a_market_nothing_is_dumped() {
        let mut w = trade_world(0, RESOURCE_START_MILLIONS);
        set_bank(&mut w, 10_000, 600_000, 1_000_000, 1_000_000);
        w.buildings[0].built = false;
        dump(&mut w);
        assert_eq!(res_of(&w, RES_IRON), 1_000_000, "железо на месте");
        assert_eq!(res_of(&w, RES_COAL), 1_000_000, "уголь на месте");
        assert_eq!(res_of(&w, RES_STONE), 600_000, "камень на месте");
    }

    /// `EAI:3197`: не «Миллионы» — ветки нет вовсе.
    #[test]
    fn other_resource_levels_do_not_dump() {
        let mut w = trade_world(0, RESOURCE_START_THOUSANDS);
        set_bank(&mut w, 10_000, 100_000, 1_000_000, 1_000_000);
        dump(&mut w);
        assert_eq!(res_of(&w, RES_IRON), 1_000_000, "на «Тысячах» сброса нет");
    }

    /// Рынка нет — сделок нет: [`bot_market`] отдаёт [`None`] и на
    /// недостроенном здании (`EAI:3187` считает только достроенные).
    #[test]
    fn an_unbuilt_market_does_not_trade() {
        let mut w = trade_world(0, RESOURCE_START_THOUSANDS);
        w.buildings[0].built = false;
        trade(&mut w);
        assert_eq!(res_of(&w, RES_COAL), 10_000, "торговать негде");
        assert!(!w.player(0).ai().flag(bot_flag::TRADE_COAL_ONCE));
    }
}
