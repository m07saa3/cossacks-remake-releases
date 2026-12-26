//! Поле пшеницы: посев мельницей, рост, созревание, жатва, подрост и смерть.
//!
//! Реверс (пути от `data\` Steam-копии; спека — `docs/spec/mines-fields.md` §5):
//!
//! * поле — env-объект `field` (`gc_basename_field`, dmscript.global:952) с
//!   `objbase.price[gold] = 5` и `usage = gc_obj_usage_field`
//!   (unit.script:1691-1694). Маски столкновений у него нет
//!   (`data/objects/env/field.prop`), юниты ходят по полю свободно;
//! * сеет ТОЛЬКО мельница (`usage = gc_obj_usage_mill = 1`,
//!   dmscript.global:308; таблица найма — country.script:3113-3116). Приказ
//!   исполняется в тот же кадр и снимается (doprogressorders.inc:129-136),
//!   плюс автоматически один раз при достройке
//!   (building.inc/ontagstates.inc:140-145) и дальше раз в минуту сама —
//!   [`auto_seed`] (`_ai_DoSeedWheat`, EAI:3688-3698);
//! * раскладка — `_unit_DoSeedWheat` (unit.script:6470-6570): 7×7 = 49 клеток
//!   с шагом `size = 1.6981`, сетка повёрнута на 45°, базовая точка
//!   дискретизована шагом `size2 = sqrt(2·size²)`; на каждую клетку — проверка
//!   столкновений 5×5 ячеек по `gc_collision_size = 0.5`, проверка соседнего
//!   env (`rad = size·0.9·3`, свои ресурсы ближе `rad/3`, залежи ближе `rad`)
//!   и ОТДЕЛЬНАЯ проверка платёжеспособности (unit.script:6552);
//! * жизненный цикл (`env/env.inc/nothing.inc:25-92`,
//!   `env/env.inc/ontagstates.inc:80-141`): рост `4·21.875 = 87.5` с →
//!   созревание (`hp := gc_FieldMaxHP = 25000`, dmscript.global:128) → жатва
//!   ударами по `resdec` → при `hp < 0` смерть; первая смерть тратит
//!   `worktransorm` (1 → 0) и переводит поле в «отдых» на `21.875` с, вторая
//!   уничтожает объект. То есть **поле выдерживает ровно две жатвы**. Отдых
//!   отсчитывается от того же момента, что и рост, поэтому пауза
//!   «сжали → снова созрело» равна 87.5 с, а не сумме (см. ниже, ветка
//!   `FieldState::Resting`);
//! * подрост: пока `hp < 25000` и прошло `cFieldRestartTime = 31.25` с и
//!   визуальная стадия 0 (то есть `hp >= 13000`), `hp += floor(25000·random·0.1)`
//!   с клипом по 25000 (nothing.inc:78-87);
//! * расход за удар — `resdec = Max(1, floor(100/(1+fieldlife/100)))`
//!   (onaclanimationreachedwork.inc:24), см. [`crate::player::PlayerState::field_res_dec`].
//!
//! # Осознанные расхождения (docs/design/m4-mines.md)
//!
//! 1. **Знак поворота на 45°.** `VectorRotateY` — нативная функция движка,
//!    её направление из скриптов не выводится. Берём
//!    `x' = x·cos − z·sin, z' = x·sin + z·cos`; противоположный знак дал бы
//!    ту же решётку, отражённую относительно диагонали через мельницу.
//! 2. **Тик поля.** В оригинале стейт-машина поля тикает раз в 110 мс
//!    (`field.prop:132`), у нас — каждый тик (50 мс). На пороги это не
//!    влияет (они в секундах), но подрост проверяется вдвое чаще, поэтому
//!    таймер подроста перезапускается точнее, а не «с точностью до 110 мс».
//! 3. **Задержка уничтожения** `gc_unit_deathtime_3 = 4` с после второй жатвы
//!    (ontagstates.inc:104) не переносится: всё это время объект уже
//!    невидим, непроходим и не выбирается — наблюдаемой разницы нет.
//! 4. `_misc_MakeListEnvironmentInRadius` заменён перебором узлов: ресурсной
//!    решётки в ядре нет (запись реестра `sim.resource-grid`).

use crate::economy::{ResourceNode, RES_COAL, RES_FOOD, RES_GOLD, RES_IRON, RES_STONE, RES_WOOD};
use crate::fx::{fx_sqrt, Fx, V2};
use crate::world::World;
use serde::{Deserialize, Serialize};

/// `gc_FieldMaxHP` (dmscript.global:128).
pub const FIELD_MAX_HP: i64 = 25_000;

/// Пороги визуальных стадий жатвы (nothing.inc:72-76).
pub const STAGE_2_HP: i64 = 5_000;
pub const STAGE_1_HP: i64 = 13_000;

/// `cFieldGrowTime = 4*21.875 = 87.5` с (nothing.inc:41) — в ПОЛУТИКАХ, чтобы
/// не терять половину тика: 87.5 с × 20 тиков = 1750 тиков = 3500 полутиков.
pub const GROW_HALF_TICKS: u32 = 3_500;
/// `cFieldRestTime = 21.875` с (nothing.inc:32) = 437.5 тика.
pub const REST_HALF_TICKS: u32 = 875;
/// `cFieldRestartTime = 31.25` с (nothing.inc:81) = 625 тиков.
pub const REGROW_HALF_TICKS: u32 = 1_250;

/// Цена одной клетки, золото (unit.script:1692).
pub const CELL_PRICE_GOLD: i64 = 5;
/// Клеток в посеве: `cRow = 7`, `cCount = 49` (unit.script:6475-6476).
pub const ROW: i32 = 7;
pub const COUNT: i32 = ROW * ROW;

/// `gc_obj_usage_mill` (dmscript.global:308).
pub const USAGE_MILL: i64 = 1;

/// Фаза жизни поля — `TRes.brised` + тег `essential` оригинала.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FieldState {
    /// `essential_birth`, `brised = False`: растёт, добывать нельзя.
    Growing,
    /// `essential_none`, `brised = True`: созрело, идёт жатва.
    Ripe,
    /// `essential_death`: сжатое поле отдыхает перед новым циклом.
    Resting,
}

/// Состояние поля пшеницы внутри [`ResourceNode`]. У дерева и камня его нет
/// (`None`) — их жизненный цикл не менялся.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Field {
    pub state: FieldState,
    /// Тиков с последней смены фазы (`GetGameTime - timetransormlast`).
    pub timer: u32,
    /// `TRes.worktransorm` — сколько жатв ещё выдержит (стартует с 1,
    /// initial.inc:100).
    pub transform: i8,
    /// Визуальная стадия 0..3 — для клиента (материал `<base>N`).
    pub stage: u8,
}

impl Default for Field {
    fn default() -> Self {
        // `initial.inc:98-104`: hp = 0, brised = False, worktransorm = 1,
        // статус essential_birth | visual_stage_0.
        Field {
            state: FieldState::Growing,
            timer: 0,
            transform: 1,
            stage: 0,
        }
    }
}

impl Field {
    /// `TRes.brised` — можно ли жать (и выбирать автопоиском, unit.script:4110).
    pub fn raised(&self) -> bool {
        self.state == FieldState::Ripe
    }
}

/// Визуальная стадия по запасу (nothing.inc:72-76).
fn harvest_stage(hp: i64) -> u8 {
    if hp < STAGE_2_HP {
        2
    } else if hp < STAGE_1_HP {
        1
    } else {
        0
    }
}

/// Тик жизненного цикла полей. Порядок обхода — по возрастанию индекса узла
/// (детерминизм; от него зависит порядок обращений к [`crate::rng::Rng`]).
pub(crate) fn run(w: &mut World) {
    for i in 0..w.nodes.len() {
        if !w.nodes[i].alive {
            continue;
        }
        let Some(mut f) = w.nodes[i].field else {
            continue;
        };
        f.timer = f.timer.saturating_add(1);
        match f.state {
            FieldState::Growing => {
                // `growtime > cFieldGrowTime` (nothing.inc:42) — строгое.
                if 2 * f.timer > GROW_HALF_TICKS {
                    // essential_none → brised := True, hp := gc_FieldMaxHP
                    // (ontagstates.inc:108-119).
                    f.state = FieldState::Ripe;
                    f.timer = 0;
                    f.stage = 0;
                    w.nodes[i].hits = FIELD_MAX_HP;
                } else {
                    // stage = floor(progress*4) (nothing.inc:46-47).
                    f.stage = ((4 * 2 * f.timer) / GROW_HALF_TICKS).min(3) as u8;
                }
            }
            FieldState::Ripe => {
                if w.nodes[i].hits < 0 {
                    // Смерть (nothing.inc:63-69 → ontagstates.inc:82-105).
                    if f.transform > 0 {
                        f.transform -= 1;
                        f.state = FieldState::Resting;
                        f.timer = 0;
                        f.stage = 0;
                        w.nodes[i].hits = 0;
                    } else {
                        // Вторая жатва: объект уничтожается.
                        let id = crate::world::NodeId {
                            index: i as u32,
                            generation: w.nodes[i].generation,
                        };
                        w.remove_node(id);
                        continue;
                    }
                } else {
                    f.stage = harvest_stage(w.nodes[i].hits);
                    // Подрост (nothing.inc:78-87).
                    if w.nodes[i].hits < FIELD_MAX_HP
                        && 2 * f.timer > REGROW_HALF_TICKS
                        && f.stage == 0
                    {
                        // floor(gc_FieldMaxHP*random*0.1) = floor(2500*random),
                        // random ∈ [0,1) ⇒ равномерное целое 0..2499.
                        let add = w.rng.range((FIELD_MAX_HP / 10) as u64) as i64;
                        w.nodes[i].hits = (w.nodes[i].hits + add).min(FIELD_MAX_HP);
                        f.timer = 0;
                    }
                }
            }
            FieldState::Resting => {
                // `growtime > cFieldRestTime` -> essential_birth | stage_0
                // (nothing.inc:31-34). ТАЙМЕР ЗДЕСЬ НЕ ПЕРЕЗАПУСКАЕТСЯ: в
                // оригинале `timetransormlast` пишется ровно в четырёх местах
                // (initial.inc:100, nothing.inc:85, ontagstates.inc:87 и :111),
                // и ветки `essential_birth` среди них нет. Значит и «отдых»
                // (21.875 с), и последующий рост (87.5 с) отсчитываются от
                // ОДНОГО момента — от смерти поля, то есть отдых это первые
                // 21.875 с ВНУТРИ окна роста, а не добавка к нему: пауза
                // «сжали → снова созрело» = 87.5 с, а не 109.375 с.
                if 2 * f.timer > REST_HALF_TICKS {
                    f.state = FieldState::Growing;
                    f.stage = 0;
                }
            }
        }
        if let Some(slot) = w.nodes.get_mut(i) {
            slot.field = Some(f);
        }
    }
    // Досев мельницами идёт ПОСЛЕ обхода: клетка, умершая этим тиком, уже
    // освободила место, и новая садится на него в тот же тик (её собственный
    // жизненный цикл начнётся со следующего — цикл выше идёт по длине
    // списка, снятой до досева).
    auto_seed(w);
}

// ---- посев --------------------------------------------------------------

/// `size = 1.6981` (unit.script:6477) — точная десятичная константа.
fn size() -> Fx {
    Fx::from_num(16981) / Fx::from_num(10_000)
}

/// Шаг решётки посева — расстояние между соседними клетками поля
/// (`size`, unit.script:6477). Клиенту он нужен, чтобы попадать по полю мышью:
/// клетки стоят решёткой с этим шагом, а рисуются шире неё, поэтому поле
/// выглядит сплошным ([`crate::field`] §5.1, `field-growth.md` §3.2).
pub fn cell_step() -> Fx {
    size()
}

/// `size2 = sqrt(2*size*size)` (unit.script:6497).
fn size2() -> Fx {
    let s = size();
    fx_sqrt(Fx::from_num(2) * s * s)
}

/// Поворот на 45° вокруг оси Y (`VectorRotateY(x, y, z, 45)`,
/// unit.script:6494, 6511). Знак — допущение, см. док модуля §1.
fn rotate45(v: V2) -> V2 {
    // cos45 = sin45 = sqrt(2)/2.
    let c = fx_sqrt(Fx::from_num(2)) / 2;
    V2::new(v.x * c - v.y * c, v.x * c + v.y * c)
}

/// Мельница ли это здание.
pub fn is_mill(w: &World, bi: usize) -> bool {
    w.buildings
        .get(bi)
        .and_then(|b| w.building_classes.get(b.class as usize))
        .is_some_and(|bc| bc.usage == USAGE_MILL)
}

/// Позиции 49 клеток посева вокруг мельницы (без проверок) — вынесено ради
/// теста геометрии и превью клиента.
pub fn seed_cells(mill: V2) -> Vec<V2> {
    let s = size();
    let s2 = size2();
    // px := floor((px+size)/size2)*size2 (unit.script:6498-6499).
    let base = V2::new(
        ((mill.x + s) / s2).floor() * s2,
        ((mill.y + s / 2) / s2).floor() * s2,
    );
    // -((cRow-0.5)*size/2) = -6.5*size/2 (unit.script:6491, 6493).
    let start = -(Fx::from_num(13) * s / 4);
    (0..COUNT)
        .map(|i| {
            let dir = V2::new(
                start + Fx::from_num(i % ROW) * s,
                start + Fx::from_num(i / ROW) * s,
            );
            base + rotate45(dir)
        })
        .collect()
}

/// Свободна ли клетка от столкновений: 5×5 ячеек по `gc_collision_size = 0.5`,
/// повёрнутых на 45° (unit.script:6506-6521). Проверка идёт по ПОЛУКЛЕТКАМ —
/// шаг выборки в оригинале ровно полуклеточный, и до пакета Ф1 мы огрубляли
/// его до тайла. Выход за карту — тоже отказ.
fn cell_is_clear(w: &World, cell: V2) -> bool {
    let half = Fx::ONE / 2;
    for j in 0..25 {
        let d = rotate45(V2::new(
            Fx::from_num(-2 + j / 5) * half,
            Fx::from_num(-2 + j % 5) * half,
        ));
        if w.map.blocked_at(cell + d) {
            return false;
        }
    }
    true
}

/// Нет ли рядом env-объекта, запрещающего посев (unit.script:6527-6547):
/// еда/дерево/камень ближе `rad/3`, залежь золота/железа/угля ближе `rad`.
fn cell_is_free_of_env(w: &World, cell: V2) -> bool {
    // rad = size*0.9*3 = size*2.7.
    let rad = size() * Fx::from_num(27) / 10;
    let third = rad / 3;
    for n in w.nodes.iter().filter(|n| n.alive) {
        let allow = match n.kind {
            RES_FOOD | RES_WOOD | RES_STONE => third,
            RES_GOLD | RES_IRON | RES_COAL => rad,
            _ => continue,
        };
        if (n.pos - cell).len_sq() < allow * allow {
            return false;
        }
    }
    true
}

/// `_unit_DoSeedWheat` (unit.script:6470-6570). Возвращает число созданных
/// клеток. Цена проверяется и списывается НА КАЖДУЮ клетку отдельно, поэтому
/// при нехватке золота засеется столько, на сколько хватило.
pub(crate) fn seed(w: &mut World, bi: usize) -> u32 {
    if !w.buildings[bi].alive || !w.buildings[bi].built || !is_mill(w, bi) {
        return 0;
    }
    let owner = w.buildings[bi].owner;
    let mut made = 0u32;
    for cell in seed_cells(w.buildings[bi].pos()) {
        if !cell_is_clear(w, cell) || !cell_is_free_of_env(w, cell) {
            continue;
        }
        let mut price = [0i64; crate::class::NUM_RESOURCES];
        price[RES_GOLD as usize] = CELL_PRICE_GOLD;
        // Гейт и оплата в оригинале — РАЗНЫЕ функции: проверяется
        // `_unit_CanApplyCostByID` (unit.script:6552), а списывается
        // `_unit_ApplyCostByID` (unit.script:6565). Разница видна только у
        // бота: ему цена завышена на +25 золота (N-K62), то есть клетка
        // требует 30 золота, а стоит по-прежнему 5. Бедный бот (5..29 золота)
        // сеять отказывается.
        if !w.can_apply_cost(owner, &price) {
            continue;
        }
        if !w.try_pay_price(owner, price) {
            continue;
        }
        // Клетка поля платится через тот же `_unit_ApplyCostByID`
        // (unit.script:6565), а `field` — объект `refenv.prop`, у которого
        // `bbuilding` не выставлен: значит ветка «не здание» и корзина
        // `resonunits` (unit.script:5752-5759). Да, посев пшеницы у
        // оригинала копится в строке «Потрачено на производство воинов».
        w.stat_mut(owner)
            .add_spent(crate::stats::Spend::Units, &price, 1);
        w.spawn_field(cell);
        made += 1;
    }
    made
}

// ---- периодический досев -------------------------------------------------

/// `gc_global_TimeSeedWheat = 0.03*2000 = 60` с (dmscript.global:1487) — в
/// тиках по 50 мс.
pub const AUTO_SEED_PERIOD_TICKS: u64 = 1_200;
/// Разбежка периода по слоту: `+ plInd*3` с (EAI:3896).
pub const AUTO_SEED_PERIOD_STEP_TICKS: u64 = 60;
/// Первый заход: `lastseedwheattime := id*0.25 + gc_global_TimeSeedWheat`
/// (player.script:141), порог строгий (`gametime > lasttime`,
/// squad.script:760) — значит тик `1200 + 5*id + 1`.
pub const AUTO_SEED_FIRST_TICK: u64 = AUTO_SEED_PERIOD_TICKS + 1;
/// Разбежка первого захода по слоту: `+ id*0.25` с (player.script:141).
pub const AUTO_SEED_FIRST_STEP_TICKS: u64 = 5;

/// Пора ли слоту `pl` досевать на тике `tick`.
///
/// `_player_CheckProgressLastTimeAndIncrease(lastseedwheattime, 3,
/// gc_global_TimeSeedWheat + plInd*3)` (EAI:3896, squad.script:756-783):
/// срабатывает, когда `GetGameTime > lasttime`, и переносит `lasttime` на
/// `GetGameTime + addtime`. Заход у нас потиковый, поэтому «перенос» — это
/// ровно период, и условие выражается остатком без единого поля состояния.
pub fn auto_seed_due(tick: u64, pl: u64) -> bool {
    let first = AUTO_SEED_FIRST_TICK + AUTO_SEED_FIRST_STEP_TICKS * pl;
    let period = AUTO_SEED_PERIOD_TICKS + AUTO_SEED_PERIOD_STEP_TICKS * pl;
    tick >= first && (tick - first).is_multiple_of(period)
}

/// Досев мельницами — `_ai_DoSeedWheat` (EAI:3688-3698): раз в
/// `60 + plInd*3` с каждая мельница игрока зовёт тот же `_unit_DoSeedWheat`,
/// что и кнопка посева, и застраивает клетки, освободившиеся после сжатых
/// полей. Платится как обычно — 5 золота за клетку; нет золота — нет клетки.
///
/// # Осознанное расхождение (docs/design/m4-mines.md)
///
/// В оригинале заход гейтится `bai or (adviser.benable and adviser.beconomy)`
/// (EAI:3898): боту он положен всегда, живому игроку — при включённом
/// советнике, а тот доступен с дополнением exp1 и по умолчанию ВКЛЮЧЁН
/// (profile.script:658-665). Советника в ядре нет (шапка [`crate::ai`]).
///
/// **Решение владельца от 2026-08-30: досев БЕЗУСЛОВЕН — всегда и для всех
/// игроков, выключателя не будет.** То есть мы ведём себя как оригинал у
/// владельца дополнения с советником по умолчанию; ни настройки партии, ни
/// поля в [`World`] на это нет и не появится. Запись —
/// `coverage/improvements.ron`, разбор — `docs/design/m4-mines.md` §6 п. 9.
///
/// Не перенесён `bskip` (squad.script:763-777) — разводка заходов игроков по
/// разным кадрам сравнением float-времён: она экономит кадр, а не меняет игру.
pub(crate) fn auto_seed(w: &mut World) {
    let tick = w.tick;
    for pl in 0..crate::world::MAX_PLAYERS {
        if !auto_seed_due(tick, pl as u64) {
            continue;
        }
        for bi in 0..w.buildings.len() {
            if w.buildings[bi].owner as usize == pl {
                seed(w, bi);
            }
        }
    }
}

/// Клетки посева, которые пройдут все проверки, — для превью клиента.
pub fn seed_preview(w: &World, bi: usize) -> Vec<V2> {
    if !is_mill(w, bi) {
        return Vec::new();
    }
    seed_cells(w.buildings[bi].pos())
        .into_iter()
        .filter(|c| cell_is_clear(w, *c) && cell_is_free_of_env(w, *c))
        .collect()
}

/// Заготовка узла-поля (`initial.inc:98-104`).
pub fn new_node(generation: u32, pos: V2) -> ResourceNode {
    ResourceNode {
        matrix: None,
        generation,
        alive: true,
        kind: RES_FOOD,
        art: 0,
        pos,
        hits: 0,
        field: Some(Field::default()),
        // Ячейку решётки окружения проставляет [`crate::World::spawn_field`]:
        // она зависит от карты, а её здесь нет.
        grid_cell: None,
        stump: false,
    }
}
