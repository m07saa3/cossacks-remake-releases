//! Генерация классов юнитов из спеков оригинала (`extracted/units.ron`,
//! читает `data::SpecDb`) — для песочницы редактора и полноценных армий.
//!
//! Правила конверсии единиц — те же, что в эталонных m1-классах
//! (scenario.rs): 1 мировая единица = 1 тайл = 160/3 px (gc_pixels_to_tile =
//! 53.3333, dmscript.global:172); тики = кадры × 20/32 (кадр оригинала =
//! 1/32 с, у нас 20 тиков/с); radiusmin < 3.5 тайла обнуляется движком;
//! pause 0 (темп задаёт анимация в движке) — длина цикла `attackN`, см.
//! `anim_pause_ticks`.
//!
//! Скорость (пакет Я3, запись `sim.unit-speed`): шаг ПЕРСОНАЛЬНЫЙ и живёт не в
//! скриптах, а в данных анимации — `TrackPointMoveStep` цикла ходьбы
//! (`data/animations/ref/refspeed.acl` через `<sid>.prop` → `acl.lib` →
//! `<юнит>.acl`, разбор — `spec_extractor::acl`), за интервал
//! `MoveStepInterval = 25` мс (`data/objects/ref/refunit.prop:177`). Отсюда
//!
//! ```text
//! тайлов/с = acl.movestep * 1000 / acl.movestepinterval
//! ```
//!
//! **`walkintervalfactor` в эту формулу НЕ входит** (поправка ночи N-K8,
//! запись `sim.unit-speed`). Он попадает в `IntervalFactor` объекта
//! (`units/unit.inc/ontagstates.inc:512` кладёт `walkintervalfactor` в
//! `animinterval`, `:938-939` — `SetGameObjectIntervalFactorByHandle`), то есть
//! растягивает ТЕМП ПРОИГРЫВАНИЯ анимации, а не шаг трек-поинта: интервал шага
//! движок масштабирует отдельным свойством `TrackPointMoveStepInterval`, и его
//! трогают только апгрейды скорости (`initial.inc:229-237`,
//! `gc_upg_type_speedperc`, `player.script:1927-1940`). Разбор скриптов —
//! `docs/spec/formations.md` §10. Решает ЗАМЕР по оригиналу
//! (`docs/spec/observed-timings.md` §4.6): крестьянин идёт **1.425 ± 1 %**
//! тайла/с, то есть 1.5 (0.0375 × 1000 / 25) и никак не 1.2 (та же величина,
//! делённая на 1.25) — расхождение гипотез 25 %, промах вне погрешности.
//!
//! До пакета Я3 базовый шаг считался ОБЩИМ (0.03 → 1.2 тайла/с) — это верно
//! только для пехоты. Настоящие числа: пехота 0.03 = 1.2 тайла/с
//! (refspeed.acl:7, infantry.acl), крестьянин 0.0375 = 1.5 (peasant.acl),
//! тяжёлый конь 0.0525 = 2.1 (hardhorse.acl), быстрый конь 0.09 = 3.6
//! (fasthorse.acl), шотландский мечник 0.04 = 1.6
//! (infantryswordsmansco.acl), пушка/гаубица/рамная 0.020625 = 0.825, мортира
//! 0.0225 = 0.9, органка 0.018 = 0.72 (refspeed.acl:40, 48, 57, 66).
//!
//! Поворот: `rotatespeed * 2.225` градуса за шаг `TurnStepInterval = 50` мс
//! (`units/unit.inc/ontagstates.inc:454`, `459`, `530`; refunit.prop:191) —
//! ровно один наш тик. Независимая проверка — `TrackPointTurnStep` в
//! `refspeed.acl` (2.225 у пушки при rotatespeed 1, 8.9 у гаубицы и мортиры
//! при 4, 11.125 у органки и всей пехоты при 5).
//!
//! Фильтр: наземные боевые юниты (пехота, стрелки, гренадеры, лучники,
//! кавалерия, крестьяне — категория «пехота» редактора C3) И АРТИЛЛЕРИЯ
//! (`objprop.bartillery`, ровно пять sid: cannon, howitzer, mortar,
//! multicannon, framegun — unit.script:1725, 1757, 1788, 1815, 1847).
//! Корабли, здания и mis*-объекты исключаются — их механик в ядре нет.
//!
//! Оружие: ядро несёт один WeaponClass — берём из спека оружие с
//! максимальной дальностью среди поддерживаемых видов (pike, sword, bullet,
//! cannister, arrow, cannonball, firearrow, mortarball, heal). Стрелки с
//! милишным запасным оружием (гренадеры) в ядре только стреляют — как и
//! мушкетёры m1. `heal` — лечение священника (N-K17): вид без столбца защиты,
//! урон прибавляется к `hp` цели ([`crate::class::KIND_HEAL`]).

use crate::building::{self, BuildingClass, Footprint, CLEARANCE_DEFAULT, USAGE_MINE};
use crate::class::{
    UnitClass, WeaponClass, NUM_KINDS, NUM_RESOURCES, SHOT_BACK, SHOT_FORWARD, SHOT_LEFT,
    SHOT_RIGHT,
};
use crate::fx::{Fx, V2};
pub use data::{BuildingDb, BuildingSpec, SpecDb, UnitSpec, WeaponSpec};

/// gc_obj_usage_* (dmscript.global:307-338), допущенные в генерацию.
const USAGE_FASTHORSE: i64 = 8;
const USAGE_GRENADIER: i64 = 11;
const USAGE_LIGHTINFANTRY: i64 = 20;
const USAGE_SHOOTER: i64 = 21;
const USAGE_HARDHORSE: i64 = 22;
const USAGE_PEASANT: i64 = 23;
const USAGE_HORSESHOOTER: i64 = 24;
const USAGE_ARCHER: i64 = 30;

/// Радиус тела по умолчанию, px (gc_obj_radius_default, dmscript.global:665);
/// кавалерия несёт свой radius_px=15 в спеке (gc_obj_radius_horse).
const DEFAULT_RADIUS_PX: i64 = 10;

/// gc_obj_weapon_kind_* (dmscript.global:278) → `weapkind` ядра.
/// None — вид ядру неизвестен (в шиппящейся игре таких не осталось).
///
/// Первые шесть — СТОЛБЦЫ `SetObjBaseProtection` (unit.script:510-518), их
/// нумерация наша. `mortarball` столбца защиты не имеет вовсе (у оригинала
/// `objbase.protection[mortarball]` всегда 0, `projectiles.md` §6.2), но как
/// ЗНАЧЕНИЕ `weapkind` он существует и нужен мортире — единственному юниту, у
/// которого это оружие с максимальной дальностью (2600 px). У гренадеров
/// граната бьёт на 500-600 px против 900 у мушкета, поэтому выбор ствола
/// впуском `mortarball` не меняется.
fn weapon_kind(kind: &str) -> Option<u8> {
    let kinds = [
        ("gc_obj_weapon_kind_pike", crate::class::KIND_PIKE),
        ("gc_obj_weapon_kind_sword", crate::class::KIND_SWORD),
        ("gc_obj_weapon_kind_bullet", crate::class::KIND_BULLET),
        ("gc_obj_weapon_kind_cannister", crate::class::KIND_CANNISTER),
        ("gc_obj_weapon_kind_arrow", crate::class::KIND_ARROW),
        // cannonball = 7 в скриптах, но в protection он 6-й столбец
        (
            "gc_obj_weapon_kind_cannonball",
            crate::class::KIND_CANNONBALL,
        ),
        (
            "gc_obj_weapon_kind_mortarball",
            crate::class::KIND_MORTARBALL,
        ),
        // Огненная стрела: столбца защиты у неё нет (`projectiles.md` §6.2),
        // но как ЗНАЧЕНИЕ `weapkind` она существует и нужна слоту 1 лучника и
        // татарина — тому самому, что носит `attmask` (unit.script:1005-1010,
        // 1673-1678). Без неё слот выпадал из класса, и «огненная стрела по
        // зданию» была недостижима в принципе.
        ("gc_obj_weapon_kind_firearrow", crate::class::KIND_FIREARROW),
        // Лечение священника (N-K17): столбца защиты нет, зато без этой строки
        // ЕДИНСТВЕННЫЙ ствол priest/pope/mullah/padre выбрасывался, и класс
        // собирался без оружия — нанятый священник не делал ничего вовсе.
        ("gc_obj_weapon_kind_heal", crate::class::KIND_HEAL),
    ];
    kinds
        .iter()
        .find(|(k, _)| kind.eq_ignore_ascii_case(k))
        .map(|(_, v)| *v)
}

/// `gc_obj_weapon_kind_*` (dmscript.global:280-287) → столбец `protection`
/// ядра ([`crate::class::KIND_*`], порядок аргументов
/// `SetObjBaseProtection`, unit.script:510-517). `firearrow` (6),
/// `mortarball` (8) и `heal` (9) столбца не имеют.
const SCRIPT_KIND_TO_COLUMN: [(i64, u8); 6] = [
    (1, crate::class::KIND_PIKE),
    (2, crate::class::KIND_SWORD),
    (3, crate::class::KIND_BULLET),
    (4, crate::class::KIND_CANNISTER),
    (5, crate::class::KIND_ARROW),
    (7, crate::class::KIND_CANNONBALL),
];

fn ratio(n: i64, d: i64) -> Fx {
    Fx::from_num(n) / Fx::from_num(d)
}

/// px → тайлы: 1 тайл = 160/3 px.
fn px_to_tiles(px: i64) -> Fx {
    ratio(px * 3, 160)
}

/// Кадры оригинала (1/32 с) → тики (1/20 с), округление к ближайшему.
fn frames_to_ticks(frames: i64) -> u16 {
    ((frames * 20 + 16) / 32).clamp(0, u16::MAX as i64) as u16
}

/// "0.0375" → (375, 10000): точное десятичное представление рациональных
/// величин анимации (`acl.movestep`, `acl.turnstep`, `walkintervalfactor`) —
/// экстрактор пишет их строкой, потому что float в ядре запрещён.
fn parse_decimal(s: &str) -> Option<(i64, i64)> {
    let (int, frac) = s.split_once('.').unwrap_or((s, ""));
    if int.is_empty() || !int.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if !frac.bytes().all(|b| b.is_ascii_digit()) || frac.len() > 9 {
        return None;
    }
    let mut num: i64 = int.parse().ok()?;
    let mut den: i64 = 1;
    for b in frac.bytes() {
        num = num.checked_mul(10)?.checked_add(i64::from(b - b'0'))?;
        den = den.checked_mul(10)?;
    }
    (num > 0).then_some((num, den))
}

/// `TrackPointMoveStep` цикла ходьбы и `MoveStepInterval` из спека
/// (ключи `acl.*`, [`spec_extractor::acl`]). Копии игры нет — запасной путь:
/// общий шаг `refunit.acl:41` = 0.03 тайла за 25 мс, то есть модель до Я3.
const DEFAULT_MOVE_STEP: (i64, i64) = (3, 100);
const DEFAULT_MOVE_INTERVAL_MS: i64 = 25;

/// Скорость юнита, тайлов/с (см. док модуля): `movestep * 1000 / interval`.
///
/// `walkintervalfactor` здесь НЕ участвует — он темп анимации, а не шага
/// (ontagstates.inc:512, 938-939; замер observed-timings.md §4.6).
fn speed(spec: &UnitSpec) -> Fx {
    let (num, den) = spec
        .extra_named
        .get("acl.movestep")
        .and_then(|s| parse_decimal(s))
        .unwrap_or(DEFAULT_MOVE_STEP);
    let interval = spec
        .extra
        .get("acl.movestepinterval")
        .copied()
        .filter(|v| *v > 0)
        .unwrap_or(DEFAULT_MOVE_INTERVAL_MS);
    // (num/den) * 1000 / interval
    ratio(num * 1000, den * interval)
}

/// `gc_obj_rotatespeed_default = 5` (dmscript.global:622) — множитель шага
/// поворота у всех, кому `objprop.rotatespeed` не присвоен.
const ROTATESPEED_DEFAULT: i64 = 5;

/// Шаг поворота за тик, градусов: `rotatespeed * 2.225`
/// (`units/unit.inc/ontagstates.inc:454`, `459`, `530`; интервал шага
/// `TurnStepInterval = 50` мс, refunit.prop:191 — ровно один наш тик при
/// 20 Гц, поэтому пересчёта нет).
fn turn_step(spec: &UnitSpec) -> Fx {
    let rs = spec
        .extra
        .get("rotatespeed")
        .copied()
        .unwrap_or(ROTATESPEED_DEFAULT);
    ratio(rs * 2225, 1000)
}

/// `TrackPointTurnStep` цикла ходьбы из спека (ключ `acl.turnstep`,
/// [`spec_extractor::acl`]) — доворот корпуса ПО ХОДУ за шаг
/// `TurnStepInterval = 50` мс, то есть за наш тик
/// ([`crate::UnitClass::move_turn_step`]). Ключа нет (нет копии игры) —
/// умолчание `refunit.acl:9` = 10 °/шаг.
const DEFAULT_MOVE_TURN_STEP: (i64, i64) = (10, 1);

fn move_turn_step(spec: &UnitSpec) -> Fx {
    let (num, den) = spec
        .extra_named
        .get("acl.turnstep")
        .and_then(|s| parse_decimal(s))
        .unwrap_or(DEFAULT_MOVE_TURN_STEP);
    ratio(num, den)
}

/// Класс, который должен доехать до `World::classes` (см. док модуля).
///
/// С кирпича N-K81 сюда же проходят ВОДНЫЕ классы (`objprop.media =
/// gc_obj_media_water`, `unit.script:1860`): девять sid поставки — `battleship`,
/// `chaika`, `ferry`, `fishboat`, `frigate`, `galley`, `xebec`, `yacht`,
/// `yachttur`. Их `usage` (`fisher = 16`, `battleship = 14`, `frigate = 25`,
/// `galley = 26`, `yacht = 27`, `transport = 29`, `dmscript.global:321-336`)
/// в сухопутный список не входит и войти не может — среда решает раньше
/// специальности.
fn is_core_class(spec: &UnitSpec) -> bool {
    const ALLOWED: [i64; 8] = [
        USAGE_FASTHORSE,
        USAGE_GRENADIER,
        USAGE_LIGHTINFANTRY,
        USAGE_SHOOTER,
        USAGE_HARDHORSE,
        USAGE_PEASANT,
        USAGE_HORSESHOOTER,
        USAGE_ARCHER,
    ];
    if spec.sid.starts_with("mis") || spec.maxhp <= 0 {
        return false;
    }
    // Среда — раньше специальности: `objprop.media` (unit.script:1860).
    if spec.extra.get("media").copied() == Some(i64::from(crate::class::MEDIA_WATER)) {
        return true;
    }
    // Артиллерия — по КАНОНИЧЕСКОМУ флагу `objprop.bartillery`, а не по usage:
    // `usage` у орудий пересекается с корабельным (`cannon = 10` носят и пушка,
    // и рамная), а флаг стоит ровно у пяти sid (unit.script:1725, 1757, 1788,
    // 1815, 1847). Корабли за бортом: `bartillery` у них нет.
    if spec.extra.get("bartillery").is_some_and(|v| *v != 0) {
        return true;
    }
    spec.extra.get("usage").is_some_and(|u| ALLOWED.contains(u))
}

/// Запасная пауза, если цикла атаки в данных анимации нет: правило до кирпича
/// N-K26 («`pause = 0` → 10 тиков»). Из 68 стволов с `pause = 0` в
/// `extracted/units.ron` под него не попадает ни один — клип `attackN` есть у
/// всех, — но спек может приехать без ключей `acl.*` (нет копии игры).
const PAUSE_TICKS_NO_ANIM: u16 = 10;

/// Множитель темпа анимации ДЕЙСТВИЯ АТАКИ: `animinterval := 0.8`
/// (`units/unit.inc/ontagstates.inc:267-268`), который движок ставит объекту
/// через `SetGameObjectIntervalFactorByHandle` (`:938-939`).
///
/// Фактор **ДЕЛИТ** такт кадра, а не умножает. Движок держит исходный
/// `Interval` актёра в `+0x100`, скриптовый `IntervalFactor` — в `+0xf8`
/// объекта анимации и пересчитывает рабочий такт
/// `+0xfc := Round(+0x100 / +0xf8)`: `fild [esi+0x100]; fdiv [ebx+0xf8];
/// call 0x004a6a5c; mov [esi+0xfc], eax`
/// (`cossacks.exe:0x00568baf..0x00568bc7`; запись поля — `0x00655eac`,
/// регистрация имени — `0x0062c03b`; расход времени по `+0xfc` —
/// `0x005524c0`). Значит 0.8 — это скорость 80 %, и цикл атаки он
/// УДЛИНЯЕТ: кадр `Round(33 / 0.8)` = 41 мс, а не 26.
///
/// Спека `weapon-swap.md` §4 (врезка «Правка 2026-09-06») и §7 п. 3 (в). До
/// кирпича N-K139 здесь стоял обратный знак (`× 4/5`) со ссылкой на
/// `acl-lod.md` §5.3, где направление было выведено, а не открыто по коду;
/// весь темп боя шёл в `41/26.4` = 1.55 раза быстрее оригинала.
const ATTACK_INTERVAL_FACTOR: (i64, i64) = (4, 5);

/// `gc_unit_meleeattackradius` = 3.5 тайла (`dmscript.global:197`) — порог,
/// по которому `_unit_TryAttack` отличает ближний бой от дальнобойного:
/// `var melee : Boolean = radiusmax<=gc_unit_meleeattackradius`
/// (`lib/unit.script:8013`). От него зависит, крутится ли петля `attackN` во
/// время паузы (см. [`anim_pause_ticks`]).
const MELEE_ATTACK_RADIUS: Fx = Fx::lit("3.5");

/// Длина цикла атаки, замаха и такт актёра из спека (ключи
/// `acl.attack{N}frames`, `acl.attack{N}prepareframes`, `acl.frameinterval`;
/// кладёт `spec_extractor::acl::attach_attack_cycles` разбором
/// `.acl`/`.aaf`/`.actor` игры).
#[derive(Clone, Copy, Debug, Default)]
struct AttackAnim {
    /// Кадров в петле `attackN` для слота оружия N (0 — данных нет).
    frames: [i64; 3],
    /// Кадров ЗАМАХА в переходе `idle → attackN` (кирпич N-K30): −1 — данных
    /// нет, 0 — замаха у перехода нет.
    prepare: [i64; 3],
    /// Кадров клипа `trans{M}{N}` перехода СО СМЕНОЙ СТВОЛА, индекс `[M][N]`
    /// (кирпич N-K90): −1 — записи перехода в контроллере нет (пушка,
    /// галера), 0 — запись есть, а клипа нет в `.aaf`. Диагональ всегда −1:
    /// пары `attack{N} From idle{N}` в `.acl` нет вовсе (инвариант N-K31).
    trans: [[i64; 3]; 3],
    /// `Interval` актёра, мс на кадр (0 — данных нет).
    interval_ms: i64,
}

impl AttackAnim {
    /// Пусто: темп берётся запасным правилом.
    const NONE: Self = Self {
        frames: [0; 3],
        prepare: [-1; 3],
        trans: [[-1; 3]; 3],
        interval_ms: 0,
    };

    /// Период удара слота с учётом паузы ствола (`pause_frames`, третий
    /// аргумент `SetObjBaseWeapon`, в кадрах 1/32 с). None — цикла атаки в
    /// данных нет, темп берётся запасным правилом.
    fn pause_ticks(&self, slot: usize, pause_frames: i64) -> Option<u16> {
        anim_pause_ticks(pause_frames, *self.frames.get(slot)?, self.interval_ms)
    }

    /// Замах перед ПЕРВЫМ ударом (`prepare{N}` в переходе `idle → attackN`).
    /// None — данных нет; 0 — замаха у перехода нет.
    fn windup_ticks(&self, slot: usize) -> Option<u16> {
        let frames = *self.prepare.get(slot)?;
        if frames < 0 || self.interval_ms <= 0 {
            return None;
        }
        anim_frames_to_ticks(frames, self.interval_ms)
    }

    /// ЦЕНА СМЕНЫ СТВОЛА `from` → `to` (клип `trans{M}{N}`, кирпич N-K90) в
    /// тиках. None — записи перехода в данных нет; 0 — есть, а клипа в
    /// `.aaf` нет. Множитель темпа тот же, что у замаха и цикла атаки: это
    /// переход В состояние атаки (`animinterval := 0.8`,
    /// `units/unit.inc/ontagstates.inc:267-268`), и он ДЕЛИТ такт кадра
    /// ([`ATTACK_INTERVAL_FACTOR`]) — 41 мс на кадр.
    fn swap_ticks(&self, from: usize, to: usize) -> Option<u16> {
        let frames = *self.trans.get(from)?.get(to)?;
        if frames < 0 || self.interval_ms <= 0 {
            return None;
        }
        anim_frames_to_ticks(frames, self.interval_ms)
    }
}

/// Темп удара при `pause = 0`: движок паузы не ставит вовсе
/// (`_unit_ApplyAttackPause`: `bNeedPause := (attpause>0)`, `unit.script:10759`,
/// затем `if (not bNeedPause) then attpause := 0`, `:10786`), и удары гонит
/// петля состояния `attackN` контроллера `.acl` — по одному
/// `actExecuteState(OnAclAnimationReachedAttack)` на проигрывание клипа
/// (`animations/acl/infantry.acl:1732-1765`).
///
/// ```text
/// пауза = кадры цикла × Round(Interval актёра / 0.8)   (мс)
/// ```
///
/// `Interval = 33` мс (`actors/ref/refobj.actor:82`), а НЕ `gc_frames_to_time`
/// = 1/32: скриптовая константа пересчитывает данные Cossacks 1 и темпом
/// рендера не является (спека `acl-lod.md` §5.3). Выбор подтверждён замером
/// оригинала — `observed-timings.md` §4.1.1: период удара крестьянина молотком
/// 0.4290 ± 0.0008 с при 13 кадрах цикла `construct` = 13 × 33 мс = 0.429 с;
/// вариант с 1/32 мимо на 5.6 %. Множителя там нет: `construct` — действие
/// СТРОЙКИ, `animinterval` ему ставится 1.0 (`ontagstates.inc:269-270`), и
/// замер поэтому знак [`ATTACK_INTERVAL_FACTOR`] не проверяет — он проверяет
/// только сам `Interval`. Кадры считаются ВКЛЮЧИТЕЛЬНО, как в самих
/// скриптах игры (`frames := 1+ef-sf` в закомментированном блоке
/// `unit.script:10763-10780` — свидетельство о единицах, не рабочая ветка).
///
/// Округление — к ближайшему тику (50 мс); ошибка ≤ 25 мс, у пикинёра
/// 15 кадров = 615 мс → 12 тиков (600 мс, −2.4 %).
///
/// # Пауза ствола больше нуля — ТОЛЬКО ближний бой (кирпич N-K29, круг 2)
///
/// Событие удара живёт на цикле анимации и, пока пауза не вышла, не делает
/// ничего: тело обработчика открыто условием `arg_obj.attackdelay=0`
/// (`units/unit.inc/onaclanimationreachedattack.inc:9`), а сама пауза
/// назначается заново уже внутри открытого тела (`:28`,
/// `_unit_ApplyAttackPause`). Отсюда квантование периода вверх по циклу:
///
/// ```text
/// период = ceil(пауза / цикл) × цикл
/// ```
///
/// **Но в петле остаётся только РУКОПАШНАЯ.** `_unit_TryAttack` закорачивает
/// проверку паузы для ближнего боя и оставляет её дальнобойным:
///
/// ```text
/// unit.script:8013   var melee : Boolean = radiusmax<=gc_unit_meleeattackradius;
///             :8181   var bAttackPauseOk : Boolean = melee or TObj(pobj).attackdelay=0;
///             :8321-8330  if (not bAttackPauseOk) … actiontag := action_none;
///                                                   movetag := move_idle;
///             :8331-8340  иначе — обратный вход: actiontag := action_attack
/// ```
///
/// А зовётся `_unit_TryAttack` по концу КАЖДОГО клипа атаки
/// (`units/unit.inc/onaclanimationreachedattackend.inc:9-12`). Значит стрелок
/// с недошедшей паузой ВЫХОДИТ из `attackN` в `idle{N}`, петля не крутится,
/// событие удара не приходит вовсе, а когда пауза дошла — петля стартует и
/// бьёт немедленно. Период стрелка равен паузе, квантовать его нельзя.
///
/// Порог — `gc_unit_meleeattackradius` = 3.5 тайла (`dmscript.global:197`),
/// сравнивается с `radiusmax` СВОЕГО ствола. В сегодняшних данных ветка
/// пустая: среди 74 стволов `extracted/units.ron` с `pause > 0` нет ни одного
/// с `radiusmax <= 3.5` — но она переживёт появление такого ствола.
///
/// Пауза приходит в кадрах 1/32 с (`objbase.weapon[i].pause :=
/// _misc_FramesToTime(pause)`, `lib/unit.script:539`; `gc_frames_to_time =
/// 0.03125`, `dmscript.global:174`) — это ДРУГАЯ единица, чем такт кадра
/// анимации (33 мс), и смешивать их нельзя.
///
/// Кратный случай (`пауза = k×цикл`) решается в пользу «задержка уже ноль»:
/// `attackdelay` доводится до нуля обрезкой (`nothing.inc:90-91`) в том же
/// кадре, и следующее событие цикла удар пускает.
fn anim_pause_ticks(pause_frames: i64, cycle_frames: i64, interval_ms: i64) -> Option<u16> {
    let cycle = anim_cycle_units(cycle_frames, interval_ms)?;
    // Пауза ствола в тех же 1/20 мс: кадр = 1/32 с = 31.25 мс = 625 единиц.
    let pause = pause_frames.max(0).checked_mul(PAUSE_FRAME_UNITS)?;
    // Циклов на один удар: ceil(пауза/цикл), но не меньше одного (`pause = 0` —
    // паузы нет вовсе, удар каждый цикл).
    let cycles = (pause + cycle - 1) / cycle;
    let total = cycle.checked_mul(cycles.max(1))?;
    Some(units_to_ticks(total))
}

/// Длительность отрезка анимации в тиках: кадры × `Round(Interval / 0.8)`
/// (41 мс на кадр), округление к ближайшему тику. None — данных анимации нет.
fn anim_frames_to_ticks(frames: i64, interval_ms: i64) -> Option<u16> {
    if frames == 0 {
        return Some(0);
    }
    Some(units_to_ticks(anim_cycle_units(frames, interval_ms)?))
}

/// Внутренняя единица счёта — 1/20 миллисекунды: в ней целым выходит кадр
/// паузы ствола (1/32 с = 31.25 мс). Такт кадра анимации целый и в
/// миллисекундах ([`attack_interval_ms`]).
const MS_UNIT: i64 = 20;

/// Кадр паузы ствола в единицах [`MS_UNIT`]: 1/32 с = 31.25 мс.
const PAUSE_FRAME_UNITS: i64 = 1000 * MS_UNIT / 32;

/// Тик — 50 мс.
const TICK_UNITS: i64 = 50 * MS_UNIT;

/// Такт кадра в ДЕЙСТВИИ АТАКИ, ЦЕЛЫЕ миллисекунды:
/// `Round(Interval / ATTACK_INTERVAL_FACTOR)` = `Round(33 / 0.8)` = **41**
/// (`Interval = 33`, `actors/ref/refobj.actor:82`).
///
/// Округление идёт ДО умножения на кадры — так же, как у движка: он хранит
/// целый пересчитанный такт в `+0xfc` и расходует время по нему
/// (`cossacks.exe:0x005524c0`, `acc += dt × scale × 1000 / [ebx+0xfc]`).
/// Поэтому 26 кадров дают 1066 мс, а не 1072.5 — на границе тика это разные
/// числа (спека `weapon-swap.md` §8 п. 9).
///
/// Округление — к ближайшему, ПОЛОВИНА К ЧЁТНОМУ: точная модель движка —
/// `Round_half_to_even(Interval × 5/4)` (кирпич N-K139, круг 2).
///
/// Одинарная точность делимого правило половины НЕ меняет: частное считается
/// на x87 в расширенной точности, но тут же кладётся в single
/// (`fstp dword ptr [esp]`, `cossacks.exe:0x00568bbe`), и это возвращает его
/// ровно НА половину. Для `Interval = 30`: `30 / 0.8f = 37.49999944120646`,
/// ulp single в [32, 64) = 3.81e-6, отклонение от 37.5 равно 5.6e-7 —
/// меньше половины ulp, значит ближайший single и есть 37.5.
///
/// Решает поэтому управляющее слово, под которым работает `Round`:
/// `0x004a6a5c` — это голые `fld dword [ebp+8]; fistp dword [ebp+8]` БЕЗ
/// подмены CW (соседняя `Trunc` `0x004a6a6c` свой `fnstcw; fldcw [0x8f4c0c];
/// frndint` имеет, а `Round` — нет). Управляющее слово Delphi — RC = nearest,
/// то есть ties-to-even. Итого `Round(37.5) = 38`, а не 37.
///
/// Проверочные точки: `33 → 41` (не половина), `11 → 14`, `26 → 32`,
/// `34 → 42`, `30 → 38`.
///
/// В боевых данных половинный случай (`Interval ≡ 2 mod 4`) не встречается
/// вовсе: `Interval = 33` у всех, кроме шара (`misc/balloon.actor:4` = 30),
/// буя (`misc/bui.actor:4` = 11), стрелки приказа
/// (`misc/movearrow.actor:32` = 33) и парусов (`units/attach/*_sail.actor:4`
/// = 30) — ни у одного из них нет цикла атаки.
fn attack_interval_ms(interval_ms: i64) -> Option<i64> {
    let (num, den) = ATTACK_INTERVAL_FACTOR;
    let n = interval_ms.checked_mul(den)?;
    let (q, r) = (n / num, n % num);
    // `interval_ms > 0` гарантирует вызывающий `anim_cycle_units`, поэтому
    // остаток неотрицателен и хватает трёх случаев.
    Some(match (r * 2).cmp(&num) {
        core::cmp::Ordering::Less => q,
        core::cmp::Ordering::Greater => q + 1,
        // Ровно половина — к ЧЁТНОМУ (управляющее слово Delphi).
        core::cmp::Ordering::Equal => q + (q & 1),
    })
}

/// Кадры анимации → единицы [`MS_UNIT`]: кадры × [`attack_interval_ms`].
fn anim_cycle_units(frames: i64, interval_ms: i64) -> Option<i64> {
    if frames <= 0 || interval_ms <= 0 {
        return None;
    }
    frames
        .checked_mul(attack_interval_ms(interval_ms)?)?
        .checked_mul(MS_UNIT)
}

/// Единицы [`MS_UNIT`] → тики, округление к ближайшему, минимум один тик.
fn units_to_ticks(units: i64) -> u16 {
    let ticks = (units + TICK_UNITS / 2) / TICK_UNITS;
    ticks.clamp(1, i64::from(u16::MAX)) as u16
}

/// Цикл атаки из спека (ключи `acl.*`, [`spec_extractor::acl`]).
fn attack_anim(spec: &UnitSpec) -> AttackAnim {
    const KEYS: [&str; 3] = [
        "acl.attack0frames",
        "acl.attack1frames",
        "acl.attack2frames",
    ];
    let mut out = AttackAnim {
        interval_ms: spec
            .extra
            .get("acl.frameinterval")
            .copied()
            .unwrap_or_default(),
        ..AttackAnim::NONE
    };
    for (slot, key) in KEYS.iter().enumerate() {
        out.frames[slot] = spec.extra.get(*key).copied().unwrap_or_default();
    }
    // Замах перехода `idle → attackN` (кирпич N-K30). Ключа нет — данных нет
    // (−1), а не «замаха нет»: спек без копии игры не должен молча ускорять
    // первый удар против спека с ней.
    const PREPARE: [&str; 3] = [
        "acl.attack0prepareframes",
        "acl.attack1prepareframes",
        "acl.attack2prepareframes",
    ];
    for (slot, key) in PREPARE.iter().enumerate() {
        out.prepare[slot] = spec.extra.get(*key).copied().unwrap_or(-1);
    }
    // Смена ствола внутри боя (кирпич N-K90): клип `trans{M}{N}` записи
    // `<состояние со стволом M>` → `attack{N}`. Как и с замахом, отсутствие
    // ключа — это «данных нет» (−1), а не «переход бесплатен».
    const TRANS: [[&str; 3]; 3] = [
        ["", "acl.trans01frames", "acl.trans02frames"],
        ["acl.trans10frames", "", "acl.trans12frames"],
        ["acl.trans20frames", "acl.trans21frames", ""],
    ];
    for (from, row) in TRANS.iter().enumerate() {
        for (to, key) in row.iter().enumerate() {
            if !key.is_empty() {
                out.trans[from][to] = spec.extra.get(*key).copied().unwrap_or(-1);
            }
        }
    }
    out
}

/// Конверсия одного оружия; None — вид не поддержан или аргументы неполны.
/// Порядок args — SetObjBaseWeapon: [index, damage, pause, radiusmin,
/// radiusmax, detectradiusmin, detectradiusmax].
///
/// `allow_zero_damage` — для списка СЛОТОВ: у картечи пушки `damage = 0`
/// (`unit.script:1710`), весь её урон живёт в цепочке снаряда, и выбросить
/// такой слот значило бы оставить пушку без ближнего оружия. Для «ствола
/// панели» ([`UnitClass::weapon`]) фильтр остаётся строгим.
fn convert_weapon(
    w: &WeaponSpec,
    search_px: i64,
    allow_zero_damage: bool,
    anim: &AttackAnim,
) -> Option<WeaponClass> {
    let kind = weapon_kind(&w.kind)?;
    let damage = *w.args.get(1)?;
    let pause_frames = *w.args.get(2)?;
    let range_min_px = *w.args.get(3)?;
    let range_max_px = *w.args.get(4)?;
    if (damage <= 0 && !allow_zero_damage) || range_max_px <= 0 {
        return None;
    }
    // radiusmin меньше 3.5 тайла движок обнуляет (правило m1).
    let range_min = px_to_tiles(range_min_px.max(0));
    let range_min = if range_min < ratio(7, 2) {
        Fx::ZERO
    } else {
        range_min
    };
    // Темп ударов задаёт цикл анимации ([`anim_pause_ticks`]): при `pause = 0`
    // это ровно один цикл (кирпич N-K26), при `pause > 0` — квантование паузы
    // вверх по циклу, но ТОЛЬКО у рукопашного ствола (кирпич N-K29, круг 2:
    // `melee or attackdelay=0`, `unit.script:8181`). Дальнобойный с
    // недошедшей паузой выходит из состояния атаки (`:8321-8330`) и ждёт её
    // стоя, поэтому его период равен самой паузе. Данных анимации нет —
    // прежнее приближение: пауза как точный период, а при `pause = 0`
    // запасные 10 тиков.
    let slot = (*w.args.first().unwrap_or(&0)).clamp(0, i64::MAX) as usize;
    let pause_frames = pause_frames.max(0);
    let range_max = px_to_tiles(range_max_px);
    let melee = range_max <= MELEE_ATTACK_RADIUS;
    let pause_ticks = if pause_frames == 0 || melee {
        anim.pause_ticks(slot, pause_frames)
            .unwrap_or(match pause_frames {
                0 => PAUSE_TICKS_NO_ANIM,
                f => frames_to_ticks(f),
            })
    } else {
        frames_to_ticks(pause_frames)
    };
    // Замах перед первым ударом (кирпич N-K30); данных нет — замаха нет.
    let windup_ticks = anim.windup_ticks(slot).unwrap_or(0);
    // Цена смены ствола НА ЭТОТ из каждого другого (кирпич N-K90): записи
    // перехода нет — ноль, и это факт данных (пушка, галера), а не заглушка.
    let mut swap_ticks = [0u16; 3];
    for (from, out) in swap_ticks.iter_mut().enumerate() {
        *out = anim.swap_ticks(from, slot).unwrap_or(0);
    }
    Some(WeaponClass {
        damage: damage.clamp(0, i32::MAX as i64) as i32,
        pause_ticks,
        windup_ticks,
        swap_ticks,
        range_min,
        idle_bonus: Fx::ZERO,
        range_max,
        // Автопоиск целей — searchradius юнита (как в m1), не detectradius.
        detect: px_to_tiles(search_px.max(0)),
        // args[5] = detectradiusmin, args[6] = detectradiusmax
        // (SetObjBaseWeapon, unit.script:520): окно, в котором ствол вообще
        // рассматривается (`class::select_weapon`).
        detect_min: px_to_tiles((*w.args.get(5).unwrap_or(&0)).max(0)),
        detect_max: px_to_tiles((*w.args.get(6).unwrap_or(&0)).max(0)),
        // `attmask` и `cost` — прямые присваивания, их подставляет [`convert`].
        attmask: 0,
        shot_cost: [0; NUM_RESOURCES],
        kind,
        // Тип снаряда и разброс проставляет [`attach_projectile`]: они лежат
        // не в аргументах `SetObjBaseWeapon`, а в прямых присваиваниях.
        weapon_type: crate::weapon::WEAPON_NONE,
        dispersion: Fx::ZERO,
    })
}

/// Спек → класс ядра.
fn convert(spec: &UnitSpec) -> UnitClass {
    let radius_px = spec
        .extra
        .get("radius_px")
        .copied()
        .unwrap_or(DEFAULT_RADIUS_PX);
    let search_px = spec.extra.get("searchradius").copied().unwrap_or(0);
    // Темп ударов стволов с `pause = 0` — из данных анимации ([`attack_anim`]).
    let anim = attack_anim(spec);
    let mut protection = [0i32; NUM_KINDS];
    for (slot, v) in protection.iter_mut().zip(&spec.protection) {
        *slot = (*v).clamp(0, i32::MAX as i64) as i32;
    }
    // `objbase.protection[kind] := N` ПРЯМЫМ присваиванием, мимо
    // `SetObjBaseProtection`: во всей игре такое ровно одно —
    // `objbase.protection[gc_obj_weapon_kind_cannister] := 500` у органки
    // (unit.script:1821). Экстрактор кладёт его в `extra` под индексом
    // СКРИПТОВ (dmscript.global:280-287), а у нас нумерация своя — по
    // столбцам `SetObjBaseProtection` (unit.script:512-517).
    for (script_ix, our_ix) in SCRIPT_KIND_TO_COLUMN {
        if let Some(v) = spec.extra.get(&format!("protection[{script_ix}]")) {
            protection[our_ix as usize] = (*v).clamp(0, i32::MAX as i64) as i32;
        }
    }
    let mut price = [0i64; NUM_RESOURCES];
    for (slot, v) in price.iter_mut().zip(&spec.price) {
        *slot = (*v).max(0);
    }
    // Оружие с максимальной дальностью среди поддерживаемых; при равенстве —
    // младший слот (порядок weapons в спеке — по index).
    //
    // НОМЕР СЛОТА — это `args[0]`, а НЕ позиция в списке: первый аргумент
    // `SetObjBaseWeapon` — `weapInd` (unit.script:520, вызовы :774, :1005,
    // :1700 и т.д.), и именно под этим номером лежат прямые присваивания
    // `objprop.weapon[N].*` в `extra`. У мушкетёра стволов в спеке ОДИН, а
    // номер у него 1 (unit.script:773-774): по позиции ключи
    // `weapon[1].cost[…]` и `weapon[1].weaponsid` не находились вовсе, и
    // мушкетёр стрелял бесплатно (найдено кругом 2 пакета Я3 при переносе
    // замера судьи «мушкетёр тратит железо»).
    let slot_of = |i: usize, w: &WeaponSpec| -> usize {
        w.args.first().copied().unwrap_or(i as i64).max(0) as usize
    };
    let chosen = spec
        .weapons
        .iter()
        .enumerate()
        .filter_map(|(i, w)| convert_weapon(w, search_px, false, &anim).map(|c| (slot_of(i, w), c)))
        .reduce(|best, w| {
            if w.1.range_max > best.1.range_max {
                w
            } else {
                best
            }
        });
    // ВСЕ включённые стволы по возрастанию номера слота (`spec.weapons` —
    // значения BTreeMap по индексу, порядок гарантирован). Дырок в списке
    // нет: выключенный слот в оригинале пропускается проверкой `enabled`
    // (unit.script:7864, 7890), а у нас его просто нет в списке — на выбор
    // ствола это не влияет, потому что оба прохода идут по порядку.
    let mut search_min = None;
    let mut previous_min = Fx::MAX;
    let weapons: Vec<WeaponClass> = spec
        .weapons
        .iter()
        .enumerate()
        .filter_map(|(i, w)| {
            let ix = slot_of(i, w);
            let mut wc = convert_weapon(w, search_px, true, &anim)?;
            // SetObjBaseWeapon пересчитывает минимум только по запросу,
            // до обнуления текущего слота (unit.script:272–285,541–545).
            if w.flag {
                search_min = Some(previous_min.min(px_to_tiles(w.args[3].max(0))));
            }
            previous_min = previous_min.min(wc.range_min);
            wc.idle_bonus = px_to_tiles(
                spec.extra
                    .get(&format!("weapon[{ix}].addradius_px"))
                    .copied()
                    .unwrap_or(0),
            );
            // `objprop.weapon[i].attmask` — накопленная маска материалов
            // (unit.script:944-945 и др.); экстрактор кладёт её числом с
            // 2026-08-12 (см. `docs/design/m5-perception-weapons.md` §2).
            wc.attmask = spec
                .extra
                .get(&format!("weapon[{ix}].attmask"))
                .copied()
                .unwrap_or(0)
                .clamp(0, i64::from(u32::MAX)) as u32;
            for (k, cost) in wc.shot_cost.iter_mut().enumerate() {
                *cost = spec
                    .extra
                    .get(&format!("weapon[{ix}].cost[{}]", k + 1))
                    .copied()
                    .unwrap_or(0)
                    .max(0);
            }
            attach_projectile(&mut wc, ix, &spec.extra, &spec.extra_named);
            Some(wc)
        })
        .collect();
    // Расход на выстрел — у ВЫБРАННОГО ствола: `objprop.weapon[i].cost[res]`
    // (unit.script:1705-1706 и т.д.), индекс ресурса в `extra` — номер СКРИПТОВ
    // (food = 1 … coal = 6), у нас food = 0.
    let mut shot_cost = [0i64; NUM_RESOURCES];
    if let Some((i, _)) = chosen.as_ref() {
        for (k, slot) in shot_cost.iter_mut().enumerate() {
            *slot = spec
                .extra
                .get(&format!("weapon[{i}].cost[{}]", k + 1))
                .copied()
                .unwrap_or(0)
                .max(0);
        }
    }
    let weapon = chosen.map(|(i, mut wc)| {
        wc.idle_bonus = px_to_tiles(
            spec.extra
                .get(&format!("weapon[{i}].addradius_px"))
                .copied()
                .unwrap_or(0),
        );
        attach_projectile(&mut wc, i, &spec.extra, &spec.extra_named);
        wc
    });
    UnitClass {
        sid: spec.sid.clone(),
        maxhp: spec.maxhp.clamp(0, i32::MAX as i64) as i32,
        speed: speed(spec),
        // Радиус тела корабля берётся ОТТУДА ЖЕ, ОТКУДА У ПЕХОТЫ, — из
        // `objprop.radius` (`radius_px` спека). Присвоение есть у всех девяти водных
        // sid: `unit.script:1858` (fishboat 40 px), `:1876` (yacht 35), `:1907`
        // (yachttur 50), `:1925` (galley 80), `:1962` (frigate 90), `:1992` (xebec
        // 80), `:2002` (battleship 90), `:2016` (chaika 45), `:2036` (ferry 70) —
        // константы `gc_obj_radius_ship_*` (`dmscript.global:668-676`).
        //
        // **Второе число оригинала не взято сознательно.** У водных объектов есть и
        // РАДИУС ИНЕРЦИИ СТОЛКНОВЕНИЙ: `SetCustomCollisionInertia(myHnd,
        // IntersectRadiusFactor, MassFactor, …)` (`units/unit.inc/initial.inc:
        // 242-248`) кладёт `gc_collision_radius_default(0.16) *
        // IntersectRadiusFactor` в `CIIntersectRadius` (`:28`,
        // `dmscript.global:972`). Это ДРУГАЯ величина: у фрегата 9·0.16 = 1.44
        // против `objprop.radius` = 1.6875, у парома 11·0.16 = 1.76 против 1.3125, у
        // рыбацкой лодки 3·0.16 = 0.48 против 0.75. Какую из двух читает движок в
        // роли «расталкивание и контакт», из скриптов не выводится, а
        // [`crate::UnitClass::radius`] у СУХОПУТНЫХ — это `objprop.radius`; значит
        // «как у суши» здесь и есть «как оригинал», а выбор `CIIntersectRadius` был
        // бы молчаливой развилкой. Блок инерции столкновений (радиус, `MassFactor`
        // 32/16/12/8/1, `DeltaStep`, `CIRotationSpeed`) переносится ЦЕЛИКОМ в
        // кирпич N-K81b вместе с морским боем — см. `docs/design/nk81-naval.md` §5а.
        radius: px_to_tiles(radius_px),
        protection,
        price,
        weapon,
        weapons,
        search_min,
        build_ticks: hire_ticks(spec.extra.get("buildtime").copied().unwrap_or(0)),
        cost_percent: cost_percent(spec),
        // unit.script:1865–1866, значения уже вычислены экстрактором.
        fishing: crate::class::FishingStats {
            capacity: spec.extra.get("fishingmax").copied().unwrap_or(0),
            rate: spec.extra.get("fishingspeed").copied().unwrap_or(0),
        },
        mercenary: spec.extra.get("bmercenary").is_some_and(|v| *v != 0),
        usage: spec.extra.get("usage").copied().unwrap_or(0),
        // `objprop.aiforce` — вес юнита для ИИ; экстрактор кладёт явный ноль по
        // умолчанию (`extract.rs::to_spec`), поэтому ключ есть всегда.
        aiforce: spec.extra.get("aiforce").copied().unwrap_or(0),
        // Лимит по количеству приходит не из спека юнита, а из секции UNIT LOCK
        // нации (country.script:3118-3129) — его ставит [`attach_production`].
        unit_lock: 0,
        // `objprop.artind` — прямое присваивание в мастер-`case`
        // (unit.script:1730, 1762, 1792, 1820, 1852), экстрактор кладёт его в
        // `extra`. Нет ключа — не артиллерия (`gc_obj_artind_none`,
        // dmscript.global:449).
        artind: spec
            .extra
            .get("artind")
            .copied()
            .unwrap_or(i64::from(crate::access::ARTIND_NONE))
            .clamp(-1, (crate::access::NUM_ARTILLERY_TYPES - 1) as i64) as i8,
        // Шаг поворота за тик (см. [`turn_step`]).
        turn_step: turn_step(spec),
        move_turn_step: move_turn_step(spec),
        // `MoveStepInterval` объекта — из данных анимации; ключа нет —
        // умолчание `refunit.prop:177` (25 мс).
        move_step_interval_ms: spec
            .extra
            .get("acl.movestepinterval")
            .copied()
            .filter(|v| *v > 0)
            .unwrap_or(DEFAULT_MOVE_INTERVAL_MS)
            .clamp(1, i64::from(u16::MAX)) as u16,
        // `objprop.bcapture` — объект ЗАХВАТЫВАЕТСЯ врагом вместо смерти
        // (unit.script:1721, 1753, 1785, 1812, 1843 у орудий; :1199 у крестьян,
        // с отменой у ukr/sco — :1214, :1219). Из него же выводятся
        // `bprotector` и `bcancapture` (unit.script:2094-2098).
        bcapture: spec.extra.get("bcapture").is_some_and(|v| *v != 0),
        // `objprop.bartprepare` — приказ «Обстрел местности» (player.script:2456),
        // НЕ развёртывание (docs/spec/artillery-capture.md §3.4).
        bartprepare: spec.extra.get("bartprepare").is_some_and(|v| *v != 0),
        shot_cost,
        // `objprop.bturnoff` — золотой гейт выстрела (unit.script:8185).
        // Прямое присваивание в мастер-`case`, экстрактор кладёт его в `extra`;
        // в шиппящейся игре у 22 sid, из них до `World::classes` доезжают
        // офицеры, барабанщики/волынщик и пять орудий (корабли фильтр не
        // проходят).
        bturnoff: spec.extra.get("bturnoff").is_some_and(|v| *v != 0),
        // `objbase.shield` — у пехоты нулевой, растёт апгрейдами академии.
        shield: spec
            .extra
            .get("shield")
            .copied()
            .unwrap_or(0)
            .clamp(0, i64::from(i32::MAX)) as i32,
        // Первый аргумент `SetObjBaseMaterialCanKill` — материал самого
        // объекта (unit.script:552); у наземных боевых это `body`.
        material: spec
            .material_can_kill
            .first()
            .copied()
            .unwrap_or(i64::from(crate::class::MATERIAL_BODY))
            .clamp(0, (crate::class::NUM_MATERIALS - 1) as i64) as u8,
        kmask: crate::class::kmask_from_can_kill(&spec.material_can_kill),
        // `objprop.score` — четвёртый аргумент
        // `SetObjBaseSearchBuildVisionScore` (unit.script:571-581); экстрактор
        // кладёт его в `extra`. Не задан — ноль (объект очков не приносит).
        score: spec.extra.get("score").copied().unwrap_or(0).max(0),
        // `objprop.vision` — пятый аргумент того же вызова (unit.script:577).
        // Не задан — ноль: `gObjProp` обнуляется перед `_unit_InitBase`
        // (player.script:160, 194), то есть обзор 20 тайлов.
        vision: spec.extra.get("vision").copied().unwrap_or(0).clamp(0, 8) as u8,
        // `objprop.consume[res]` — содержание. Ключи `extra` — в нумерации
        // СКРИПТА (`consume[1]` еда … `consume[6]` уголь), у нас food = 0,
        // поэтому смещение на единицу (та же ловушка, что у `shot_cost`).
        consume: consume_from(&spec.extra),
        // `objprop.bnohungry` — прямое присваивание в мастер-`case` у наёмников,
        // артиллерии и кораблей; экстрактор кладёт в `extra`. У зданий он всегда
        // True (unit.script:471), но это отдельный путь ([`convert_building`]).
        nohungry: spec.extra.get("bnohungry").is_some_and(|v| *v != 0),
        // `objprop.bpriest := True` (unit.script:1158) — прямое присваивание в
        // мастер-`case`, экстрактор кладёт его в `extra`. Ровно четыре sid:
        // priest, pope, mullah, padre.
        bpriest: spec.extra.get("bpriest").is_some_and(|v| *v != 0),
        // Интервал стейт-машины (`.prop`, не скрипт) выводится из класса:
        // крестьянин 135, артиллерия и корабли 60, прочие 100 (спека §7.4).
        sm_interval_ms: sm_interval(spec),
        // `objprop.media` (`unit.script:1860`) — среда объекта. Ключа нет —
        // суша: `gObjProp` обнуляется перед `_unit_InitBase`
        // (player.script:160, 194). Кирпич N-K68.
        // Неизвестное значение — СУША, а не «полёт»: `clamp` вверх объявил бы
        // летающим любой мусор, а неизвестность — не повод отрывать объект от
        // земли. В шиппящихся данных встречается только `water`
        // (`objprop.media := gc_obj_media_water` — пять присваиваний на все
        // скрипты, девять sid), `gc_obj_media_fly` не присваивается нигде.
        media: match spec.extra.get("media").copied() {
            Some(v) if v == i64::from(crate::class::MEDIA_WATER) => crate::class::MEDIA_WATER,
            Some(v) if v == i64::from(crate::class::MEDIA_FLY) => crate::class::MEDIA_FLY,
            _ => crate::class::MEDIA_LAND,
        },
        // `objprop.bshowdelay` — индикатор перезарядки над объектом.
        // Кирпич N-K72.
        show_delay: spec.extra.get("bshowdelay").is_some_and(|v| *v != 0),
        // ---- море, второй слой (кирпич N-K81b) ----------------------------
        // `objprop.transport := 80+40` — единственное присваивание в скрипте,
        // паром (unit.script:2043); экстрактор сворачивает сумму в 120.
        transport: spec
            .extra
            .get("transport")
            .copied()
            .unwrap_or(0)
            .clamp(0, i64::from(u32::MAX)) as u32,
        // `objprop.exitMaxDelay := 0.375` (unit.script:2048) — дробь, лежит в
        // `extra_named`; та же конверсия, что у шахты ([`exit_delay_ticks_of`]).
        exit_delay_ticks: exit_delay_ticks_of(&spec.extra, &spec.extra_named),
        // `objprop.bshotdirection` и четыре сектора (unit.script:1898-1902,
        // :1953-1957, :1983-1987, :2026-2029) — прямые булевы присваивания,
        // экстрактор кладёт их в `extra` как 0/1.
        shot_direction: flag(&spec.extra, "bshotdirection"),
        shot_sectors: (if flag(&spec.extra, "bshotforward") {
            SHOT_FORWARD
        } else {
            0
        }) | (if flag(&spec.extra, "bshotleftflank") {
            SHOT_LEFT
        } else {
            0
        }) | (if flag(&spec.extra, "bshotrightflank") {
            SHOT_RIGHT
        } else {
            0
        }) | (if flag(&spec.extra, "bshotback") {
            SHOT_BACK
        } else {
            0
        }),
        // `objprop.explradius := _misc_PixelsToTiles(N)` — экстрактор оставляет
        // пиксели под ключом `explradius_px`.
        explradius: px_to_tiles(spec.extra.get("explradius_px").copied().unwrap_or(0).max(0)),
        // `objprop.explmedia := gc_obj_explmedia_*` — среда взрыва объекта
        // (`unit.script:1728` артиллерия, `:1870` корабли). В
        // `extracted/units.ron` она лежит числом; чужие значения (в поставке
        // их нет) режутся диапазоном `0..gc_obj_explmedia_count-1`.
        explmedia: spec
            .extra
            .get("explmedia")
            .copied()
            .unwrap_or(0)
            .clamp(0, i64::from(crate::class::EXPLMEDIA_COUNT) - 1) as u8,
        // `ExitPoints` объекта в сотых (`objcustom.cfg`) → тайлы.
        exit_points: spec
            .exit_points
            .iter()
            .map(|[x, z]| V2::new(hundredths(*x), hundredths(*z)))
            .collect(),
        custom_aabb: spec.custom_aabb.map(|b| b.map(hundredths)),
    }
}

/// `objprop.consume[res]` из `extra` — ключи в нумерации СКРИПТА (food = 1),
/// у нас food = 0.
fn consume_from(extra: &std::collections::BTreeMap<String, i64>) -> [i64; NUM_RESOURCES] {
    let mut out = [0i64; NUM_RESOURCES];
    for (k, slot) in out.iter_mut().enumerate() {
        *slot = extra
            .get(&format!("consume[{}]", k + 1))
            .copied()
            .unwrap_or(0)
            .max(0);
    }
    out
}

/// `StateMachineInterval` в мс: 135 у крестьянина (peaaus.prop:19), 60 у
/// артиллерии и кораблей (cannon.prop:19), 100 у прочих (refunit.prop:169).
/// В данных ядра его нет — это `.prop`, а не скрипт, поэтому выводим из класса.
fn sm_interval(spec: &UnitSpec) -> u16 {
    if spec.extra.get("usage").copied() == Some(USAGE_PEASANT) {
        return 135;
    }
    let artillery = spec.extra.get("bartillery").is_some_and(|v| *v != 0);
    // Признак «60 мс» — `media = gc_obj_media_water` ∨ `bartillery`, и это
    // ТОЧНОЕ объединение: 60 стои́т ровно в 14 `.prop` (`battleship`, `cannon`,
    // `chaika`, `ferry`, `fishboat`, `framegun`, `frigate`, `galley`,
    // `howitzer`, `mortar`, `multicannon`, `xebec`, `yacht`, `yachttur`), а в
    // скриптах ровно 9 sid получают `objprop.media := gc_obj_media_water`
    // (`unit.script:1860`, `:1878`, `:1927`, `:1964`, `:2038`) и ровно 5 —
    // `objprop.bartillery := True` (`:1725`, `:1757`, `:1788`, `:1815`,
    // `:1847`).
    //
    // ВЫВЕСТИ ИЗ МАТЕРИАЛА ОРУЖИЯ НЕЛЬЗЯ (кирпич N-K63): до правки признаком
    // был `material_can_kill[0] = gc_obj_material_ship`, но у `fishboat`
    // (`unit.script:1863`) и `ferry` (`:2041`) первый материал — `wood`, и им
    // доставалось 100 мс вместо 60.
    let water = spec.extra.get("media").copied() == Some(i64::from(crate::class::MEDIA_WATER));
    if artillery || water {
        60
    } else {
        100
    }
}

/// Время найма юнита: `buildtime` — КАДРЫ оригинала
/// (`SetObjBaseSearchBuildVisionScore`, unit.script:571-581), секунды =
/// кадры × `gc_frames_to_time` (0.03125, dmscript.global:174) ⇒ тики =
/// кадры × 20/32. Множитель `gc_buildtime_modifier = 10` — только у ЗДАНИЙ
/// (`_misc_BuildtimeToTime`, misc.script:478-482).
fn hire_ticks(frames: i64) -> u32 {
    if frames <= 0 {
        return 0;
    }
    u32::from(frames_to_ticks(frames))
}

/// `objprop.costpercent` в сотых процента. Целое значение экстрактор кладёт в
/// `extra` (fishboat 105, unit.script:1867), дробное (`archerdip` 100.5,
/// unit.script:1051) — в `extra_named` строкой. Не задано = 100 %
/// (classes.script:3661); 0 движок тоже трактует как «без удорожания»
/// (unit.script:5656).
fn cost_percent(spec: &UnitSpec) -> u32 {
    if let Some(v) = spec.extra.get("costpercent") {
        let hundredths = v.saturating_mul(100).clamp(0, u32::MAX as i64) as u32;
        return if hundredths == 0 {
            crate::production::COST_PERCENT_BASE
        } else {
            hundredths
        };
    }
    if let Some((num, den)) = spec
        .extra_named
        .get("costpercent")
        .and_then(|s| parse_decimal(s))
    {
        // num/den процента → сотые процента.
        let hundredths = num.saturating_mul(100) / den;
        return hundredths.clamp(0, u32::MAX as i64) as u32;
    }
    crate::production::COST_PERCENT_BASE
}

/// Все наземные боевые классы из спеков, отсортированы по sid
/// (BTreeMap SpecDb — детерминированный порядок, индексы стабильны).
pub fn build(db: &SpecDb) -> Vec<UnitClass> {
    db.units
        .values()
        .filter(|s| is_core_class(s))
        .map(convert)
        .collect()
}

/// Индекс класса по sid в векторе, построенном [`build`] (классы
/// отсортированы по sid — бинарный поиск).
pub fn class_index(classes: &[UnitClass], sid: &str) -> Option<u16> {
    classes
        .binary_search_by(|c| c.sid.as_str().cmp(sid))
        .ok()
        .map(|i| i as u16)
}

/// Тиков на полную стройку: `buildtime * gc_frames_to_time *
/// gc_buildtime_modifier` секунд (`_misc_BuildtimeToTime`, misc.script:478-482
/// — 0.03125 × 10 = 0.3125 с на единицу) × TICK_RATE тиков в секунду.
/// Целочисленно: `buildtime * 10 * TICK_RATE / 32`.
fn build_ticks(buildtime: i64) -> u32 {
    if buildtime <= 0 {
        return 0;
    }
    let ticks = buildtime * 10 * i64::from(crate::TICK_RATE) / 32;
    ticks.clamp(0, u32::MAX as i64) as u32
}

/// `objprop.costpercent` здания в сотых процента. У зданий он целый
/// (unit.script:484-490); `0` движок трактует как 100, `-1` = «ветка его не
/// задала» — тоже 100 (`SetObjBuildingProperties`, unit.script:483-487).
fn building_cost_percent(spec: &BuildingSpec) -> u32 {
    if spec.costpercent <= 0 {
        return crate::production::COST_PERCENT_BASE;
    }
    spec.costpercent
        .saturating_mul(100)
        .clamp(0, u32::MAX as i64) as u32
}

/// Спек здания → класс ядра.
fn convert_building(spec: &BuildingSpec) -> BuildingClass {
    let mut price = [0i64; NUM_RESOURCES];
    for (slot, v) in price.iter_mut().zip(&spec.price) {
        *slot = (*v).max(0);
    }
    let mut protection = [0i32; NUM_KINDS];
    for (slot, v) in protection.iter_mut().zip(&spec.protection) {
        *slot = (*v).clamp(0, i32::MAX as i64) as i32;
    }
    // `objprop.resourcebase[gc_resource_type_*] := True` — экстрактор кладёт
    // это как extra["resourcebase[N]"], где N — индекс скриптов (food=1..coal=6).
    let mut resource_base = [false; NUM_RESOURCES];
    for (k, slot) in resource_base.iter_mut().enumerate() {
        *slot = spec
            .extra
            .get(&format!("resourcebase[{}]", k + 1))
            .is_some_and(|v| *v != 0);
    }
    let footprint = Footprint::from_mask(&spec.mask);
    // Точки строителя: ручные из `objcustom.cfg` подавляют обход контура
    // (`builderCount <> 0`, player.script:1143-1144); их не трогает и сдвиг
    // `gc_BuilderShift` — он живёт внутри `_unit_CalcBuilderPoints`.
    let builder_points: Vec<crate::fx::V2> = if spec.builder_points.is_empty() {
        if spec.mask.is_empty() {
            // unit.script:9028-9055: отсутствие Mask даёт круг из 20 точек.
            // Коллизионный fallback Footprint::single не является маской класса.
            building::calc_builder_points(&Footprint {
                w: 0,
                h: 0,
                cells: Vec::new(),
            })
        } else {
            building::calc_builder_points(&footprint)
        }
    } else {
        spec.builder_points
            .iter()
            .take(building::MAX_BUILDER_COUNT)
            .map(|[x, z]| crate::fx::V2::new(ratio(*x, 1000), ratio(*z, 1000)))
            .collect()
    };
    BuildingClass {
        sid: spec.sid.clone(),
        // Общий он или национальный вариант — решает [`build_buildings`],
        // сравнивая наборы чисел всех наций-владельцев sid.
        cid: None,
        maxhp: spec.maxhp.clamp(1, i32::MAX as i64) as i32,
        price,
        protection,
        footprint,
        build_ticks: build_ticks(spec.buildtime),
        // `objprop.bwall := True` — прямое присваивание, экстрактор кладёт его
        // в `extra` (unit.script:2300, 2322). Из usage стену вывести НЕЛЬЗЯ:
        // у `eurswa` в спеке `usage = 0`, а 12 лежит там же в `extra`.
        bwall: spec.extra.get("bwall").is_some_and(|v| *v != 0),
        // `objprop.bmarket := True` — прямое присваивание, единственное во
        // всей `data` (unit.script:2193).
        bmarket: spec.extra.get("bmarket").is_some_and(|v| *v != 0),
        // Сырой аргумент: из него считаются delta и deltahp удара молотком.
        buildtime: spec.buildtime.clamp(0, u32::MAX as i64) as u32,
        cost_percent: building_cost_percent(spec),
        builder_points,
        wall_builder_points: Default::default(),
        gate_footprints: Default::default(),
        // `objprop.usage` — ОДНО поле: его задаёт `SetObjBuildingBaseSettings`
        // (unit.script:461), а стены и ворота дальше переписывают прямым
        // присваиванием (`objprop.usage := gc_obj_usage_hardwall`,
        // unit.script:2264-2265, 2298-2301). Прямое присваивание экстрактор
        // кладёт в `extra`, поэтому у `eurswa` в спеке `usage = 0`, а 12 — там.
        // Победить обязано ПОСЛЕДНЕЕ присваивание, иначе стена не опознаётся
        // ни цепной смертью (`is_wall_usage`), ни блоком постановки.
        usage: spec.extra.get("usage").copied().unwrap_or(spec.usage),
        resource_base,
        // Шахта в оригинале зовёт валидацию с colRad = 0 — она встаёт
        // вплотную к месторождению (gui/menu.inc/onmousedown.inc:240).
        clearance: if spec.usage == USAGE_MINE {
            0
        } else {
            CLEARANCE_DEFAULT
        },
        // Таблица найма живёт не в спеке здания, а в скриптах нации
        // (`fixedproduce`, country.script:2911-3116) — см.
        // docs/design/m4-production.md; её подставляет [`attach_production`].
        produces: Vec::new(),
        port_rosters: Default::default(),
        // Точка выхода: сотые мировой единицы из `ExitPoints`
        // (`data/game/var/objcustom.cfg`, doprogressorders.inc:256-258).
        // Секции нет — нули, то есть центр здания (ветка `exitCount = 0`).
        exit_point: spec
            .exit_point
            .map(|[x, z]| crate::fx::V2::new(ratio(x, 100), ratio(z, 100)))
            .unwrap_or(crate::fx::V2::ZERO),
        // Предпоследняя точка — только для угла выхода (`eCount > 1`,
        // unit.script:4446-4451); одна точка ⇒ None ⇒ доворот не заказан.
        exit_point_prev: spec
            .exit_point_prev
            .map(|[x, z]| crate::fx::V2::new(ratio(x, 100), ratio(z, 100))),
        // Весь коридор выхода — им ведёт [`crate::birth`].
        exit_points: spec
            .exit_points
            .iter()
            .map(|&[x, z]| crate::fx::V2::new(ratio(x, 100), ratio(z, 100)))
            .collect(),
        // Точка сдачи ресурса: сотые мировой единицы из `ResourcePoint`
        // (`objcustom.cfg`, unit.script:9591/9626/9702). Секции нет — НУЛИ,
        // а не «нет данных»: глобал `gCustomObjPoints` инициализирован нулями,
        // и движок честно ведёт крестьянина в центр здания
        // (country.script:4166-4170). Класс из спека всегда `Some` — `None`
        // остаётся только у рукодельных классов тестов.
        resource_point: Some(
            spec.resource_point
                .map(|[x, z]| crate::fx::V2::new(ratio(x, 100), ratio(z, 100)))
                .unwrap_or(crate::fx::V2::ZERO),
        ),
        // Лимит по количеству и требования живут в скриптах нации
        // (country.script:2926-2950, 3118-3129) — их ставит [`attach_production`].
        unit_lock: 0,
        requirements: Vec::new(),
        artdepo: artdepo(spec),
        // `objprop.peasantabsorber := 5` — прямое присваивание в ветке шахты
        // (unit.script:2315), экстрактор кладёт его в `extra`.
        peasant_absorber: spec
            .extra
            .get("peasantabsorber")
            .copied()
            .unwrap_or(0)
            .clamp(0, i64::from(u32::MAX)) as u32,
        // `objprop.produce[res] := 13` (unit.script:2319-2321); индекс в
        // `extra` — номер ресурса СКРИПТОВ (food=1..coal=6).
        produce: std::array::from_fn(|k| {
            spec.extra
                .get(&format!("produce[{}]", k + 1))
                .copied()
                .unwrap_or(0)
                .max(0)
        }),
        // `objprop.exitMaxDelay := 0.5` (unit.script:2317) — СЕКУНДЫ, дробные,
        // поэтому экстрактор кладёт их строкой в `extra_named`.
        exit_delay_ticks: exit_delay_ticks(spec),
        // `objprop.farm` — прямое присваивание в мастер-`case`
        // (unit.script:2375-2498), в том числе внутри nation-веток; экстрактор
        // кладёт его в `extra`. Нет ключа — здание жилья не даёт.
        farm: spec
            .extra
            .get("farm")
            .copied()
            .unwrap_or(0)
            .clamp(0, i64::from(u32::MAX)) as u32,
        // ---- Бой (пакет Я2) ------------------------------------------
        // `objbase.shield` — единственная броня здания (unit.script:2245, 2299).
        shield: spec
            .extra
            .get("shield")
            .copied()
            .unwrap_or(0)
            .clamp(0, i64::from(i32::MAX)) as i32,
        // `objprop.material`: по умолчанию `gc_obj_material_building = 2`
        // (SetObjBuildingBaseSettings, unit.script:463); деревянная стена
        // переопределяет его на `woodwall` прямым присваиванием (:2293).
        material: spec
            .extra
            .get("material")
            .copied()
            .unwrap_or(i64::from(crate::class::MATERIAL_BUILDING))
            .clamp(0, (crate::class::NUM_MATERIALS - 1) as i64) as u8,
        kmask: crate::class::kmask_from_can_kill(&spec.material_can_kill),
        // `objprop.bslowdeath := True` по умолчанию (unit.script:467);
        // стены, шахты и generic-`mis*` выключают его прямым присваиванием,
        // экстрактор кладёт ноль в `extra`.
        bslowdeath: spec.extra.get("bslowdeath").copied().unwrap_or(1) != 0,
        // `objprop.bgate := True` (unit.script:2281).
        bgate: spec.extra.get("bgate").is_some_and(|v| *v != 0),
        // `objprop.bartprepare := True` — башня (unit.script:2240) и
        // португальский порт (:2171); приказ «обстрел местности» зданию
        // (кирпич N-K84).
        bartprepare: spec.extra.get("bartprepare").is_some_and(|v| *v != 0),
        // Вариации ворот приходят из имён `.prop` (`eursga_14`), а справочник
        // ключуется голым sid — см. `BuildingClass::gate_variation`.
        gate_variation: 0,
        weapon: building_weapon(spec),
        // `objprop.searchradius := _misc_PixelsToTiles(1400)` (unit.script:2234);
        // экстрактор кладёт пиксели.
        search_radius: px_to_tiles(
            spec.extra
                .get("searchradius_px")
                .copied()
                .unwrap_or(0)
                .max(0),
        ),
        // `bcapture` здания экстрактор кладёт отдельным полем спека: это
        // именованный аргумент `SetObjBuilding*` (unit.script:461, 503), а не
        // присваивание в `extra`.
        bcapture: spec.capture,
        // `score` — тоже именованный аргумент `SetObjBuildingBaseSettings`
        // (unit.script:461-476), отдельное поле спека.
        score: spec.score.max(0),
        // `objprop.consume[res]` — содержание достроенного здания (башня 500
        // золота, порт 250, стены камень/дерево); ключи `extra` — в нумерации
        // скрипта. Оттоком занимается [`crate::upkeep`].
        consume: consume_from(&spec.extra),
        // `directionupproperty.DefaultRollAngle` из `.prop` — экстрактор кладёт
        // его отдельным полем спека (не свойство ветки скрипта, а файл объекта).
        roll_deg: spec
            .roll_deg
            .clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
        // `collisionmeshproperty` из `.prop` — экстрактор кладёт короб целиком
        // (`[minx, maxx, miny, maxy, minz, maxz]`, сотые). Секции
        // нет — куб шаблона `refbuilding.prop:87`, `:92`.
        aabb_y: spec.aabb.map_or_else(building::default_aabb_y, |b| {
            [hundredths(b[2]), hundredths(b[3])]
        }),
        // weapon.script:690–701. У куба шаблона центр XZ нулевой.
        aabb_center: spec.aabb.map_or(V2::ZERO, |b| {
            V2::new(ratio(b[0] + b[1], 200), ratio(b[4] + b[5], 200))
        }),
    }
}

/// Оружие здания: тот же `SetObjBaseWeapon`, что у юнита, плюс `weaponsid` и
/// `dispertion` из прямых присваиваний (`unit.script:2227-2232`).
fn building_weapon(spec: &BuildingSpec) -> Option<WeaponClass> {
    let search_px = spec.extra.get("searchradius_px").copied().unwrap_or(0);
    let (i, w) = spec
        .weapons
        .iter()
        .enumerate()
        .find(|(_, w)| weapon_kind(&w.kind).is_some())?;
    // У зданий цикла атаки нет: ни у одного ствола здания `pause` не равен
    // нулю (проверено по `extracted/buildings.ron`), поэтому темп всегда
    // приходит числом из скрипта.
    let mut wc = convert_weapon(w, search_px, false, &AttackAnim::NONE)?;
    attach_projectile(&mut wc, i, &spec.extra, &spec.extra_named);
    for (k, cost) in wc.shot_cost.iter_mut().enumerate() {
        *cost = spec
            .extra
            .get(&format!("weapon[{i}].cost[{}]", k + 1))
            .copied()
            .unwrap_or(0)
            .max(0);
    }
    Some(wc)
}

/// Проставить слоту тип снаряда и разброс. `weaponsid` экстрактор кладёт в
/// `extra_named["weapon[i].weaponsid"]`, `dispertion` — в
/// `extra["weapon[i].dispertion_px"]` (пиксели).
///
/// **Разброс хранится в тайлах**, как `objbase.weapon[i].dispertion` у
/// оригинала (`_misc_PixelsToTiles` при присваивании) — формула
/// `_weapon_CalcShotDispertion` домножает его обратно.
fn attach_projectile(
    wc: &mut WeaponClass,
    index: usize,
    extra: &std::collections::BTreeMap<String, i64>,
    extra_named: &std::collections::BTreeMap<String, String>,
) {
    let catalog = crate::weapon::catalog();
    if let Some(sid) = extra_named.get(&format!("weapon[{index}].weaponsid")) {
        wc.weapon_type = crate::weapon::id_by_sid(&catalog, sid);
    }
    if let Some(px) = extra.get(&format!("weapon[{index}].dispertion_px")) {
        wc.dispersion = px_to_tiles((*px).max(0));
    }
}

/// `objprop.exitMaxDelay` в тиках: секунды × TICK_RATE, округление вверх —
/// пауза не должна оказаться короче исходной. Значение целое (0) лежит в
/// `extra`, дробное (0.5 у шахты, unit.script:2317) — в `extra_named`.
fn exit_delay_ticks(spec: &BuildingSpec) -> u16 {
    exit_delay_ticks_of(&spec.extra, &spec.extra_named)
}

/// То же для любой пары карт спека: у парома `exitMaxDelay = 0.375`
/// (unit.script:2048) — 7.5 тика, вверх до 8 (кирпич N-K81b).
fn exit_delay_ticks_of(
    extra: &std::collections::BTreeMap<String, i64>,
    extra_named: &std::collections::BTreeMap<String, String>,
) -> u16 {
    let rate = i64::from(crate::TICK_RATE);
    if let Some(v) = extra.get("exitmaxdelay") {
        return ((*v).max(0) * rate).clamp(0, i64::from(u16::MAX)) as u16;
    }
    match extra_named
        .get("exitmaxdelay")
        .and_then(|s| parse_decimal(s))
    {
        Some((num, den)) => ((num * rate + den - 1) / den).clamp(0, i64::from(u16::MAX)) as u16,
        None => 0,
    }
}

/// Булев флаг спека (`objprop.bXXX := True` экстрактор кладёт как 1).
fn flag(extra: &std::collections::BTreeMap<String, i64>, key: &str) -> bool {
    extra.get(key).is_some_and(|v| *v != 0)
}

/// Сотые мировой единицы (`objcustom.cfg` через экстрактор) → тайлы.
fn hundredths(v: i64) -> Fx {
    Fx::from_num(v) / 100
}

/// `objprop.artdepo[0..3]` здания — сколько слотов лимита артиллерии оно даёт.
/// Значения ставятся прямым присваиванием у артдепо (`csid+'art'`,
/// unit.script:2441-2444: 5/5/10/3) под флагом `objprop.bartdepo := True`
/// (unit.script:2445). Флаг — не украшение: `artlimit` складывается только
/// `if (objprop.bartdepo)` (unit.script:3826-3830), поэтому без него массив
/// игнорируется.
fn artdepo(spec: &BuildingSpec) -> [u32; crate::access::NUM_ARTILLERY_TYPES] {
    let mut out = [0u32; crate::access::NUM_ARTILLERY_TYPES];
    if !spec.extra.get("bartdepo").is_some_and(|v| *v != 0) {
        return out;
    }
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = spec
            .extra
            .get(&format!("artdepo[{i}]"))
            .copied()
            .unwrap_or(0)
            .clamp(0, i64::from(u32::MAX)) as u32;
    }
    out
}

/// Все здания из спеков, отсортированы по (`sid`, `cid`); общий вариант sid
/// идёт первым (`cid = None`), за ним — национальные расхождения.
///
/// Справочник ключуется парой (нация, sid) — оригинал описывает объект по разу
/// на каждую нацию и внутри веток смотрит на флаги `_country_IDToBoolean`
/// (unit.script:2100-2101). Но расхождений в шиппящейся игре единицы, поэтому
/// в таблицу ядра едет ОДИН класс на общий набор чисел плюс по классу на
/// каждое отличие — см. [`BuildingClass::cid`].
///
/// Правило выбора общего набора: тот, который дают БОЛЬШЕ ВСЕГО наций;
/// при равенстве — набор нации с меньшим `cid` (детерминизм).
pub fn build_buildings(db: &BuildingDb) -> Vec<BuildingClass> {
    let wall_points: std::collections::BTreeMap<_, Vec<_>> = db
        .wall_builder_points
        .iter()
        .map(|(variation, points)| {
            (
                *variation,
                points
                    .iter()
                    .map(|[x, z]| V2::new(ratio(*x, 1000), ratio(*z, 1000)))
                    .collect(),
            )
        })
        .collect();
    // sid -> [(cid, класс)] в порядке возрастания cid (BTreeMap справочника).
    let mut by_sid: Vec<(&str, Vec<(u8, BuildingClass)>)> = Vec::new();
    for ((cid, sid), spec) in &db.buildings {
        let mut class = convert_building(spec);
        if class.bwall || class.bgate {
            class.wall_builder_points.clone_from(&wall_points);
        }
        if let Some(masks) = db.gate_masks.get(sid) {
            class.gate_footprints = masks
                .iter()
                .map(|(variation, mask)| (*variation, Footprint::from_mask(mask)))
                .collect();
        }
        match by_sid.last_mut() {
            Some((s, list)) if *s == sid.as_str() => list.push((*cid, class)),
            _ => by_sid.push((sid.as_str(), vec![(*cid, class)])),
        }
    }
    // BTreeMap упорядочен по (cid, sid), а не по (sid, cid), поэтому группы
    // собираются не подряд — сводим их вручную.
    by_sid.sort_by(|a, b| a.0.cmp(b.0));
    let mut merged: Vec<(&str, Vec<(u8, BuildingClass)>)> = Vec::new();
    for (sid, list) in by_sid {
        match merged.last_mut() {
            Some((s, acc)) if *s == sid => acc.extend(list),
            _ => merged.push((sid, list)),
        }
    }

    let mut out: Vec<BuildingClass> = Vec::new();
    for (_, list) in merged {
        // Самый частый набор чисел — общий; остальные едут вариантами.
        let mut best: Option<(usize, &BuildingClass)> = None;
        for (_, c) in &list {
            let n = list.iter().filter(|(_, o)| o == c).count();
            if best.is_none_or(|(bn, _)| n > bn) {
                best = Some((n, c));
            }
        }
        let Some((_, common)) = best else { continue };
        out.push(common.clone());
        for (cid, c) in &list {
            if c != common {
                out.push(BuildingClass {
                    cid: Some(*cid),
                    ..c.clone()
                });
            }
        }
    }
    // Порядок таблицы: sid, внутри sid общий (None) первым, дальше по cid.
    out.sort_by(|a, b| (a.sid.as_str(), a.cid).cmp(&(b.sid.as_str(), b.cid)));
    out
}

/// Индекс ОБЩЕГО класса здания по sid (вектор [`build_buildings`] отсортирован
/// по (`sid`, `cid`), а `None` меньше любого `Some`, поэтому общий вариант —
/// первый в своей группе).
pub fn building_index(classes: &[BuildingClass], sid: &str) -> Option<u16> {
    let i = classes.partition_point(|c| c.sid.as_str() < sid);
    classes.get(i).filter(|c| c.sid == sid).map(|_| i as u16)
}

/// Индекс класса здания ГЛАЗАМИ НАЦИИ: национальный вариант, если у нации
/// свои числа, иначе общий. Это и есть «одному sid — два набора чисел»
/// (`ukrwwa` у Украины против всех прочих, unit.script:2285-2296).
pub fn building_index_for(classes: &[BuildingClass], cid: u8, sid: &str) -> Option<u16> {
    let start = classes.partition_point(|c| c.sid.as_str() < sid);
    let group = classes[start..]
        .iter()
        .take_while(|c| c.sid == sid)
        .enumerate();
    let mut common = None;
    for (k, c) in group {
        match c.cid {
            Some(x) if x == cid => return Some((start + k) as u16),
            None => common = Some((start + k) as u16),
            _ => {}
        }
    }
    common
}

/// Дерево апгрейдов всех наций → таблица ядра (отсортирована по sid, индекс —
/// идентификатор в [`crate::Command::Upgrade`]).
///
/// Запись — на пару (`cid`, `sid`): sid апгрейда у наций ПЕРЕСЕКАЕТСЯ
/// (`eurgol.1`, `eurmil.2` объявлены в каждой нации отдельно), а числа
/// расходятся — см. док [`crate::UpgradeDef::cid`]. Дерево апгрейдов
/// адресуется нацией игрока ([`crate::PlayerState::nation`]).
pub fn build_upgrades(buildings: &[BuildingClass], units: &[UnitClass]) -> Vec<crate::UpgradeDef> {
    let mut out: Vec<crate::UpgradeDef> = Vec::new();
    for nation in data::nation::all() {
        for u in &nation.upgrades {
            let reqs: Vec<crate::access::Requirement> = nation
                .requirements(&u.id)
                .iter()
                .map(|r| resolve_req(&nation, r, buildings, units))
                .collect();
            let place = u.id.split('.').next().unwrap_or(&u.id).to_string();
            let mut price = [0i64; NUM_RESOURCES];
            // price[0] апгрейда — `gc_resource_type_none` (dmscript.global:791).
            for (slot, v) in price.iter_mut().zip(u.price[1..].iter()) {
                *slot = (*v).max(0);
            }
            out.push(crate::UpgradeDef {
                cid: nation.cid,
                sid: u.id.clone(),
                place,
                level: u.level,
                itype: u.itype,
                value: u.value,
                enabled: u.enabled,
                time_frames: u.time_frames,
                x: u.x,
                y: u.y,
                price,
                individual: u.individual,
                requirements: reqs,
                links: Vec::new(),
            });
        }
    }
    out.sort_by(|a, b| (a.sid.as_str(), a.cid).cmp(&(b.sid.as_str(), b.cid)));
    // Связи разрешаются ВНУТРИ нации: `upgradelinks` — поле `gCountry[cid]`.
    for nation in data::nation::all() {
        for l in &nation.upgrade_links {
            let (Some(from), Some(to)) = (
                crate::upgrade::def_index(&out, nation.cid, &l.from),
                crate::upgrade::def_index(&out, nation.cid, &l.to),
            ) else {
                continue;
            };
            let links = &mut out[from as usize].links;
            if !links.contains(&to) {
                links.push(to);
            }
        }
    }
    out
}

/// Параметры эффектов дерева апгрейдов — вторая, параллельная таблица
/// ([`crate::upgrade::UpgradeEffect`]): цели `sarrparam2` и виды урона
/// `iarrparam1`. Сортируется тем же ключом, что [`build_upgrades`].
pub fn build_upgrade_effects() -> Vec<crate::upgrade::UpgradeEffect> {
    let mut out: Vec<crate::upgrade::UpgradeEffect> = Vec::new();
    for nation in data::nation::all() {
        for u in &nation.upgrades {
            out.push(crate::upgrade::UpgradeEffect {
                cid: nation.cid,
                sid: u.id.clone(),
                tooltip_type: u.tooltip_type,
                weapon_kinds: u.iarrparam1.map(|k| k.clamp(0, 255) as u8),
                targets: u.sarrparam2.clone(),
            });
        }
    }
    out.sort_by(|a, b| (a.sid.as_str(), a.cid).cmp(&(b.sid.as_str(), b.cid)));
    out
}

/// Разрешить одно требование `accesscontrol[i].req[j]` в индексы классов ядра
/// (`_player_CheckAccessControlRequirements`, player.script:386-441).
///
/// * требование — член нации → нужен достроенный экземпляр (player.script:396);
///   если его класс до ядра не доехал (артиллерия, корабли — фильтр [`build`]),
///   требование остаётся ПУСТЫМ, то есть выполненным: это ветка `if (reqid>0)`
///   оригинала (player.script:394-398);
/// * иначе это требование-апгрейд (player.script:407-432), а если такого
///   апгрейда в дереве нации НЕТ — оригинал пишет ошибку в лог и считает
///   требование ВЫПОЛНЕННЫМ (ветка `else ErrorLog(...)`, player.script:439-440:
///   `Result` не меняется, то есть остаётся `ok`). Это не мелочь: требований-
///   апгрейдов в шиппящихся данных четыре — `<csid>cen.1`, `aca.6`, `aca.19`,
///   `aca.29`, и из них в наше дерево доехал только первый (боевые типы
///   эффектов не перенесены, `docs/design/m4-upgrades.md` §5). Без этой ветки
///   органка (`aca.29`) стала бы невыбираемой навсегда.
fn resolve_req(
    nation: &data::nation::Nation,
    sid: &str,
    buildings: &[BuildingClass],
    units: &[UnitClass],
) -> crate::access::Requirement {
    if nation.is_member(sid) {
        // Класс глазами ЭТОЙ нации: у здания с национальным расхождением
        // (`ukrwwa`) требование обязано указывать на её собственный класс.
        if let Some(i) = building_index_for(buildings, nation.cid, sid) {
            return crate::access::Requirement::building(i);
        }
        if let Some(i) = class_index(units, sid) {
            return crate::access::Requirement::unit(i);
        }
        return crate::access::Requirement::default();
    }
    if !nation.upgrades.iter().any(|u| u.id == sid) {
        return crate::access::Requirement::default();
    }
    crate::access::Requirement::upgrade(sid)
}

/// Требования к производству/постройке `sid` у нации, в порядке `req[0..2]`.
fn resolve_reqs(
    nation: &data::nation::Nation,
    sid: &str,
    buildings: &[BuildingClass],
    units: &[UnitClass],
) -> Vec<crate::access::Requirement> {
    nation
        .requirements(sid)
        .iter()
        .map(|r| resolve_req(nation, r, buildings, units))
        .collect()
}

/// Слить требования другой нации ПОЗИЦИОННО: у одной и той же пары
/// «производитель → продукт» список требований одинаков по длине и смыслу во
/// всех нациях, различается только национальным префиксом sid
/// (`country.script:2926-3116`).
fn merge_reqs(dst: &mut Vec<crate::access::Requirement>, src: &[crate::access::Requirement]) {
    for (i, r) in src.iter().enumerate() {
        match dst.get_mut(i) {
            Some(d) => d.merge(r),
            None => dst.push(r.clone()),
        }
    }
}

/// Заполнить по справочнику наций всё, чего нет в `.prop`: таблицы найма
/// (`BuildingClass::produces`), требования доступности и лимиты `unitlock`.
///
/// «Кто где нанимается» объявлено ТОЛЬКО в скриптах — секция FIXED PRODUCE
/// (`lib/country.script:2911-3116`); в `.prop` зданий этих данных нет вовсе
/// (спека §3.3). Там же живут требования (`_country_AddAccessControl`,
/// country.script:496-529) и секция UNIT LOCK (country.script:3118-3129).
///
/// Записи крестьянина (`country.script:2926-2950`) — это список ПОСТРОЕК, а
/// не найма: их продукты не находятся среди классов юнитов и отбрасываются
/// сами собой (спека §3.4), но их требования подхватываются вторым проходом,
/// который ходит прямо по `accesscontrol` и кладёт требования на класс здания.
/// Классы, которых нет в ядре (артиллерия, корабли — фильтр [`build`]), тоже
/// отпадают.
///
/// Порядок обхода — cid наций, затем порядок объявления: детерминирован.
pub fn attach_production(buildings: &mut [BuildingClass], units: &mut [UnitClass]) {
    for building in buildings.iter_mut() {
        building.port_rosters.clear();
    }
    for nation in data::nation::all() {
        // ---- UNIT LOCK (country.script:3118-3129) --------------------------
        for lock in &nation.unit_lock {
            // Обе записи шиппящейся игры запирают тип ЕГО ЖЕ счётчиком
            // (`id = lockid`, country.script:3123, 3129), поэтому лимит живёт
            // прямо на классе. Общий механизм «запереть один тип количеством
            // другого» в данных не встречается — запись с ним пропускаем, а не
            // изображаем.
            if lock.sid != lock.lock_sid {
                continue;
            }
            if let Some(i) = class_index(units, &lock.sid) {
                units[i as usize].unit_lock = lock.count;
            }
            if let Some(i) = building_index_for(buildings, nation.cid, &lock.sid) {
                buildings[i as usize].unit_lock = lock.count;
            }
        }

        // ---- FIXED PRODUCE + требования найма (country.script:2911-3116) ---
        for fp in &nation.fixed_produce {
            let Some(bi) = building_index_for(buildings, nation.cid, &fp.producer) else {
                continue;
            };
            for slot in &fp.build {
                let Some(class) = class_index(units, &slot.sid) else {
                    continue;
                };
                let entry = crate::production::ProduceEntry {
                    class,
                    x: slot.x,
                    y: slot.y,
                    enabled: nation.is_enabled(&slot.sid),
                    requirements: resolve_reqs(&nation, &slot.sid, buildings, units),
                };
                let b = &mut buildings[bi as usize];
                match b.produces.iter_mut().find(|p| p.class == class) {
                    // Сводная таблица ячеек. Для верфи доступ проверяется
                    // по таблице её нации до объединения требований.
                    Some(e) => {
                        e.enabled |= entry.enabled;
                        merge_reqs(&mut e.requirements, &entry.requirements);
                    }
                    None => b.produces.push(entry.clone()),
                }
                // У общих верфей совпадает sid, а состав флота и требования
                // зависят от cid (country.script:2795–2812, 2894, 3101–3111).
                if b.usage == building::USAGE_PORT {
                    b.port_rosters.entry(nation.cid).or_default().push(entry);
                }
            }
        }

        // ---- требования ПОСТРОЕК -------------------------------------------
        // `accesscontrol` нации keyed по sid продукта; всё, что оказалось
        // зданием, — это список построек крестьянина (country.script:2926-2950).
        for ac in &nation.access_control {
            let Some(bi) = building_index_for(buildings, nation.cid, &ac.sid) else {
                continue;
            };
            let req = resolve_reqs(&nation, &ac.sid, buildings, units);
            merge_reqs(&mut buildings[bi as usize].requirements, &req);
        }
    }
}

#[cfg(test)]
mod tempo_tests {
    use super::*;

    /// ЗНАК множителя темпа атаки, одним числом (спека `weapon-swap.md` §8
    /// п. 9): клип `trans10` мушкетёра XVIII века — 12 кадров
    /// (420..431, `animations/aaf/musketeer18.aaf:17`), такт актёра 33 мс
    /// (`actors/ref/refobj.actor:82`).
    ///
    /// `12 × Round(33 / 0.8)` = `12 × 41` = 492 мс = **10** тиков. Инверсия
    /// (`× 0.8`, как было до кирпича N-K139) дала бы 316.8 мс = 6, а
    /// множитель 1.0 — 396 мс = 8. Ни одно из трёх чисел не совпадает с
    /// другим: тест ловит и знак, и потерю множителя.
    #[test]
    fn attack_tempo_factor_divides_the_frame_interval() {
        assert_eq!(anim_frames_to_ticks(12, 33), Some(10));
        assert_ne!(anim_frames_to_ticks(12, 33), Some(6), "инверсия знака");
        assert_ne!(anim_frames_to_ticks(12, 33), Some(8), "множитель потерян");
    }

    /// Округление такта идёт ДО умножения на кадры — как у движка, который
    /// хранит целый пересчитанный такт в `+0xfc` (`cossacks.exe:0x00568bc7`)
    /// и расходует время по нему (`0x005524c0`).
    ///
    /// `trans12` гренадёра — 26 кадров (380..405, `grenadier.aaf:27`):
    /// `26 × 41` = 1066 мс, а не `26 × 41.25` = 1072.5. На границе тика это
    /// РАЗНЫЕ числа только на длинных клипах, поэтому сторожим сам такт.
    #[test]
    fn frame_interval_is_rounded_before_it_is_multiplied_by_frames() {
        assert_eq!(attack_interval_ms(33), Some(41));
        assert_eq!(anim_cycle_units(26, 33), Some(1066 * MS_UNIT));
        assert_ne!(anim_cycle_units(26, 33), Some(1072 * MS_UNIT + 10));
    }

    /// Половина идёт К ЧЁТНОМУ. Одинарная точность делимого правило не
    /// меняет: `fstp dword ptr [esp]` (`cossacks.exe:0x00568bbe`) возвращает
    /// частное ровно НА половину (ближайший single к `30 / 0.8f` — это 37.5),
    /// а `Round` `0x004a6a5c` работает под управляющим словом Delphi, RC =
    /// nearest. Значит `Round(37.5) = 38`, а не 37.
    ///
    /// В боевых данных такт 30 бывает только у парусов и шара
    /// (`units/attach/*_sail.actor:4`, `misc/balloon.actor:4`) — цикла атаки
    /// у них нет, тест держит правило на будущее.
    #[test]
    fn half_rounds_to_even_under_the_delphi_control_word() {
        // `30 × 5/4 = 37.5` — половина, чётное вверх: 38.
        assert_eq!(attack_interval_ms(30), Some(38));
        // `26 × 5/4 = 32.5` — половина, чётное ВНИЗ: 32.
        assert_eq!(attack_interval_ms(26), Some(32));
        // `34 × 5/4 = 42.5` — половина, чётное ВНИЗ: 42.
        assert_eq!(attack_interval_ms(34), Some(42));
        // Буй `misc/bui.actor:4` — такт 11: `11 × 1.25 = 13.75` → 14.
        assert_eq!(attack_interval_ms(11), Some(14));
    }

    /// Цикл атаки РУКОПАШНОГО ствола с ненулевой паузой квантуется по циклу
    /// (кирпич N-K29) уже в новых единицах: цикл 28 кадров = 1148 мс, пауза
    /// 75 кадров по 1/32 с = 2343.75 мс → три цикла = 3444 мс = 69 тиков.
    #[test]
    fn melee_pause_quantizes_by_the_new_cycle_length() {
        assert_eq!(anim_pause_ticks(75, 28, 33), Some(69));
        assert_eq!(anim_pause_ticks(0, 28, 33), Some(23));
    }
}

#[cfg(test)]
mod media_tests {
    use super::*;

    /// Спек юнита с заданными ключами `extra`.
    fn spec_with(sid: &str, extra: &[(&str, i64)]) -> data::UnitSpec {
        let mut s = data::UnitSpec {
            sid: sid.into(),
            ..Default::default()
        };
        for (k, v) in extra {
            s.extra.insert((*k).to_string(), *v);
        }
        s
    }

    /// `StateMachineInterval` по классу (кирпич N-K63, спека
    /// `object-state-cadence.md` §12): 135 крестьянину (те же 135 в восьми
    /// `pea*.prop`, строка 19 — например `peaaus.prop:19`), 60 всему водному и
    /// артиллерии (`fishboat.prop:43`, `ferry.prop:44`, `battleship.prop:43`,
    /// `cannon.prop:19`), 100 остальным (`refunit.prop:169`).
    ///
    /// Главное здесь — `fishboat` и `ferry`: их признак — `media = water`
    /// (`unit.script:1860`, `:2038`), а первый материал оружия у обоих
    /// ДЕРЕВО (`:1863`, `:2041`). По прежнему признаку
    /// `material_can_kill[0] = ship` им доставалось 100 мс вместо 60.
    #[test]
    fn state_machine_interval_comes_from_media_not_from_the_weapon_material() {
        let wood = i64::from(crate::class::MATERIAL_WOOD);
        let mut boat = spec_with("fishboat", &[("media", 1)]);
        boat.material_can_kill = vec![wood];
        assert_eq!(convert(&boat).sm_interval_ms, 60, "рыбацкая лодка");
        let mut ferry = spec_with("ferry", &[("media", 1)]);
        ferry.material_can_kill = vec![wood];
        assert_eq!(convert(&ferry).sm_interval_ms, 60, "паром");
        assert_eq!(
            convert(&spec_with("cannon", &[("bartillery", 1)])).sm_interval_ms,
            60,
            "артиллерия"
        );
        assert_eq!(
            convert(&spec_with("peaaus", &[("usage", USAGE_PEASANT)])).sm_interval_ms,
            135,
            "крестьянин"
        );
        assert_eq!(
            convert(&spec_with("pikeman", &[])).sm_interval_ms,
            100,
            "обычный юнит"
        );
    }

    /// `objprop.media` (`unit.script:1860`, `G:290-292`) доезжает до класса, а
    /// отсутствие ключа читается как СУША (кирпич N-K68).
    #[test]
    fn media_reaches_the_class() {
        assert_eq!(
            convert(&spec_with("pikeman", &[])).media,
            crate::class::MEDIA_LAND
        );
        let boat = convert(&spec_with("fishboat", &[("media", 1)]));
        assert_eq!(boat.media, crate::class::MEDIA_WATER);
        assert!(boat.is_water(), "признак «корабль» читается из media");
        assert!(
            !convert(&spec_with("pikeman", &[])).is_water(),
            "пехота не корабль"
        );
    }

    /// Вывести среду из МАТЕРИАЛА нельзя: у рыбацкой лодки `media = water` при
    /// `material = wood` (`unit.script:1860-1863`). Тест держит именно это —
    /// эвристика по материалу такой класс потеряла бы.
    #[test]
    fn water_is_not_derivable_from_material() {
        let mut s = spec_with("fishboat", &[("media", 1)]);
        s.material_can_kill = vec![i64::from(crate::class::MATERIAL_WOOD)];
        let c = convert(&s);
        assert_eq!(c.material, crate::class::MATERIAL_WOOD, "материал — дерево");
        assert!(c.is_water(), "а среда — вода");
    }

    /// Мусор в `media` читается как СУША, а не как «полёт» (нит судьи по
    /// N-K68): неизвестное значение не повод отрывать объект от земли.
    #[test]
    fn unknown_media_falls_back_to_land() {
        for v in [-1, 3, 99, i64::from(i32::MAX)] {
            let c = convert(&spec_with("junk", &[("media", v)]));
            assert_eq!(c.media, crate::class::MEDIA_LAND, "media = {v}");
            assert!(!c.is_water());
        }
        // А законный «полёт» проходит как есть, хотя в поставке его нет.
        assert_eq!(
            convert(&spec_with("bird", &[("media", 2)])).media,
            crate::class::MEDIA_FLY
        );
    }

    /// `objprop.bshowdelay` доезжает до класса; ключа нет — флага нет
    /// (кирпич N-K72).
    #[test]
    fn show_delay_reaches_the_class() {
        assert!(!convert(&spec_with("peasant", &[])).show_delay);
        assert!(convert(&spec_with("archer", &[("bshowdelay", 1)])).show_delay);
    }

    /// На РЕАЛЬНЫХ данных: `media = water` ровно у девяти sid поставки, а
    /// `bshowdelay` — у 57. Числа из `extracted/units.ron`.
    #[test]
    fn real_media_and_show_delay_match_the_data() {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extracted/units.ron");
        let Ok(db) = SpecDb::load(&path) else {
            eprintln!("extracted/units.ron нет — тест пропущен");
            return;
        };
        let mut water: Vec<String> = Vec::new();
        let mut delay = 0usize;
        for spec in db.units.values() {
            let c = convert(spec);
            if c.is_water() {
                water.push(spec.sid.clone());
            }
            if c.show_delay {
                delay += 1;
            }
        }
        water.sort_unstable();
        assert_eq!(
            water,
            vec![
                "battleship",
                "chaika",
                "ferry",
                "fishboat",
                "frigate",
                "galley",
                "xebec",
                "yacht",
                "yachttur"
            ],
            "девять кораблей поставки"
        );
        assert_eq!(delay, 57, "bshowdelay у 57 sid");
    }
}
