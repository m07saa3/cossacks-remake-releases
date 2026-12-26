//! Поворот корпуса объекта — фиксированный шаг за тик.
//!
//! Оригинал крутит объект нативным `GameObjectMySetupRotatingToTarget(...,
//! rotatespeed*2.225, 50, GetGameObjectMyEpsilonAngle, True)`
//! (`units/unit.inc/ontagstates.inc:459`, `unit.script:11001`): шаг
//! `rotatespeed·2.225` градуса раз в `TurnStepInterval = 50` мс
//! (`data/objects/ref/refunit.prop:191`), «повернулся» — когда остаток угла
//! не больше `EpsilonAngle = 10°` (`refunit.prop:192`).
//!
//! Пятьдесят миллисекунд — это ровно один наш тик при 20 Гц, поэтому поворот
//! воспроизводится без пересчёта: шаг за тик и есть `rotatespeed·2.225`
//! ([`crate::UnitClass::turn_step`]).
//!
//! # Почему направление хранится вектором, а не углом
//!
//! Угол потребовал бы `atan2` в фиксированной точке. Вектор обходится
//! скалярным и косым произведением: «остаток угла ≤ ε» — это
//! `dot ≥ cos ε`, а сам поворот — умножение на матрицу шага. Самому повороту
//! синус и косинус нужны только для МАЛЫХ углов (шаг ≤ 11.125°, порог 10°),
//! где ряд Тейлора точен до 1e-12, а float не нужен вовсе.
//!
//! # Полный круг
//!
//! Механики оригинала всё же бросают угол по всему кругу — например
//! `_unit_GetRandomWaterPosition` (`unit.script:11962-11989`) двадцать раз
//! крутит `VectorRotateY(dirx, diry, dirz, random*360)`. Движок считает такой
//! поворот аппаратным `fsincos` x87 (`VectorRotateY` зарегистрирована на
//! `cossacks.exe:0x00608238`, тело — `0x0060e63c` → `FUN_004a3c30`, синус с
//! косинусом — `FUN_004a6634` @ `0x004a6634`, аргумент переводится в радианы
//! умножением на константу `[0x8f4be0]` в `FUN_004a64e4`) и складывает
//! результат в 32-битный `float`.
//!
//! Мы повторяем ФОРМУЛУ, а не арифметику: [`sin_deg`]/[`cos_deg`] приводят
//! аргумент к первому квадранту точными симметриями и считают тот же ряд
//! Тейлора. Ошибка по кругу — 1.117e-9 (замер на сетке 0.001°) против ~6e-8
//! у `float` оригинала
//! (решение владельца по кирпичу N-K80: приведение аргумента, а не таблица и
//! не CORDIC — снапшот не растёт, кода минимум).
//!
//! Сама матрица поворота вокруг Y взята оттуда же (`FUN_004a3c30`):
//! `x' = x·cos + z·sin`, `z' = z·cos − x·sin`, то есть локальная ось +X
//! переходит в `(cos θ, −sin θ)` — ровно связь, измеренная для
//! [`dir_from_roll`].

use crate::fx::{fx_sqrt, Fx, V2};

/// π как рациональная дробь 103993/33102 (подходящая дробь цепной дроби π,
/// ошибка 5.8e-10 — на пять порядков мельче, чем нужно порогу в 10°).
const PI_NUM: i64 = 103_993;
const PI_DEN: i64 = 33_102;

/// Направление объекта из угла крена `DefaultRollAngle` (градусы, знаковый) —
/// связь угол↔вектор из `docs/spec/object-direction.md` §3.1, ИЗМЕРЕННАЯ на
/// данных игры (поворот масок вариаций стены): крен `θ` переводит локальную ось
/// +X в мировое направление `(cos θ, −sin θ)` в наших осях `(x, y=игровой Z)`.
/// Положительный крен вращает +X к −Z.
///
/// Углы зданий и юнитов ВСЕ кратны 45° (спека §4.1 — восемь различимых
/// направлений), поэтому вектор берётся точной табличной раскладкой без
/// тригонометрии: диагональ `S = √0.5` даёт детерминированный [`fx_sqrt`], а не
/// ряд Тейлора (тот точен лишь для малых углов). Значение вне кратных 45° в
/// данных не встречается — на такой вход отдаём 0° (`(1, 0)`).
///
/// Проверка на известных значениях (спека §7.3): `0° → (1,0)`, `−90° → (0,1)`
/// `180° → (−1,0)`, `45° → (S,−S)`. Направление ВЗГЛЯДА юнита берётся
/// не отсюда, а из [`unit_dir_from_roll`] — оно смещено на 90°.
pub fn dir_from_roll(deg: i32) -> V2 {
    let s = fx_sqrt(Fx::ONE / 2);
    let (z, o) = (Fx::ZERO, Fx::ONE);
    match deg.rem_euclid(360) {
        0 => V2::new(o, z),
        45 => V2::new(s, -s),
        90 => V2::new(z, -o),
        135 => V2::new(-s, -s),
        180 => V2::new(-o, z),
        225 => V2::new(-s, s),
        270 => V2::new(z, o),
        315 => V2::new(s, s),
        _ => V2::new(o, z),
    }
}

/// Направление ВЗГЛЯДА юнита из его угла крена `DefaultRollAngle`.
///
/// [`dir_from_roll`] измерен на масках вариаций стены и отвечает на вопрос
/// «куда после поворота смотрит локальная ось +X объекта». У меша юнита
/// «лицо» лежит НЕ по локальному +X, а по локальному −Z, поэтому мировое
/// направление взгляда — это `R(θ)·(0,−1) = R(θ)·R(90°)·(1,0) =
/// dir_from_roll(θ + 90)`.
///
/// Смещение на 90° подтверждают две независимые калибровки по кадрам
/// оригинала:
///
/// * крестьянин из палитры редактора (`DefaultRollAngle = 0` шаблона)
///   стоит СПИНОЙ к камере, то есть смотрит в −Z: `dir_from_roll(90) = (0,−1)`
///   (`docs/spec/editor-parity.md` §6.1-6.2);
/// * восемнадцать крестьян стартовой расстановки
///   (`SetGameObjectRollAngleByHandle(goHnd, 180)`, dogenerate.inc:1266) стоят
///   ЛИЦОМ к камере, то есть смотрят в +Z: `dir_from_roll(270) = (0,+1)`.
///
/// Голый [`dir_from_roll`] на тех же углах дал бы профиль (`(1,0)` и `(−1,0)`)
/// — ровно ту ошибку, из-за которой стартовые крестьяне стояли спиной.
pub fn unit_dir_from_roll(deg: i32) -> V2 {
    dir_from_roll(deg + 90)
}

/// Обратное к [`dir_from_roll`] на канонических направлениях: угол крена
/// (градусы, `[0, 360)`) единичного вектора, кратного 45°. Нужна связке
/// «направление ↔ угол» (спека §3.1, `θ = −atan2(y, x)`) без `atan2` в
/// фиксированной точке — вектор сравнивается с восемью табличными. Для
/// неканонического входа отдаёт 0.
pub fn roll_from_dir(dir: V2) -> i32 {
    [0, 45, 90, 135, 180, 225, 270, 315]
        .into_iter()
        .find(|&deg| dir_from_roll(deg) == dir)
        .unwrap_or(0)
}

/// Градусы → радианы: `deg * π / 180`.
pub fn deg_to_rad(deg: Fx) -> Fx {
    deg * PI_NUM / (PI_DEN * 180)
}

/// Приведение угла к первому квадранту для СИНУСА: `sin(deg) = ±sin(θ)`,
/// `θ ∈ [0°, 90°]`. Возвращает `(θ, менять ли знак)`.
///
/// Две симметрии подряд, обе ТОЧНЫЕ в фиксированной точке (вычитание из
/// целого числа градусов не теряет ни бита): полуоборот
/// `sin(x + 180°) = −sin(x)` сводит круг к `[0°, 180°)`, отражение
/// `sin(180° − x) = sin(x)` — к `[0°, 90°]`. Из точности приведения следует,
/// что тождества `sin(−x) = −sin(x)`, `sin(x + 180°) = −sin(x)` и
/// `sin(180° − x) = sin(x)` выполняются БИТ В БИТ, а не с погрешностью ряда.
fn fold_sin(deg: Fx) -> (Fx, bool) {
    let half = Fx::from_num(180);
    let quarter = Fx::from_num(90);
    let d = deg.rem_euclid(Fx::from_num(360));
    let (d, neg) = if d >= half {
        (d - half, true)
    } else {
        (d, false)
    };
    let d = if d > quarter { half - d } else { d };
    (d, neg)
}

/// То же для КОСИНУСА: `cos(deg) = ±cos(θ)`, `θ ∈ [0°, 90°]`. Чётность
/// `cos(−x) = cos(x)` сводит круг к `[0°, 180°]`, отражение
/// `cos(180° − x) = −cos(x)` — к первому квадранту; оба перехода точные.
fn fold_cos(deg: Fx) -> (Fx, bool) {
    let half = Fx::from_num(180);
    let quarter = Fx::from_num(90);
    let d = deg.rem_euclid(Fx::from_num(360));
    let d = if d > half { Fx::from_num(360) - d } else { d };
    if d > quarter {
        (half - d, true)
    } else {
        (d, false)
    }
}

/// `cos` на первом квадранте рядом Тейлора до `x¹⁶/16!`.
///
/// Первые четыре члена (до `x⁸/8!`) — те же, что были у функции малых углов,
/// в том же порядке сложения; добавленные старшие члены на малом аргументе
/// обращаются в фиксированной точке в НОЛЬ (`x¹⁰/10!` перерастает младший бит
/// Q32.32 только с 28.236°: `(2.33e−10 · 10!)^(1/10) = 0.4928` рад), поэтому
/// расширение области определения не сдвинуло ни одного прежнего результата —
/// см. тест `series_tail_is_silent_below_eighteen_degrees`.
///
/// Остаточный член на границе квадранта: `x¹⁸/18! = 8.3e−13` при
/// `x = π/2` — на три порядка мельче младшего бита Q32.32 (2.3e−10), так что
/// точность определяют не члены ряда, а округления фиксированной точки и
/// рациональное π (см. [`deg_to_rad`]).
fn cos_quadrant(deg: Fx) -> Fx {
    // Ось квадранта — точным значением: ряд дал бы 1e−10 вместо нуля, а на
    // осях от тригонометрии ждут ровно 0 и 1 (`dir_from_roll`).
    if deg == Fx::from_num(90) {
        return Fx::ZERO;
    }
    let x = deg_to_rad(deg);
    let x2 = x * x;
    let x4 = x2 * x2;
    let x6 = x4 * x2;
    let x8 = x4 * x4;
    let x10 = x8 * x2;
    let x12 = x10 * x2;
    let x14 = x12 * x2;
    let x16 = x14 * x2;
    Fx::ONE - x2 / 2 + x4 / 24 - x6 / 720 + x8 / 40320 - x10 / 3_628_800 + x12 / 479_001_600
        - x14 / 87_178_291_200
        + x16 / 20_922_789_888_000
}

/// `sin` на первом квадранте рядом Тейлора до `x¹⁷/17!`.
///
/// Как и у [`cos_quadrant`], первые четыре члена и порядок сложения —
/// прежние. Остаточный член `x¹⁹/19! = 1.8e−14` при `x = π/2`.
fn sin_quadrant(deg: Fx) -> Fx {
    if deg == Fx::from_num(90) {
        return Fx::ONE;
    }
    let x = deg_to_rad(deg);
    let x2 = x * x;
    let x3 = x2 * x;
    let x5 = x3 * x2;
    let x7 = x5 * x2;
    let x9 = x7 * x2;
    let x11 = x9 * x2;
    let x13 = x11 * x2;
    let x15 = x13 * x2;
    let x17 = x15 * x2;
    x - x3 / 6 + x5 / 120 - x7 / 5040 + x9 / 362_880 - x11 / 39_916_800 + x13 / 6_227_020_800
        - x15 / 1_307_674_368_000
        + x17 / 355_687_428_096_000
}

/// `cos` ЛЮБОГО угла в градусах: приведение к первому квадранту
/// ([`fold_cos`]) поверх ряда Тейлора ([`cos_quadrant`]).
///
/// Оригинал считает то же самое аппаратным `fsincos` x87 и кладёт результат в
/// `float` (`VectorRotateY` → `FUN_004a3c30` → `FUN_004a6634`,
/// `cossacks.exe:0x004a6634`), то есть с точностью ~6e−8. Наша максимальная
/// ошибка по кругу — 1.117e−9 (сплошной замер шагом 0.001°; сетка теста
/// `matches_high_precision_reference` реже и даёт 1.028e−9), то есть мы
/// точнее оригинала более чем в полсотни раз; повторять ошибки `float` смысла
/// нет — угол в оригинале и так разыгран ГПСЧ.
pub fn cos_deg(deg: Fx) -> Fx {
    let (theta, neg) = fold_cos(deg);
    let v = cos_quadrant(theta);
    if neg {
        -v
    } else {
        v
    }
}

/// `sin` ЛЮБОГО угла в градусах — см. [`cos_deg`].
pub fn sin_deg(deg: Fx) -> Fx {
    let (theta, neg) = fold_sin(deg);
    let v = sin_quadrant(theta);
    if neg {
        -v
    } else {
        v
    }
}

/// `VectorRotateY(dirX = r, dirY = 0, dirZ = 0, angle)` оригинала — вектор
/// длины `r`, повёрнутый вокруг оси Y на `angle` ГРАДУСОВ.
///
/// Матрица взята из корпуса (`FUN_004a3c30`, см. док модуля):
/// `x' = x·cos + z·sin`, `z' = z·cos − x·sin`. При `z = 0` это
/// `(r·cos θ, −r·sin θ)` в наших осях `(x, y = игровой Z)` — та же связь, что
/// у [`dir_from_roll`] на кратных 45°.
///
/// Нужен там, где оригинал крутит луч по ПОЛНОМУ кругу: лучи точки воды порта
/// (`_misc_GetPortResourcePoint`, misc.script:4540-4543) и случайная водная
/// точка (`_unit_GetRandomWaterPosition`, unit.script:11973-11977).
pub fn rotate_y(r: Fx, deg: Fx) -> V2 {
    V2::new(r * cos_deg(deg), -(r * sin_deg(deg)))
}

/// Довернуть `facing` на один шаг к направлению `to`.
///
/// Возвращает `(новое направление, смотрит_ли_на_цель)`. Второе — это ответ
/// движка «поворот закончен»: остаток угла не больше `eps` градусов
/// (`refunit.prop:192`). Пока он `false`, орудие не стреляет
/// (`unit.script:8306-8318`).
///
/// Оба вектора нормируются; нулевой `to` (цель ровно под стволом) считается
/// «смотрю». Ровно на 180° косое произведение нулевое и сторона поворота
/// вырождена — берём против часовой стрелки: выбор произвольный, но
/// ДЕТЕРМИНИРОВАННЫЙ, а бросать ради него ГПСЧ нельзя (поток должен совпадать
/// у всех узлов).
pub fn step_toward(facing: V2, to: V2, step_deg: Fx, eps_deg: Fx) -> (V2, bool) {
    let to = to.norm();
    if to == V2::ZERO {
        return (facing, true);
    }
    let f = facing.norm();
    if f == V2::ZERO {
        return (to, false);
    }
    let dot = f.x * to.x + f.y * to.y;
    if dot >= cos_deg(eps_deg) {
        return (f, true);
    }
    // Остаток меньше шага — доворачиваем ровно на цель, без перелёта.
    if dot >= cos_deg(step_deg) {
        return (to, false);
    }
    let cross = f.x * to.y - f.y * to.x;
    let (c, s) = (cos_deg(step_deg), sin_deg(step_deg));
    let s = if cross < Fx::ZERO { -s } else { s };
    let next = V2::new(f.x * c - f.y * s, f.x * s + f.y * c);
    (next.norm(), false)
}

/// Сколько тиков объект будет доворачиваться, прежде чем выстрелит: число
/// вызовов [`step_toward`], вернувших `false`. Для тестов и разбора.
pub fn ticks_to_aim(facing: V2, to: V2, step_deg: Fx, eps_deg: Fx) -> u32 {
    let mut f = facing;
    for n in 0..10_000 {
        let (next, ok) = step_toward(f, to, step_deg, eps_deg);
        if ok {
            return n;
        }
        f = next;
    }
    u32::MAX
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Fx, b: Fx, eps: Fx) {
        assert!((a - b).abs() <= eps, "{a} != {b}");
    }

    /// Спека §7.3: угол крена → вектор направления на известных значениях.
    #[test]
    fn dir_from_roll_matches_known_angles() {
        let s = fx_sqrt(Fx::ONE / 2);
        assert_eq!(dir_from_roll(0), V2::new(Fx::ONE, Fx::ZERO));
        assert_eq!(dir_from_roll(-90), V2::new(Fx::ZERO, Fx::ONE));
        assert_eq!(dir_from_roll(180), V2::new(-Fx::ONE, Fx::ZERO));
        assert_eq!(dir_from_roll(45), V2::new(s, -s));
        // −45° = 315° (спека §4.1): `eursga_16.prop:61`.
        assert_eq!(dir_from_roll(-45), dir_from_roll(315));
        assert_eq!(dir_from_roll(-45), V2::new(s, s));
        // Направление — единичный вектор (диагональ тоже).
        let eps = Fx::from_bits(4);
        close(dir_from_roll(135).len(), Fx::ONE, eps);
    }

    /// Взгляд юнита смещён на 90° относительно [`dir_from_roll`]: крен 0
    /// (шаблон юнита) — спиной к камере (−Z), крен 180 (стартовые крестьяне,
    /// dogenerate.inc:1266) — лицом к камере (+Z), крен −90 (наборы 1..13) —
    /// на +X.
    #[test]
    fn unit_roll_is_offset_by_ninety() {
        assert_eq!(unit_dir_from_roll(0), V2::new(Fx::ZERO, -Fx::ONE));
        assert_eq!(unit_dir_from_roll(180), V2::new(Fx::ZERO, Fx::ONE));
        assert_eq!(unit_dir_from_roll(-90), V2::new(Fx::ONE, Fx::ZERO));
    }

    /// Обратная функция: `roll_from_dir(dir_from_roll(θ)) == θ` для всех θ,
    /// кратных 45° (спека §7.3), с нормализацией в `[0, 360)`.
    #[test]
    fn roll_round_trips_on_multiples_of_45() {
        for deg in (0..360).step_by(45) {
            assert_eq!(roll_from_dir(dir_from_roll(deg)), deg, "θ = {deg}");
        }
        // Знаковые входы нормализуются к тому же вектору.
        assert_eq!(roll_from_dir(dir_from_roll(-90)), 270);
    }

    /// Ряд Тейлора против табличных значений (шесть знаков достаточно: порог
    /// поворота — целые 10°).
    #[test]
    fn small_angle_trig_matches_tables() {
        let eps = Fx::from_num(1) / 1_000_000;
        close(cos_deg(Fx::ZERO), Fx::ONE, eps);
        close(sin_deg(Fx::ZERO), Fx::ZERO, eps);
        // cos 10° = 0.984807753, sin 10° = 0.173648178
        close(
            cos_deg(Fx::from_num(10)),
            Fx::from_num(984_807_753i64) / 1_000_000_000,
            eps,
        );
        close(
            sin_deg(Fx::from_num(10)),
            Fx::from_num(173_648_178i64) / 1_000_000_000,
            eps,
        );
        // Шаг пушки 2.225°: cos = 0.999245693, sin = 0.038829...
        let step = Fx::from_num(2225) / 1000;
        close(
            cos_deg(step),
            Fx::from_num(999_245_690i64) / 1_000_000_000,
            Fx::from_num(1) / 100_000,
        );
        // sin² + cos² = 1 для шага органки.
        let s = sin_deg(Fx::from_num(11125) / 1000);
        let c = cos_deg(Fx::from_num(11125) / 1000);
        close(s * s + c * c, Fx::ONE, eps);
    }

    /// Разворот на 180°: пушка (2.225 °/тик) доворачивается 77 тиков, органка
    /// (11.125 °/тик) — 16. Формула: первый тик, на котором остаток
    /// `180 − k·шаг ≤ 10°` (`EpsilonAngle`, refunit.prop:192), то есть
    /// `k = ceil(170/шаг)`.
    #[test]
    fn half_turn_costs_the_expected_ticks() {
        let north = V2::new(Fx::ZERO, Fx::ONE);
        let south = V2::new(Fx::ZERO, -Fx::ONE);
        let eps = Fx::from_num(10);
        let cannon = Fx::from_num(2225) / 1000;
        let multicannon = Fx::from_num(11125) / 1000;
        // ceil(170/2.225) = ceil(76.40) = 77
        assert_eq!(ticks_to_aim(north, south, cannon, eps), 77);
        // ceil(170/11.125) = ceil(15.28) = 16
        assert_eq!(ticks_to_aim(north, south, multicannon, eps), 16);
    }

    /// Цель прямо по курсу — поворота нет вовсе; цель в 9° — тоже нет
    /// (порог 10°), в 11° — один тик у органки.
    #[test]
    fn epsilon_window_blocks_micro_turns() {
        let north = V2::new(Fx::ZERO, Fx::ONE);
        let eps = Fx::from_num(10);
        let multicannon = Fx::from_num(11125) / 1000;
        assert_eq!(ticks_to_aim(north, north, multicannon, eps), 0);
        let at = |deg: i64| V2::new(sin_deg(Fx::from_num(deg)), cos_deg(Fx::from_num(deg)));
        assert_eq!(ticks_to_aim(north, at(9), multicannon, eps), 0);
        assert_eq!(ticks_to_aim(north, at(11), multicannon, eps), 1);
        // Симметрично в другую сторону.
        assert_eq!(ticks_to_aim(north, at(-11), multicannon, eps), 1);
    }

    /// Поворот сходится с любого угла и не «промахивается» мимо цели:
    /// проверяем полный круг с шагом пушки.
    #[test]
    fn converges_from_any_angle() {
        let cannon = Fx::from_num(2225) / 1000;
        let eps = Fx::from_num(10);
        let north = V2::new(Fx::ZERO, Fx::ONE);
        for deg in (-180..180).step_by(7) {
            let to = V2::new(sin_deg(Fx::from_num(deg)), cos_deg(Fx::from_num(deg)));
            let n = ticks_to_aim(north, to, cannon, eps);
            assert!(n < 100, "угол {deg}: не сошёлся ({n})");
        }
    }

    /// Допуск тригонометрии полного круга: 1.2e-9, то есть пять младших
    /// битов Q32.32 (ULP = 2.33e-10). Замеренный максимум ошибки — 1.117e-9
    /// (4.8 ULP, на сетке 0.001°), запас 7 %; см.
    /// `matches_high_precision_reference`. Оригинал на тех же углах ошибается
    /// на ~6e-8 (`float` после `fsincos`), то есть допуск в полсотни раз
    /// строже оригинала.
    fn trig_eps() -> Fx {
        Fx::from_num(12) / 10_000_000_000i64
    }

    /// Точные значения синуса и косинуса на кратных 30° и 45° — ВСЕ шестнадцать
    /// углов круга, вручную, со знаками своих квадрантов. Таблица проверяет
    /// именно приведение аргумента: ошибка в квадранте даёт неверный ЗНАК, а
    /// не мелкую погрешность.
    ///
    /// Тот же угол проверяется сдвинутым на −1, +1 и +10 оборотов — область
    /// определения по условию кирпича N-K80 не ограничена `[0, 360)`.
    #[test]
    fn full_circle_matches_exact_table() {
        // Эталоны — битами Q32.32 (round(v · 2³²)), потому что `1e12` в Fx уже
        // не помещается: 1 = 4294967296, ½ = 2147483648,
        // √2/2 = 3037000500, √3/2 = 3719550787.
        const H: i64 = 2_147_483_648;
        const S2: i64 = 3_037_000_500;
        const S3: i64 = 3_719_550_787;
        const O: i64 = 4_294_967_296;
        const T: [(i64, i64, i64); 16] = [
            (0, 0, O),
            (30, H, S3),
            (45, S2, S2),
            (60, S3, H),
            (90, O, 0),
            (120, S3, -H),
            (135, S2, -S2),
            (150, H, -S3),
            (180, 0, -O),
            (210, -H, -S3),
            (225, -S2, -S2),
            (240, -S3, -H),
            (270, -O, 0),
            (300, -S3, H),
            (315, -S2, S2),
            (330, -H, S3),
        ];
        for (deg, sin_bits, cos_bits) in T {
            for turns in [-1i64, 0, 1, 10] {
                let a = Fx::from_num(deg + 360 * turns);
                let want_s = Fx::from_bits(sin_bits);
                let want_c = Fx::from_bits(cos_bits);
                assert!(
                    (sin_deg(a) - want_s).abs() <= trig_eps(),
                    "sin {a}: {} != {want_s}",
                    sin_deg(a)
                );
                assert!(
                    (cos_deg(a) - want_c).abs() <= trig_eps(),
                    "cos {a}: {} != {want_c}",
                    cos_deg(a)
                );
            }
        }
    }

    /// На осях круга ждут РОВНО 0 и ±1, а не «почти»: иначе полученное
    /// направление разошлось бы с табличным [`dir_from_roll`] на младший бит.
    #[test]
    fn axis_angles_are_exact() {
        let one = Fx::ONE;
        let z = Fx::ZERO;
        for (deg, s, c) in [
            (0i64, z, one),
            (90, one, z),
            (180, z, -one),
            (270, -one, z),
            (360, z, one),
            (-90, -one, z),
            (-180, z, -one),
            (450, one, z),
            (-3600, z, one),
        ] {
            let a = Fx::from_num(deg);
            assert_eq!(sin_deg(a), s, "sin {deg}");
            assert_eq!(cos_deg(a), c, "cos {deg}");
        }
    }

    /// `sin² + cos² = 1` по всему кругу шагом 0.5° (720 точек).
    #[test]
    fn pythagoras_holds_around_the_circle() {
        for k in 0..720i64 {
            let deg = Fx::from_num(k) / 2;
            let (s, c) = (sin_deg(deg), cos_deg(deg));
            let d = (s * s + c * c - Fx::ONE).abs();
            // Тождество квадратичное, поэтому допуск удвоенный: |s|, |c| ≤ 1.
            assert!(d <= trig_eps() * 2, "{deg}°: sin²+cos²-1 = {d}");
        }
    }

    /// Симметрии выполняются БИТ В БИТ, а не с точностью ряда: приведение
    /// аргумента отражает угол вычитанием из целого числа градусов, поэтому
    /// обе стороны тождества считаются одним и тем же рядом на одном и том же
    /// аргументе. Сетка нарочно дробная (шаг 1/7 градуса).
    #[test]
    fn symmetries_are_exact() {
        for k in -2600..2600i64 {
            let d = Fx::from_num(k) / 7;
            let half = Fx::from_num(180);
            assert_eq!(sin_deg(-d), -sin_deg(d), "sin(-x) при {d}");
            assert_eq!(cos_deg(-d), cos_deg(d), "cos(-x) при {d}");
            assert_eq!(sin_deg(d + half), -sin_deg(d), "sin(x+180) при {d}");
            assert_eq!(cos_deg(d + half), -cos_deg(d), "cos(x+180) при {d}");
            assert_eq!(sin_deg(half - d), sin_deg(d), "sin(180-x) при {d}");
            assert_eq!(sin_deg(d + Fx::from_num(360)), sin_deg(d), "период при {d}");
        }
    }

    /// Синус и косинус во всех четырёх квадрантах имеют правильные ЗНАКИ.
    #[test]
    fn quadrant_signs() {
        for k in 1..90i64 {
            let q1 = Fx::from_num(k);
            assert!(sin_deg(q1) > Fx::ZERO && cos_deg(q1) > Fx::ZERO, "I, {k}°");
            let q2 = Fx::from_num(k + 90);
            assert!(sin_deg(q2) > Fx::ZERO && cos_deg(q2) < Fx::ZERO, "II, {k}°");
            let q3 = Fx::from_num(k + 180);
            assert!(
                sin_deg(q3) < Fx::ZERO && cos_deg(q3) < Fx::ZERO,
                "III, {k}°"
            );
            let q4 = Fx::from_num(k + 270);
            assert!(sin_deg(q4) < Fx::ZERO && cos_deg(q4) > Fx::ZERO, "IV, {k}°");
        }
    }

    /// Расширение ряда не сдвинуло НИ ОДНОГО прежнего результата: на углах
    /// поворота (шаг ≤ 11.125°, порог 10°) добавленные старшие члены в Q32.32
    /// обращаются в ноль, и функции бит в бит совпадают со старой
    /// четырёхчленной формулой. Отсюда неизменные голдены и `REPLAY_VERSION`.
    /// Порог молчания замерен: 20.21° у синуса (`x⁹/9!` перерастает младший
    /// бит) и 28.236° у косинуса (`x¹⁰/10!`); проверяем до 18° шагом 0.01°.
    #[test]
    fn series_tail_is_silent_below_eighteen_degrees() {
        let old_sin = |deg: Fx| {
            let x = deg_to_rad(deg);
            let x2 = x * x;
            let x3 = x2 * x;
            let x5 = x3 * x2;
            let x7 = x5 * x2;
            x - x3 / 6 + x5 / 120 - x7 / 5040
        };
        let old_cos = |deg: Fx| {
            let x = deg_to_rad(deg);
            let x2 = x * x;
            let x4 = x2 * x2;
            let x6 = x4 * x2;
            let x8 = x4 * x4;
            Fx::ONE - x2 / 2 + x4 / 24 - x6 / 720 + x8 / 40320
        };
        for k in 0..1800i64 {
            let deg = Fx::from_num(k) / 100;
            assert_eq!(sin_deg(deg), old_sin(deg), "sin {deg}");
            assert_eq!(cos_deg(deg), old_cos(deg), "cos {deg}");
        }
    }

    /// π/180 в Q62: 0.0174532925199432957692… × 2⁶².
    const REF_PI_180: i128 = 80_489_105_089_745_809;
    const REF_ONE: i128 = 1 << 62;

    /// Эталонный синус целочисленной арифметикой в Q62 (i128): то же
    /// приведение к квадранту, но ряд до 25 членов и π с девятнадцатью
    /// знаками вместо дроби 103993/33102. Собственная ошибка эталона ~1e-18 —
    /// на восемь порядков мельче измеряемой.
    fn ref_sin(deg: Fx) -> i128 {
        let (q90, q180, q360) = (90 * REF_ONE, 180 * REF_ONE, 360 * REF_ONE);
        let mut d = ((deg.to_bits() as i128) << 30).rem_euclid(q360);
        let mut neg = false;
        if d >= q180 {
            d -= q180;
            neg = true;
        }
        if d > q90 {
            d = q180 - d;
        }
        let x = (d * REF_PI_180) >> 62;
        let x2 = (x * x) >> 62;
        let mut term = x;
        let mut sum = x;
        for k in 1..25i128 {
            term = -((term * x2) >> 62) / ((2 * k) * (2 * k + 1));
            sum += term;
            if term == 0 {
                break;
            }
        }
        if neg {
            -sum
        } else {
            sum
        }
    }

    /// Максимальная ошибка по всему кругу — ЧИСЛОМ, а не «на глаз»: замер по
    /// сетке 0…360° шагом 0.05° (7200 точек) против эталона [`ref_sin`].
    ///
    /// ЗАМЕРЕНО на СЕТКЕ ЭТОГО ТЕСТА (0.05°): максимум 1.028e-9 на 100.85°.
    /// Сетка редкая, и настоящий максимум чуть выше: сплошной прогон шагом
    /// 0.001° (800 000 точек, судья N-K80) даёт 1.117e-9 = 4.8 младших бита
    /// Q32.32, и приходится он на КОСИНУС. При допуске 1.2e-9 (5 ULP) запас
    /// 7 %, а не 17 %, как выходило по редкой сетке, — цифру держать в уме
    /// при любой правке ряда.
    ///
    /// Ошибку определяют НЕ члены ряда — их остаток 8e-13, — а девять
    /// усечений фиксированной точки (по одному младшему биту на деление
    /// члена, 9 × 2.33e-10 в худшем случае) и рациональное π = 103993/33102
    /// (ошибка 5.8e-10 на аргументе до π/2 даёт до 2.9e-10 в самом значении).
    /// Дальше без потери БИТОВОГО совпадения со старой формулой малых углов
    /// не улучшить: пришлось бы считать ряд в i128 и округлять один раз, а это
    /// сдвинуло бы результаты поворота.
    ///
    /// Оригинал считает `fsincos` в 80 битах и роняет результат в 32-битный
    /// `float` (`FUN_004a3c30`), то есть ошибается на ~6e-8 — мы точнее в
    /// шестьдесят раз.
    #[test]
    fn matches_high_precision_reference() {
        let mut worst = 0i128;
        let mut worst_at = Fx::ZERO;
        for k in 0..7200i64 {
            let deg = Fx::from_num(k) / 20;
            let got_s = (sin_deg(deg).to_bits() as i128) << 30;
            let got_c = (cos_deg(deg).to_bits() as i128) << 30;
            let err = (got_s - ref_sin(deg))
                .abs()
                .max((got_c - ref_sin(deg + Fx::from_num(90))).abs());
            if err > worst {
                worst = err;
                worst_at = deg;
            }
        }
        // Q62 → доли 1e-12.
        let e12 = worst * 1_000_000_000_000 / REF_ONE;
        assert!(e12 <= 1200, "максимум ошибки {e12}e-12 при {worst_at}°");
    }
}
