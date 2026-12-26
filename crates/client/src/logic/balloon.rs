//! Декорация «монгольфьер» — шар, который поднимается у академии, когда игрок
//! исследовал апгрейд монгольфьера (`gc_upg_type_balloon`).
//!
//! Это ВТОРАЯ половина кирпича N-R1-g. Первая (туман снимается флагом
//! `bballoon`, `player.script:456-457`) уже стоит — см. [`crate::logic::fow`].
//! Здесь только видимая часть: где шар появляется, чем красится, какие циклы
//! проигрывает и куда улетает.
//!
//! # Что делает оригинал
//!
//! `_misc_CreateBalloon` (`misc.script:5087-5155`) зовётся ровно из одного
//! места — ветки `gc_upg_type_balloon` выдачи апгрейда (`player.script:1925`),
//! и только у хозяина партии: `if (goHnd<>0) and (not _net_IsReplay) and (not
//! _net_IsClient)` (`player.script:1924`). `goHnd` — здание, в котором апгрейд
//! доисследован (академия), но РЕБЁНКОМ этого здания шар не становится:
//!
//! 1. `radius` — максимум модулей всех шести компонент кастомного AABB здания
//!    (`misc.script:5093-5106`), то есть в него входит и высота;
//! 2. по спирали ищется свободное место (`misc.script:5119-5142`,
//!    [`search_place`]);
//! 3. найденная точка отдаётся `WriteNewP` как САМОСТОЯТЕЛЬНЫЙ объект расы
//!    `misc`, база `balloon`, игрок `gc_playerind_misc`
//!    (`misc.script:5145-5154`), y = 0 (`writenewp.inc:20` создаёт объект в
//!    `posx, 0, posz`).
//!
//! То есть шар стоит НА ЗЕМЛЕ рядом с академией и принадлежит служебному игроку;
//! «над академией» он оказывается лишь визуально, потому что высоту даёт морф
//! меша (`Reference = aarMorph`, `balloon.actor:5`), а не позиция объекта.
//!
//! Масть — цвет игрока, который исследовал апгрейд, а не служебного владельца:
//! `_misc_ApplyKeyColorRecursiveChild(gohnd, gMap.players[id].color)`
//! (`writenewp.inc:31-32`, тот же вызов при загрузке — `readnewp.inc:49-50`).
//! Рекурсивно: у шара один авточайлд `balloona` (`balloon.prop:59-75`).
//!
//! Апгрейд не теряется: `bballoon` ставится в `True` (`player.script:1911`) и
//! сбрасывается только при заведении игрока (`player.script:121`). Шар никто
//! не уничтожает — `OnDestroy` шара пишет строчку в лог и всё (`ballon.aix`).
//!
//! Показ объекта, интерполяция кадров и проверка места по доступной копии
//! карты находятся в buildings/balloon.rs. Данные о запуске передаёт
//! клиентский поток симуляции. У поздно подключившегося клиента нет
//! исходной точки ранее исследованного шара.

/// Шаг спирали поиска места, тайлы: `const shiftr = 2.5` (`misc.script:5122`).
pub const PLACE_SHIFT: f32 = 2.5;
/// Шаг угла спирали, градусы: `angle := numTries*20` (`misc.script:5121`).
pub const PLACE_ANGLE_STEP_DEG: f32 = 20.0;
/// С какой попытки к точке добавляется линейный снос
/// `_misc_MaxFloat(0, numTries-18)*shiftr` (`misc.script:5124-5125`).
pub const PLACE_DRIFT_AFTER: u32 = 18;
/// Последняя попытка поиска: на `numTries>36` (`misc.script:5131`) место
/// берётся силой (`misc.script:5131-5139`).
pub const PLACE_MAX_TRIES: u32 = 36;
/// Угол «поставить силой» — юг сцены: `angle := 270` (`misc.script:5133`),
/// точка считается на `:5134-5135`.
pub const PLACE_FALLBACK_ANGLE_DEG: f32 = 270.0;

/// Масштаб объекта: `DefaultScale.{X,Y,Z} = 0.2` (`balloon.prop:47-49`).
pub const SCALE: f32 = 0.2;

/// Период кадра, секунды: `Interval = 30` мс (`balloon.actor:4`).
pub const FRAME_SECS: f32 = 0.030;

/// Прозрачность верёвок в конце затухания: `minalpha = 0.4`
/// (`ballon.inc/ontagstates.inc:82`).
pub const ROPE_MIN_ALPHA: f32 = 0.4;
/// Начальная прозрачность затухания: `maxalpha = 1`
/// (`ballon.inc/ontagstates.inc:81`).
pub const ROPE_MAX_ALPHA: f32 = 1.0;
/// Длительность затухания верёвок, секунды: `animTime := 1.1`
/// (`ballon.inc/ontagstates.inc:85`).
pub const ROPE_FADE_SECS: f32 = 1.1;

/// Кольцо, по которому шар уходит после отрыва: `radius = 50` тайлов, 36 узлов
/// через 10°, базовый угол `behangle = 10°`
/// (`ballon.inc/onaclanimationfloat.inc:85` → `DoCreateBehaviour`).
pub const FLY_RADIUS: f32 = 50.0;
/// База отсчёта углов кольца, градусы: параметр `behangle = 10`
/// (`onaclanimationfloat.inc:85`). Углом ПЕРВОГО узла она не является —
/// узел `i` берёт `behangle + i*10` (`:59`), то есть первый (i = 1) стоит
/// под 20°, под 10° стоит последний (i = 36).
pub const FLY_START_ANGLE_DEG: f32 = 10.0;
/// Узлов кольца: `for i := 1 to 36` (`onaclanimationfloat.inc:57`).
pub const FLY_RING_NODES: u32 = 36;
/// Скорость нулевого узла пути (`speed = 3`).
pub const FLY_SPEED: f32 = 3.0;
/// Множитель скорости узлов кольца: `speed*0.3` (`onaclanimationfloat.inc:69`).
pub const FLY_RING_SPEED_FACTOR: f32 = 0.3;
/// Подъём кольца над точкой старта: последним параметром `DoCreateBehaviour`
/// передан `height = 0` (`onaclanimationfloat.inc:85`). Живой цикл кольца
/// пишет узлам именно `y+height` (`:64`) — просто с нулём это та же высота,
/// на которой стоит объект; высоту шара даёт морф меша, а не путь.
/// Закомментирован (`:46-54`) СОСЕДНИЙ кусок — лишний узел 1 в самой точке
/// старта, и к высоте он отношения не имеет.
pub const FLY_HEIGHT: f32 = 0.0;

/// Цикл анимации шара: `.aaf` адресует кадры с единицы, диапазон включительный
/// (`data/animations/aaf/balloon.aaf:3-6`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cycle {
    /// Имя цикла в `.aaf`/`.acl`.
    pub name: &'static str,
    /// Первый кадр (как в файле, с единицы).
    pub first: u32,
    /// Последний кадр включительно.
    pub last: u32,
}

impl Cycle {
    /// Кадров в цикле.
    pub fn frames(self) -> u32 {
        self.last + 1 - self.first
    }

    /// Длительность цикла, секунды.
    pub fn secs(self) -> f32 {
        self.frames() as f32 * FRAME_SECS
    }
}

/// `transform`, кадры 1..134 (`balloon.aaf:3`) — надувание у академии.
pub const TRANSFORM: Cycle = Cycle {
    name: "transform",
    first: 1,
    last: 134,
};
/// `idle`, кадры 135..194 (`balloon.aaf:4`). Автомат шара в него НЕ переходит
/// ни разу (`ballon.aix`: transform → rope → fly), но цикл в `.acl` объявлен
/// (`balloon.acl:2-25`) — держим его в таблице, чтобы резолвер циклов не
/// считал его отсутствующим.
pub const IDLE: Cycle = Cycle {
    name: "idle",
    first: 135,
    last: 194,
};
/// `rope`, кадры 195..229 (`balloon.aaf:5`) — сброс верёвок.
pub const ROPE: Cycle = Cycle {
    name: "rope",
    first: 195,
    last: 229,
};
/// `fly`, кадры 230..299 (`balloon.aaf:6`) — полёт, единственный зацикленный.
pub const FLY: Cycle = Cycle {
    name: "fly",
    first: 230,
    last: 299,
};

/// Стадия жизни декорации. Автомат `ballon.aix` линеен и необратим:
/// `Initial` ставит тег `essential_birth | visual_stage_0`
/// (`ballon.inc/initial.inc:17`), `OnTagStates` по нему включает `transform`
/// (`ontagstates.inc:76-78`); конец цикла зовёт `OnAclAnimationEnd`
/// (`balloon.acl:50-53`), тот переводит в `visual_stage_1`
/// (`onaclanimationend.inc:10-11`), а `OnTagStates` включает `rope` и гасит
/// верёвки (`ontagstates.inc:80-88`); конец `rope` зовёт
/// `OnAclAnimationFloat` (`balloon.acl:80-83`), который прячет детей, вешает
/// облёт кольца и включает `fly` (`onaclanimationfloat.inc:82-86`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Надувается на земле, верёвки видны.
    Transform,
    /// Верёвки сброшены и затухают до [`ROPE_MIN_ALPHA`].
    Rope,
    /// Дети спрятаны, шар идёт по кольцу [`FLY_RADIUS`] и крутит `fly`.
    Fly,
}

impl Phase {
    /// Цикл анимации стадии.
    pub fn cycle(self) -> Cycle {
        match self {
            Phase::Transform => TRANSFORM,
            Phase::Rope => ROPE,
            Phase::Fly => FLY,
        }
    }

    /// Зациклена ли анимация стадии. `transform` и `rope` идут один раз
    /// (`SetGameObjectMyAnimationCyclesMode` в режиме `acmPlayOnce`,
    /// `ontagstates.inc:77, 83`), `fly` крутится вечно: из него автомат
    /// никуда не переходит.
    pub fn looped(self) -> bool {
        matches!(self, Phase::Fly)
    }

    /// Следующая стадия; у [`Phase::Fly`] следующей нет.
    pub fn next(self) -> Option<Phase> {
        match self {
            Phase::Transform => Some(Phase::Rope),
            Phase::Rope => Some(Phase::Fly),
            Phase::Fly => None,
        }
    }

    /// Видны ли дети (`balloona` — верёвки с корзиной). На `fly` их прячут
    /// целиком (`onaclanimationfloat.inc:82-83`).
    pub fn children_visible(self) -> bool {
        !matches!(self, Phase::Fly)
    }

    /// Прозрачность детей через `t` секунд от начала стадии.
    /// `TXLifeColorEffect` идёт от `AlphaChannel[0]` к `AlphaChannel[1]` за
    /// `animTime` (`ontagstates.inc:61-66`), `Loop = False` — по достижении
    /// держит конечное значение.
    pub fn children_alpha(self, t: f32) -> f32 {
        match self {
            Phase::Transform => ROPE_MAX_ALPHA,
            Phase::Rope => {
                let k = (t / ROPE_FADE_SECS).clamp(0.0, 1.0);
                ROPE_MAX_ALPHA + (ROPE_MIN_ALPHA - ROPE_MAX_ALPHA) * k
            }
            // Дети спрятаны — прозрачность роли не играет, но значение
            // остаётся тем, на котором эффект замер.
            Phase::Fly => ROPE_MIN_ALPHA,
        }
    }

    /// Стадия через `t` секунд после рождения объекта и время внутри неё.
    pub fn at(t: f32) -> (Phase, f32) {
        let transform = TRANSFORM.secs();
        if t < transform {
            return (Phase::Transform, t.max(0.0));
        }
        if t < transform + ROPE.secs() {
            return (Phase::Rope, t - transform);
        }
        (Phase::Fly, t - transform - ROPE.secs())
    }
}

/// Радиус спирали на попытке `tries`: `radius := radius+shiftr` выполняется в
/// начале каждой итерации (`misc.script:5123`).
fn radius_at(aabb_radius: f32, tries: u32) -> f32 {
    aabb_radius + PLACE_SHIFT * (tries + 1) as f32
}

/// Точка-кандидат попытки `tries` спирали поиска (`misc.script:5121-5125`).
///
/// `center` — позиция академии `(x, z)`, `aabb_radius` — максимум модулей
/// компонент её кастомного AABB (`misc.script:5093-5106`). Радиус растёт на
/// [`PLACE_SHIFT`] КАЖДУЮ попытку, включая первую, поэтому шар никогда не
/// садится вплотную к зданию.
pub fn place_candidate(center: (f32, f32), aabb_radius: f32, tries: u32) -> (f32, f32) {
    let radius = radius_at(aabb_radius, tries);
    let angle = (tries as f32 * PLACE_ANGLE_STEP_DEG).to_radians();
    let drift = tries.saturating_sub(PLACE_DRIFT_AFTER) as f32 * PLACE_SHIFT;
    (
        center.0 + radius * angle.cos() + drift,
        center.1 + radius * angle.sin() + drift,
    )
}

/// Место шара: спираль вокруг академии до первой точки, куда влезает
/// `collision2x2` (`misc.script:5119-5142`).
///
/// `free` — проверка `_misc_CanPlaceBuilding` (`misc.script:5126`); у нас она
/// приходит извне, потому что коллизии живут не здесь. После
/// [`PLACE_MAX_TRIES`] неудач оригинал ставит шар силой: тот же (уже
/// выросший) радиус, угол [`PLACE_FALLBACK_ANGLE_DEG`] и БЕЗ сноса
/// (`misc.script:5131-5139`) — то есть точно на юг от академии.
pub fn search_place(
    center: (f32, f32),
    aabb_radius: f32,
    free: impl Fn(f32, f32) -> bool,
) -> (f32, f32) {
    let mut tries = 0u32;
    loop {
        let p = place_candidate(center, aabb_radius, tries);
        if free(p.0, p.1) {
            return p;
        }
        if tries > PLACE_MAX_TRIES {
            let radius = radius_at(aabb_radius, tries);
            let angle = PLACE_FALLBACK_ANGLE_DEG.to_radians();
            return (
                center.0 + radius * angle.cos(),
                center.1 + radius * angle.sin(),
            );
        }
        tries += 1;
    }
}

/// Узел кольца облёта номер `i` (0 — точка старта, `:36-44`,
/// 1..=[`FLY_RING_NODES`] — кольцо, `:57-70`) и его скорость
/// (`onaclanimationfloat.inc`).
pub fn fly_node(start: (f32, f32), i: u32) -> ((f32, f32), f32) {
    if i == 0 {
        return (start, FLY_SPEED);
    }
    let mut angle = FLY_START_ANGLE_DEG + i as f32 * 10.0;
    if angle >= 360.0 {
        angle -= 360.0;
    }
    let a = angle.to_radians();
    (
        (
            start.0 + FLY_RADIUS * a.cos(),
            start.1 + FLY_RADIUS * a.sin(),
        ),
        FLY_SPEED * FLY_RING_SPEED_FACTOR,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Исходник модуля без CRLF: `include_str!` тянет файл байт в байт, а
    /// репозиторий держит `.rs` в LF только через `.gitattributes`. Эскейпы,
    /// а не живые символы: `cargo fmt` живой возврат каретки в литерале
    /// разворачивает, и сторож молча становится no-op.
    fn source(text: &str) -> String {
        text.replace("\r\n", "\n")
    }

    /// Первая попытка: угол 0, радиус уже вырос на шаг — шар садится строго на
    /// восток от академии, на `aabb+2.5` (`misc.script:5121-5125`).
    #[test]
    fn first_candidate_is_east_of_the_hall() {
        let (x, z) = place_candidate((10.0, 20.0), 4.0, 0);
        assert!((x - (10.0 + 6.5)).abs() < 1e-4, "x = {x}");
        assert!((z - 20.0).abs() < 1e-4, "z = {z}");
    }

    /// Снос `MaxFloat(0, numTries-18)*shiftr` включается ПОСЛЕ 18-й попытки и
    /// добавляется к обеим координатам (`misc.script:5124-5125`).
    #[test]
    fn drift_starts_after_eighteen_tries() {
        let plain = place_candidate((0.0, 0.0), 0.0, 18);
        let radius = radius_at(0.0, 18);
        let a: f32 = (18.0f32 * PLACE_ANGLE_STEP_DEG).to_radians();
        assert!(
            (plain.0 - radius * a.cos()).abs() < 1e-3,
            "снос ещё нулевой"
        );
        let drifted = place_candidate((0.0, 0.0), 0.0, 20);
        let r20 = radius_at(0.0, 20);
        let a20: f32 = (20.0f32 * PLACE_ANGLE_STEP_DEG).to_radians();
        assert!(
            (drifted.0 - (r20 * a20.cos() + 5.0)).abs() < 1e-3,
            "снос 2×2.5"
        );
        assert!((drifted.1 - (r20 * a20.sin() + 5.0)).abs() < 1e-3);
    }

    /// Поиск берёт первую свободную точку спирали.
    #[test]
    fn search_takes_the_first_free_candidate() {
        // Свободно всё, что дальше 12 тайлов от академии по x.
        let p = search_place((0.0, 0.0), 4.0, |x, _| x > 12.0);
        let want = (0..)
            .map(|t| place_candidate((0.0, 0.0), 4.0, t))
            .find(|(x, _)| *x > 12.0)
            .unwrap();
        assert_eq!(p, want);
    }

    /// Место не нашлось совсем: шар ставится силой на юг, без сноса, на
    /// радиусе 38-й попытки (`misc.script:5131-5139`).
    #[test]
    fn hopeless_search_falls_back_to_the_south() {
        let (x, z) = search_place((100.0, 200.0), 3.0, |_, _| false);
        let radius = 3.0 + PLACE_SHIFT * 38.0;
        assert!(
            (x - 100.0).abs() < 1e-2,
            "cos(270°) = 0, сноса нет: x = {x}"
        );
        assert!((z - (200.0 - radius)).abs() < 1e-2, "z = {z}");
    }

    /// Длительности циклов из `.aaf` при `Interval = 30` мс.
    #[test]
    fn cycle_lengths_match_the_aaf() {
        assert_eq!(TRANSFORM.frames(), 134);
        assert_eq!(IDLE.frames(), 60);
        assert_eq!(ROPE.frames(), 35);
        assert_eq!(FLY.frames(), 70);
        assert!((TRANSFORM.secs() - 4.02).abs() < 1e-3);
        assert!((ROPE.secs() - 1.05).abs() < 1e-3);
        assert!((FLY.secs() - 2.1).abs() < 1e-3);
        assert_eq!(Phase::Transform.cycle(), TRANSFORM);
        assert_eq!(Phase::Rope.cycle(), ROPE);
        assert_eq!(Phase::Fly.cycle(), FLY);
    }

    /// Автомат линеен: transform (один раз) → rope (один раз) → fly (вечно).
    #[test]
    fn phases_run_once_and_end_in_flight() {
        assert_eq!(Phase::Transform.next(), Some(Phase::Rope));
        assert_eq!(Phase::Rope.next(), Some(Phase::Fly));
        assert_eq!(Phase::Fly.next(), None);
        assert!(!Phase::Transform.looped() && !Phase::Rope.looped());
        assert!(Phase::Fly.looped());

        assert_eq!(Phase::at(0.0).0, Phase::Transform);
        assert_eq!(Phase::at(4.0).0, Phase::Transform);
        assert_eq!(Phase::at(4.1).0, Phase::Rope);
        let (p, t) = Phase::at(4.02 + 0.5);
        assert_eq!(p, Phase::Rope);
        assert!((t - 0.5).abs() < 1e-3);
        assert_eq!(Phase::at(10.0).0, Phase::Fly);
    }

    /// Верёвки: видны и непрозрачны при надувании, гаснут до 0.4 за 1.1 с на
    /// стадии `rope`, на `fly` спрятаны совсем.
    #[test]
    fn ropes_fade_then_vanish() {
        assert!(Phase::Transform.children_visible());
        assert!(Phase::Rope.children_visible());
        assert!(!Phase::Fly.children_visible());
        assert!((Phase::Transform.children_alpha(9.0) - 1.0).abs() < 1e-6);
        assert!((Phase::Rope.children_alpha(0.0) - 1.0).abs() < 1e-6);
        assert!((Phase::Rope.children_alpha(0.55) - 0.7).abs() < 1e-3);
        assert!((Phase::Rope.children_alpha(1.1) - 0.4).abs() < 1e-6);
        assert!(
            (Phase::Rope.children_alpha(5.0) - 0.4).abs() < 1e-6,
            "Loop = False — держит конечное значение"
        );
    }

    /// Кольцо облёта: узел 0 — сама точка старта на полной скорости, узлы
    /// 1..36 — окружность радиуса 50 с шагом 10° от 10°, скорость 0.9.
    #[test]
    fn flight_ring_matches_the_behaviour() {
        let start = (7.0, -3.0);
        assert_eq!(fly_node(start, 0), (start, FLY_SPEED));
        let (p1, s1) = fly_node(start, 1);
        let a: f32 = 20.0f32.to_radians();
        assert!((p1.0 - (start.0 + FLY_RADIUS * a.cos())).abs() < 1e-3);
        assert!((p1.1 - (start.1 + FLY_RADIUS * a.sin())).abs() < 1e-3);
        assert!((s1 - 0.9).abs() < 1e-6);
        // Узел 35: угол 360 обнуляется в самом скрипте (`:60-61`).
        let (p35, _) = fly_node(start, 35);
        assert!((p35.0 - (start.0 + FLY_RADIUS)).abs() < 1e-3, "{p35:?}");
        assert!((p35.1 - start.1).abs() < 1e-3);
        assert_eq!(FLY_RING_NODES, 36);
        assert_eq!(FLY_HEIGHT, 0.0, "узлы пути на высоте объекта");
    }

    /// Текстовые ссылки на происхождение данных. Поведение и масть
    /// проверяет интеграционный тест в buildings/balloon/tests.rs.
    #[test]
    fn doc_keeps_the_ownership_and_color_references() {
        let src = source(include_str!("balloon.rs"));
        assert!(
            src.contains("writenewp.inc:31-32"),
            "ссылка на покраску шара потерялась"
        );
        assert!(
            src.contains("gc_playerind_misc"),
            "владелец шара — служебный игрок, ссылка потерялась"
        );
        assert!(
            src.contains("misc.script:5087-5155"),
            "ссылка на _misc_CreateBalloon потерялась"
        );
    }
}
