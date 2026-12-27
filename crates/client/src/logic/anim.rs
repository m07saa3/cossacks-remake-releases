//! Аниматор толпы: выбор цикла `.aaf` по сим-состоянию юнита (контракт M3).
//!
//! Правила: атака — момент «`strike_seq` изменился между тиками» (удар/выстрел
//! состоялся, `combat::shoot`/`combat::shoot_point`) → кадр контакта ACL
//! и однократный хвост; подготовка — по `attack_state` и `clip_ticks`;
//! ходьба — позиция сменилась за тик →
//! walk лупом; иначе idle. При смерти сохраняется окно прежней позы,
//! а сам death-клип сэмплируется по возрасту ([`Animator::death_sample`]).
//!
//! Фаза — локальная (wall-clock рендера, не тик): лупы сдвинуты по фазе
//! хэшем UnitId, чтобы толпа не маршировала синхронно. Известное упрощение
//! v0: walk НЕ синхронизирован со скоростью перемещения (foot sliding
//! допустим); фиксация — в ADR-0010. Темп самого walk-цикла при этом взят из
//! данных, а не из воздуха: `walkintervalfactor` класса
//! ([`walk_frame_secs`]) — ровно то число, которым оригинал правит интервал
//! кадров ходьбы (`ontagstates.inc:512`, `:938-939`). Два других множителя
//! интервала оттуда же: замах идёт с [`ATTACK_FACTOR`] = 0.8 (`:266-270`), а
//! каждая смерть — со своим [`death_factor`] из [0.7, 1.3) (`:599`, «to
//! desyncronise visual part»).
//!
//! Реальные имена циклов в файлах игры (проверено по `.aaf`):
//! pikeman — walk/attack0/death/idle (+walk0, prepare0...); musketeer —
//! walk/attack1/idle/death/death0/death1 (attack0 у него НЕТ — выстрел
//! лежит в attack1); officer — walk/attack0/death/idle (+attackpause0 —
//! это пауза между ударами, не атака); drummer — только idle/walk/death.

use crate::logic::aclplay::{self, Action, Move, Res, StateTag};
use crate::logic::{UnitView, WorkKind};
use importer::AnimCycle;
use sim::UnitId;

mod blend;
pub mod wreck;
pub(crate) use blend::Blend;
pub use blend::Pose;

/// Сдвиг за тик меньше порога — юнит «стоит» (тот же порог, что у facing).
const STILL_EPS: f32 = 1e-3;

/// Секунд в тике симуляции — в них переводится счётчик удара молотком
/// (`Build::cooldown` идёт в 1/16 тика, см. [`UnitView::work_beat`]).
const TICK_SECS: f32 = 1.0 / sim::TICK_RATE as f32;

/// Номера ВАРИАНТОВ дочернего меша-инструмента крестьянина
/// (`gc_actor_peasant_*`, `dmscript.global:928-934`; выбор по имени анимации —
/// `_unit_ManagePeasantAttach`, `unit.script:6991-7012`). Совпадают с порядком
/// мешей в `peaaus.prop:29-38`, откуда их берёт [`importer::UnitPart`].
pub const TOOL_AXE: u32 = 0;
/// Мешок с зерном — ноша еды (`gc_actor_peasant_bag`).
pub const TOOL_BAG: u32 = 1;
/// Тачка — ноша камня (`gc_actor_peasant_cart`).
pub const TOOL_CART: u32 = 2;
pub const TOOL_HAMMER: u32 = 3;
/// Мотыга — жатва поля (`gc_actor_peasant_hoe`).
pub const TOOL_HOE: u32 = 4;
/// Бревно на плече — ноша дерева (`gc_actor_peasant_lumber`).
pub const TOOL_LUMBER: u32 = 5;
pub const TOOL_PICK: u32 = 6;

/// Диапазон кадров цикла: строки `start..start+len` VAT-текстуры.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CycleRange {
    pub start: u32,
    pub len: u32,
}

/// Значение `walkintervalfactor` по умолчанию: `objprop.walkintervalfactor := 1`
/// (`classes.script:3667`) — у артиллерии, быстрого коня и всех, кому его не
/// присвоили, темп walk-цикла обычный.
pub const WALK_FACTOR_DEFAULT: f32 = 1.0;

/// `walkintervalfactor` класса из спека (`extracted/units.ron`,
/// `spec.extra_named["walkintervalfactor"]` — число там нецелое, поэтому
/// экстрактор кладёт его строкой).
///
/// Числа оригинала: пехота и тяжёлый конь `cWalkIntervalInf`/`cWalkIntervalHardHorse`
/// = 1.25, шотландский мечник 1.12 (`unit.script:748`), ослик
/// `cWalkIntervalDonkey` = 1.4 (`unit.script:595-598, 2065`).
///
/// Мусор и неположительные значения — как «не задано»: испорченная строка не
/// имеет права останавливать анимацию.
pub fn walk_factor_of(raw: Option<&str>) -> f32 {
    match raw.and_then(|s| s.trim().parse::<f32>().ok()) {
        Some(v) if v.is_finite() && v > 0.0 => v,
        _ => WALK_FACTOR_DEFAULT,
    }
}

/// Таблица «sid класса → `walkintervalfactor`» из справочника юнитов.
pub fn walk_factors(db: &sim::classgen::SpecDb) -> std::collections::HashMap<String, f32> {
    db.units
        .iter()
        .map(|(sid, spec)| {
            let raw = spec
                .extra_named
                .get("walkintervalfactor")
                .map(String::as_str);
            (sid.clone(), walk_factor_of(raw))
        })
        .collect()
}

/// Множитель интервала кадров АТАКИ: `animinterval := 0.8`, если действие
/// юнита — атака (`ontagstates.inc:266-270`), и `1` во всех прочих случаях.
///
/// Условие ветки — `(iAction = gc_statetag_action_attack) and
/// ((gRecordGeneratorVersion = 0) or (gRecordGeneratorVersion > 78))`: второй
/// множитель проверяет ВЕРСИЮ ДАННЫХ, с которой сгенерирована партия. Живая
/// партия ставит `gRecordGeneratorVersion := gDataVersion`
/// (`initmapgen.inc:57`), а `gDataVersion := 92` (`serial.script:27`) — то
/// есть 0.8 берётся через `92 > 78`. Ноль — это состояние ДО генерации карты
/// (меню, переменная ещё не присвоена); реплеи с версией данных `<= 78`
/// доигрываются со старым темпом 1 (`gRecordGeneratorVersion` там читается из
/// записи, `initmapgen.inc:72`). В любом случае в игре сегодня — 0.8.
///
/// Число едет в тот же `SetGameObjectIntervalFactorByHandle` (`:938-939`), что
/// и `walkintervalfactor`, поэтому направление множителя общее (см.
/// [`frame_secs`]): `IntervalFactor` ДЕЛИТ такт (`Round(Interval / factor)`,
/// `cossacks.exe:0x00568baf..0x00568bc7`, кирпич N-K140), значит 0.8 —
/// интервал кадра ДЛИННЕЕ, цикл замаха идёт МЕДЛЕННЕЕ (30 fps модели → 24
/// fps). Прежнее направление (кирпич N-C138, до него — «короче/быстрее») было
/// перевёрнуто N-K139/N-K140 по прочтению корпуса `fdiv`, а не по эвристике.
///
/// ОТСТУПЛЕНИЕ (сознательное упрощение): у оригинала фактор висит на ОБЪЕКТЕ
/// всё время, пока действие юнита — «атака», то есть ×0.8 идёт и стойка между
/// ударами (`attackpause0` у офицера, idle/walk в бою — всё, что играется при
/// `iAction = attack`). У нас 0.8 применяется ТОЛЬКО к циклу замаха
/// ([`Mode::Attack`]): аниматор не держит «боевого действия» как состояния,
/// он знает лишь момент удара. Разница видна на паузе между ударами и на
/// подходе к цели.
pub const ATTACK_FACTOR: f32 = 0.8;

/// Нижняя граница множителя интервала СМЕРТИ и ширина разброса:
/// `SetGameObjectIntervalFactorByHandle(myHnd, 0.7+random*0.6)`
/// (`ontagstates.inc:599`, авторский комментарий — «units die at different
/// animation speed, to desyncronise visual part»), то есть [0.7, 1.3).
pub const DEATH_FACTOR_MIN: f32 = 0.7;
pub const DEATH_FACTOR_SPAN: f32 = 0.6;

/// Сид визуальной случайности трупа — из [`UnitId`] ПОГИБШЕГО юнита
/// (`index` + `generation`, перемешанные splitmix-образцом).
///
/// Так требует спека (`docs/spec/corpses.md` §12 п. 4): случайность трупов
/// берётся клиентским ГПСЧ, засеянным `UnitId` смерти. Тогда труп
/// детерминирован в рамках клиента и ПЕРЕЖИВАЕТ РЕДЖОЙН — переподключившийся
/// увидит те же позу и темп падения, тогда как клиентский счётчик трупов
/// (`Corpse::key`) у него начался бы заново. `state-hash` при этом не
/// трогается: в симе трупов нет вовсе.
pub fn death_seed(id: UnitId) -> u64 {
    let mut h = ((id.index as u64) << 32) | id.generation as u64;
    h ^= 0x9E37_79B9_7F4A_7C15;
    h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h ^= h >> 31;
    h
}

/// Множитель темпа смерти по сиду трупа ([`death_seed`]) —
/// [`DEATH_FACTOR_MIN`] + [`DEATH_FACTOR_SPAN`] × «случайное» [0, 1).
///
/// У оригинала здесь `random`, но это ЧИСТО ВИЗУАЛЬНЫЙ разброс: он не
/// возвращается в состояние и введён автором, чтобы трупы не падали в унисон.
/// Тянуть ради него `sim::rng` нельзя (клиент не имеет права двигать
/// генератор ядра), поэтому «случайность» берётся детерминированным хэшем от
/// сида — тем же приёмом, что фазы лупов ([`phase_offset`]) и выбор варианта
/// смерти. Сид растёт из `UnitId` погибшего, значит темп падения не дёргается
/// от кадра к кадру, одинаков на всех клиентах одного матча и не меняется
/// после реджойна.
pub fn death_factor(seed: u64) -> f32 {
    // Ещё один раунд перемешивания поверх сида: соседние `UnitId` (шеренга
    // рождается подряд) обязаны дать РАЗНЫЙ темп — весь смысл множителя в
    // том, чтобы залп не валил строй одним движением.
    let mut h = seed ^ 0x9E37_79B9_7F4A_7C15;
    h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h ^= h >> 27;
    let u01 = (h >> 40) as f32 / 16_777_216.0; // старшие 24 бита → [0, 1)
    DEATH_FACTOR_MIN + DEATH_FACTOR_SPAN * u01
}

/// Длительность ОДНОГО кадра цикла, секунд: базовый интервал модели
/// (`1 / fps`, `Interval = 33` мс у `refobj.actor:82`), ПОДЕЛЕННЫЙ на
/// множитель интервала (`walkintervalfactor` у ходьбы, [`ATTACK_FACTOR`] у
/// атаки, [`death_factor`] у смерти — все три едут в одну и ту же движковую
/// `SetGameObjectIntervalFactorByHandle`, `ontagstates.inc:512`, `:599`,
/// `:938-939`).
///
/// Направление множителя — то же, что принято по всему проекту для
/// `IntervalFactor` (`docs/spec/acl-lod.md` §5.3 про створки ворот,
/// `docs/spec/corpses.md` §12 п. 2 про темп смерти, кирпичи N-K139/N-K140):
/// **`IntervalFactor` ДЕЛИТ интервал кадра** (`fdiv [ebx+0xf8]`,
/// `cossacks.exe:0x00568bb5`), то есть 1.25 — это цикл на 20 % КОРОЧЕ
/// (быстрее), а 0.8 — на 25 % ДЛИННЕЕ (медленнее). Прежняя запись здесь
/// («фактор умножает») была выведенной эвристикой, а не прочтением корпуса;
/// снята кирпичом N-C138 вслед за N-K140.
pub fn frame_secs(fps: f32, factor: f32) -> f32 {
    let fps = if fps.is_finite() && fps > 0.0 {
        fps
    } else {
        1.0
    };
    let factor = if factor.is_finite() && factor > 0.0 {
        factor
    } else {
        WALK_FACTOR_DEFAULT
    };
    1.0 / (fps * factor)
}

/// Тот же темп «сверху»: кадров в секунду у цикла с этим множителем.
pub fn cycle_fps(fps: f32, factor: f32) -> f32 {
    1.0 / frame_secs(fps, factor)
}

/// Длительность кадра walk-цикла — [`frame_secs`] с `walkintervalfactor`.
pub fn walk_frame_secs(fps: f32, factor: f32) -> f32 {
    frame_secs(fps, factor)
}

/// Кадров в секунду у walk-цикла.
pub fn walk_fps(fps: f32, factor: f32) -> f32 {
    cycle_fps(fps, factor)
}

/// Разрешённые циклы класса + fps модели.
#[derive(Clone, Debug, PartialEq)]
pub struct ClassCycles {
    pub fps: f32,
    /// Optional visual attachment sampled from the same morph rows as VAT.
    pub muzzle_track: Option<Vec<[f32; 3]>>,
    /// Номер оружия и клип для прямого пути при пропуске перехода ACL.
    pub musket_clip: Option<(u8, CycleRange)>,
    /// Unique numbered attack clip, for compact legacy single-weapon classes.
    single_attack_slot: Option<u8>,
    /// Темп проигрывания ТОЛЬКО walk-цикла — `walkintervalfactor` объекта
    /// (`ontagstates.inc:512` → `animinterval` → `:938-939`
    /// `SetGameObjectIntervalFactorByHandle`). Ставится в ветке движения, и
    /// только там: у idle фактор равен 1, у атаки — [`ATTACK_FACTOR`]
    /// (`:266-270`), у смерти свой [`death_factor`] (`:599`), поэтому здесь он
    /// применяется исключительно к `walk`/`walk0`.
    ///
    /// Числа приходят из спека класса ([`walk_factor_of`]); резолв циклов их
    /// не знает и ставит [`WALK_FACTOR_DEFAULT`].
    pub walk_factor: f32,
    /// Всегда есть (последний фолбэк — все кадры модели одним циклом).
    pub idle: CycleRange,
    /// Нет walk — ходим idle-ом.
    pub walk: CycleRange,
    /// Боевая стойка на месте (`idle0`, `gc_anim_idle0`,
    /// unit.script:10937-10938). Нет в `.aaf` — деградируем в [`Self::idle`].
    pub idle_ready: Option<CycleRange>,
    /// Боевая стойка в движении (`walk0`, unit.script:10939). У конницы,
    /// лучников, офицеров и крестьян её в файлах НЕТ — деградируем в `walk`.
    pub walk_ready: Option<CycleRange>,
    /// Нет attack (drummer) — удар не анимируется.
    pub attack: Option<CycleRange>,
    /// Варианты смерти (death/death0/death1...) в порядке файла.
    pub deaths: Vec<CycleRange>,
    /// Мах молотком на стройке и ремонте (`construct`, кадры 186..198 у всех
    /// восьми `pea*.aaf:17`). Есть только у крестьянина.
    pub construct: Option<CycleRange>,
    /// Жатва мотыгой на поле (`workfood`), удар топором по дереву
    /// (`workwood`) и киркой по камню (`workstone`).
    pub work_food: Option<CycleRange>,
    pub work_wood: Option<CycleRange>,
    pub work_stone: Option<CycleRange>,
    /// Ходьба С НОШЕЙ: мешок зерна (`walkfood`), бревно (`walkwood`), тачка
    /// с камнем (`walkstone`). Есть только у восьми крестьянских библиотек
    /// (`pea{aus,eng,pol,rus,sco,spa,tur,ukr}.aaf`, по 20 кадров — ровно
    /// столько же, сколько у пустого `walk` 1..20), у остальных 186 `.aaf`
    /// таких имён нет вовсе. Диапазоны берутся ИЗ ФАЙЛА КЛАССА, а не из
    /// таблицы: у `pearus.aaf` они свои (`walkfood` 259..278).
    pub walk_food: Option<CycleRange>,
    pub walk_wood: Option<CycleRange>,
    pub walk_stone: Option<CycleRange>,
    /// Стояние С НОШЕЙ (`idlefood`/`idlewood`/`idlestone`) — те же восемь
    /// библиотек; у семи это 50 кадров, как у пустого `idle` 64..113, у
    /// `pearus.aaf` `idlestone` короче на кадр (306..354).
    pub idle_food: Option<CycleRange>,
    pub idle_wood: Option<CycleRange>,
    pub idle_stone: Option<CycleRange>,
}

impl ClassCycles {
    fn attack_for(&self, weapon_slot: u8) -> Option<CycleRange> {
        self.musket_clip
            .filter(|(weapon, _)| weapon_slot == *weapon)
            .map(|(_, clip)| clip)
            .or(self.attack)
    }

    /// Цикл работы по её виду; None — этого цикла у класса нет.
    pub fn work_cycle(&self, kind: WorkKind) -> Option<CycleRange> {
        match kind {
            WorkKind::Construct => self.construct,
            WorkKind::Food => self.work_food,
            WorkKind::Wood => self.work_wood,
            WorkKind::Stone => self.work_stone,
            WorkKind::None => None,
        }
    }

    /// Цикл ходьбы с ношей (`walkfood`/`walkwood`/`walkstone`); None — ноши
    /// нет либо у класса нет такого цикла.
    pub fn carry_walk(&self, carried: Option<Res>) -> Option<CycleRange> {
        match carried? {
            Res::Food => self.walk_food,
            Res::Wood => self.walk_wood,
            Res::Stone => self.walk_stone,
        }
    }

    /// Цикл стояния с ношей (`idlefood`/`idlewood`/`idlestone`).
    pub fn carry_idle(&self, carried: Option<Res>) -> Option<CycleRange> {
        match carried? {
            Res::Food => self.idle_food,
            Res::Wood => self.idle_wood,
            Res::Stone => self.idle_stone,
        }
    }
}

impl ClassCycles {
    /// Цикл стояния с учётом ноши и «оружия в руках» (`Unit::weapon_ready`).
    ///
    /// Порядок ровно как у оригинала (`u/ontagstates.inc:367` против `:396`;
    /// копия — `unit.script:10898` против `:10927`): сначала ветка
    /// `iResource <> gc_statetag_resource_none` — ноша, и только если ноши
    /// нет, разбирается тег оружия. То есть крестьянин с бревном стоит
    /// `idlewood`, даже если ему успели поставить боевую стойку.
    ///
    /// Фолбэк при отсутствии клипа ноши — ПУСТОЙ `idle`, а не `idle0`:
    /// `if (not _unit_IsAnimationExists(hnd, animidle)) then anim :=
    /// gc_anim_idle` (`u/ontagstates.inc:444`, `:494`).
    pub fn idle_for(&self, carried: Option<Res>, weapon_ready: bool) -> CycleRange {
        if carried.is_some() {
            return self.carry_idle(carried).unwrap_or(self.idle);
        }
        match (weapon_ready, self.idle_ready) {
            (true, Some(r)) => r,
            _ => self.idle,
        }
    }

    /// Цикл ходьбы с учётом ноши и «оружия в руках».
    ///
    /// Фолбэк тот же и из той же строки оригинала: `if
    /// _unit_IsAnimationExists(hnd, animwalk) then anim := animwalk else anim
    /// := gc_anim_walk` (`u/ontagstates.inc:506-508`).
    pub fn walk_for(&self, carried: Option<Res>, weapon_ready: bool) -> CycleRange {
        if carried.is_some() {
            return self.carry_walk(carried).unwrap_or(self.walk);
        }
        match (weapon_ready, self.walk_ready) {
            (true, Some(r)) => r,
            _ => self.walk,
        }
    }

    /// Кадров в секунду у walk-цикла: fps модели, поправленный на
    /// [`Self::walk_factor`] (см. [`walk_frame_secs`]).
    pub fn walk_fps(&self) -> f32 {
        walk_fps(self.fps, self.walk_factor)
    }

    /// Кадров в секунду у attack-цикла: fps модели, поправленный на
    /// [`ATTACK_FACTOR`] — `IntervalFactor` ДЕЛИТ интервал (0.8 < 1), значит
    /// замах идёт МЕДЛЕННЕЕ ходьбы и стояния.
    pub fn attack_fps(&self) -> f32 {
        cycle_fps(self.fps, ATTACK_FACTOR)
    }

    /// Кадров в секунду у death-цикла трупа с сидом `seed`: fps модели,
    /// поправленный на его [`death_factor`] — соседи падают вразнобой.
    pub fn death_fps(&self, seed: u64) -> f32 {
        cycle_fps(self.fps, death_factor(seed))
    }
}

/// Точка сэмплирования для инстанс-буфера: `phase` в кадрах, [0, len).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CycleSample {
    pub start: u32,
    pub len: u32,
    pub phase: f32,
}

/// Выбор циклов из `.aaf` по именам с фолбэками; предупреждения — наружу
/// (логирует Bevy-слой, один раз на класс).
pub fn resolve_cycles(
    sid: &str,
    cycles: &[AnimCycle],
    frame_count: u32,
    fps: u32,
) -> (ClassCycles, Vec<String>) {
    let mut warns = Vec::new();
    let valid: Vec<(String, CycleRange)> = cycles
        .iter()
        .filter_map(|c| {
            if c.end < c.start || c.end >= frame_count {
                warns.push(format!(
                    "{sid}: цикл {} {}..{} вне модели ({} кадров) — пропущен",
                    c.name, c.start, c.end, frame_count
                ));
                return None;
            }
            Some((
                c.name.to_ascii_lowercase(),
                CycleRange {
                    start: c.start,
                    len: c.end - c.start + 1,
                },
            ))
        })
        .collect();
    let exact = |name: &str| valid.iter().find(|(n, _)| n == name).map(|(_, r)| *r);
    let prefix = |p: &str| {
        valid
            .iter()
            .find(|(n, _)| n.starts_with(p))
            .map(|(_, r)| *r)
    };

    let idle = exact("idle").or_else(|| prefix("idle")).unwrap_or_else(|| {
        warns.push(format!("{sid}: нет idle-цикла — все кадры одним циклом"));
        CycleRange {
            start: 0,
            len: frame_count.max(1),
        }
    });
    let walk = exact("walk").or_else(|| prefix("walk")).unwrap_or_else(|| {
        warns.push(format!("{sid}: нет walk-цикла — фолбэк idle"));
        idle
    });
    // Боевая стойка: тег оружия `gc_statetag_weapon_0` выбирает idle0/walk0
    // (unit.script:10935-10940). Имена ТОЧНЫЕ — никаких префиксов: `idle1`
    // это уже другой тег оружия (`weapon_1`, unit.script:10942-10945).
    // Цикл, совпавший с обычным (idle взят префиксом из idle0), в стойку не
    // идёт: иначе «оружие в руках» ничего бы не меняло.
    let idle_ready = exact("idle0").filter(|r| *r != idle);
    let walk_ready = exact("walk0").filter(|r| *r != walk);
    if idle_ready.is_none() && walk_ready.is_none() {
        warns.push(format!(
            "{sid}: нет idle0/walk0 — боевая стойка деградирует в походную"
        ));
    }
    // attackpause* — пауза между ударами (officer), атакой не считается.
    let attack = exact("attack0").or_else(|| exact("attack1")).or_else(|| {
        valid
            .iter()
            .find(|(n, _)| n.starts_with("attack") && !n.starts_with("attackpause"))
            .map(|(_, r)| *r)
    });
    if attack.is_none() {
        warns.push(format!("{sid}: нет attack-цикла — удар без анимации"));
    }
    let mut numbered_attacks =
        ["attack0", "attack1", "attack2"]
            .iter()
            .enumerate()
            .filter(|(_, name)| {
                exact(name).is_some()
                    || exact(&format!("{name}before")).is_some()
                    || exact(&format!("{name}after")).is_some()
            });
    let single_attack_slot = numbered_attacks
        .next()
        .filter(|_| numbered_attacks.next().is_none() && exact("attack").is_none())
        .and_then(|(slot, name)| exact(name).map(|_| slot as u8));
    let deaths: Vec<CycleRange> = valid
        .iter()
        .filter(|(n, _)| {
            n.strip_prefix("death")
                .is_some_and(|rest| rest.chars().all(|ch| ch.is_ascii_digit()))
        })
        .map(|(_, r)| *r)
        .collect();
    if deaths.is_empty() {
        warns.push(format!("{sid}: нет death-цикла — труп замрёт в idle-позе"));
    }

    // Циклы работы — только точные имена и БЕЗ предупреждений: у всех классов,
    // кроме крестьянина, их в `.aaf` нет и быть не должно.
    let construct = exact("construct");
    let work_food = exact("workfood");
    let work_wood = exact("workwood");
    let work_stone = exact("workstone");

    // Циклы НОШИ — той же породы: только точные имена и без предупреждений.
    // `walkfood`/`walkwood`/`walkstone` и `idlefood`/`idlewood`/`idlestone`
    // лежат ровно в восьми крестьянских `.aaf` (проверено по файлам игры:
    // греп `"walkwood"` даёт `pea{aus,eng,pol,rus,sco,spa,tur,ukr}.aaf` и
    // больше ничего), а в оригинале выбираются тегом `gc_statetag_resource_*`
    // (`u/ontagstates.inc:367-392`).
    let walk_food = exact("walkfood");
    let walk_wood = exact("walkwood");
    let walk_stone = exact("walkstone");
    let idle_food = exact("idlefood");
    let idle_wood = exact("idlewood");
    let idle_stone = exact("idlestone");

    (
        ClassCycles {
            fps: fps.max(1) as f32,
            muzzle_track: None,
            musket_clip: None,
            single_attack_slot,
            // Резолв читает только `.aaf`; темп ходьбы живёт в спеке юнита и
            // приезжает отдельно (`render::setup_vat` → [`walk_factors`]).
            walk_factor: WALK_FACTOR_DEFAULT,
            idle,
            walk,
            idle_ready,
            walk_ready,
            attack,
            deaths,
            construct,
            work_food,
            work_wood,
            work_stone,
            walk_food,
            walk_wood,
            walk_stone,
            idle_food,
            idle_wood,
            idle_stone,
        },
        warns,
    )
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    Idle,
    Walk,
    /// Однократный attack-цикл; `since` — момент старта по часам аниматора.
    Attack {
        since: f32,
    },
    /// Цикл работы (стройка/ремонт, рубка, добыча камня), ПРИВЯЗАННЫЙ К УДАРУ
    /// сима: `since` — момент последнего удара по часам аниматора, `period` —
    /// сколько цикл длится, чтобы кончиться ровно на следующем ударе.
    ///
    /// Так устроен и оригинал: удар — это событие КОНЦА цикла анимации
    /// (`OnAclAnimationReachedConstruct`, `peasant.acl:2245-2253`), отдельного
    /// числа «темп ударов» в скриптах нет вовсе. Поэтому мах не крутится своей
    /// частотой, а растягивается на период, который задаёт ядро.
    Work {
        kind: WorkKind,
        since: f32,
        period: f32,
    },
}

#[derive(Clone, Copy)]
struct Slot {
    id: UnitId,
    class: u16,
    weapon_slot: u8,
    blend: Option<Blend>,
    mode: Mode,
    /// Ноша, КОТОРУЮ ВИДНО (`Carry::shown`, `settagstates.inc:123`): от неё
    /// зависит и имя состояния (`walkfood`/`idlewood`…), и дочерний объект в
    /// руках — мешок, бревно, тачка (`_unit_ManagePeasantAttach`,
    /// `unit.script:6993-7002`).
    carried: Option<Res>,
    /// `Unit::weapon_ready` последнего тика — выбор `idle0`/`walk0`.
    ready: bool,
    /// Состояние ACL-машины, В КОТОРОМ юнит сейчас находится (индекс имени в
    /// [`ClassStates`]). Оно же — «откуда вышли» для следующего перехода:
    /// проигрыватель зовёт `enter(from, to)`, а не `play(to)` (заказ
    /// `nk16b-anim-binding.md` §4).
    state: Option<u16>,
    /// Курсор проигрывания перехода; None — у класса нет ACL-таблицы либо
    /// состояние оказалось дырой и играет запасной цикл `.aaf`.
    cursor: Option<aclplay::Cursor>,
    /// Длительность кадра ACL с уже округлённым интервалом, в секундах.
    /// Считается на тике и одна для обеих поз. Без курсора не читается.
    acl_frame_secs: f32,
    strike_seq: u16,
    strike_offset: f32,
    preparation: Option<Preparation>,
    volley: Volley,
}

/// Вариация привязана к переходу и номеру залпа. Выбирается на тике,
/// чтобы при выборке позы не искать заново класс и клип.
#[derive(Clone, Copy)]
enum Volley {
    None,
    Raise { duration: f32, offset: f32 },
    Prepare(f32),
    Recoil(f32),
    Musketeer(f32),
}

#[derive(Clone, Copy)]
struct Preparation {
    slot: u8,
    total: u16,
    remaining: u16,
    at: f32,
}

/// Имя цикла, ВЫБРАННОЕ слоту, — та же строка `anim`, которую оригинал
/// считает в `u/ontagstates.inc:290-534` и передаёт дальше в
/// `_unit_ManagePeasantAttach` (`:533-534`).
///
/// Держится отдельным типом ровно затем, зачем и в оригинале: ноша в руке
/// (`bag`/`lumber`/`cart`) выбирается ПО ИМЕНИ СЫГРАННОГО ЦИКЛА, а не по
/// тегу ресурса. Значит бревно в руке физически не может разойтись с телом,
/// которое его несёт: нет клипа `walkwood` — играется пустой `walk`, и тогда
/// ребёнок скрыт (`else bVisible := False`, `unit.script:7011-7012`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Played {
    /// `idle` либо `idle0` — руки пустые.
    Idle,
    /// `walk` либо `walk0`.
    Walk,
    /// `idlefood`/`idlewood`/`idlestone` — стоит с ношей.
    IdleCarry(Res),
    /// `walkfood`/`walkwood`/`walkstone` — идёт с ношей.
    WalkCarry(Res),
    /// `workfood`/`workwood`/`workstone`/`construct` — бьёт.
    Work(WorkKind),
    /// `attack0` и соседи.
    Attack,
}

impl Played {
    /// Имя цикла — ключ таблицы [`tool_of_name`].
    fn name(self) -> &'static str {
        match self {
            Played::Idle => "idle",
            Played::Walk => "walk",
            Played::IdleCarry(Res::Food) => "idlefood",
            Played::IdleCarry(Res::Wood) => "idlewood",
            Played::IdleCarry(Res::Stone) => "idlestone",
            Played::WalkCarry(Res::Food) => "walkfood",
            Played::WalkCarry(Res::Wood) => "walkwood",
            Played::WalkCarry(Res::Stone) => "walkstone",
            Played::Work(WorkKind::Construct) => "construct",
            Played::Work(WorkKind::Food) => "workfood",
            Played::Work(WorkKind::Wood) => "workwood",
            Played::Work(WorkKind::Stone) => "workstone",
            Played::Work(WorkKind::None) => "",
            Played::Attack => "attack0",
        }
    }

    /// Номер варианта дочернего актёра по имени цикла.
    pub fn tool(self) -> Option<u32> {
        tool_of_name(self.name())
    }
}

/// `case anim of` из `_unit_ManagePeasantAttach` (`unit.script:6991-7012`)
/// строка в строку; индексы вариантов — `dmscript.global:928-934`, имена
/// циклов — `gc_anim_*` там же (`:872`, `:917-926`). Всё, чего в таблице нет
/// (`walk`, `idle`, `death`, боевые стойки, пустая строка), прячет ребёнка:
/// `else bVisible := False`.
fn tool_of_name(anim: &str) -> Option<u32> {
    match anim {
        "walkfood" | "idlefood" => Some(TOOL_BAG),
        "walkwood" | "idlewood" => Some(TOOL_LUMBER),
        "walkstone" | "idlestone" => Some(TOOL_CART),
        "workfood" => Some(TOOL_HOE),
        "workwood" => Some(TOOL_AXE),
        "workstone" => Some(TOOL_PICK),
        // `attack0` крестьянина — тот же замах топором, что `workwood`
        // (кадры 237..254 в `peaaus.aaf`), и топор в нём виден.
        "attack0" => Some(TOOL_AXE),
        "construct" => Some(TOOL_HAMMER),
        _ => None,
    }
}

/// Подтверждённый удар показанного тика для звука и визуальных эффектов.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StrikeHit {
    /// Слот оружия, исполненного симуляцией.
    pub weapon_slot: u8,
    pub strike_seq: u16,
    pub facing: (f32, f32),
    /// Индекс слота юнита в снимке (`UnitView`).
    pub slot: usize,
    pub id: UnitId,
    pub class: u16,
    /// Где стоял бьющий в момент удара сима.
    pub x: f32,
    pub y: f32,
    /// Часы аниматора, в которые событие обязано прозвучать.
    pub at: f32,
    /// Local-space muzzle in the pose captured with this strike.
    pub muzzle_local: Option<[f32; 3]>,
}

/// Состояние аниматора: таблицы циклов по классам + режим по слотам юнитов.
#[derive(Default)]
pub struct Animator {
    classes: Vec<Option<ClassCycles>>,
    /// Таблицы ACL-состояний по классам (`importer::acl::AnimBinder`); класс
    /// без контроллера (`FrameAnimationCyclesLibName` пуст либо промах по
    /// `acl.lib`, спека §6 п.2) остаётся на прямом выборе цикла по имени.
    states: Vec<Option<aclplay::ClassStates>>,
    slots: Vec<Option<Slot>>,
    /// Очередь ударов: событие ставится в момент тика, а звучит на СВОЁМ кадре
    /// ([`StrikeHit`]). Разбирает [`Animator::take_hits`].
    hits: Vec<StrikeHit>,
    /// Wall-clock рендера, сек (накопленный `advance`).
    clock: f32,
}

/// Битовый тег состояния объекта по снимку сима и режиму аниматора — вход
/// склейки имени ACL-состояния (`docs/spec/acl-lod.md` §3.7,
/// `settagstates.inc:12-54,123-134,149-150`).
///
/// Что клиент знает и переносит честно: группы `move` (idle/walk),
/// `action` (attack/build/extract), `weapon` (`Unit::weapon_ready` — это
/// `gc_statetag_weapon_0`) и `resource` НА ВРЕМЯ РАБОТЫ (вид работы = вид
/// ресурса).
///
/// РЕСУРС В РУКАХ приезжает из ноши юнита ([`UnitView::carry`],
/// `TObj.restype`/`TObj.resamount`): оригинал ставит тег ресурса, когда
/// `resamount > 0` (`settagstates.inc:123-131`), и тогда носильщик идёт
/// `walkwood`, а стоит `idlewood`. Тег ставится по ВИДУ ноши, а не по виду
/// работы, поэтому он держится и когда крестьянина отвлекли приказом идти.
/// Золото/железо/уголь своего тега не имеют (`case restype of` знает только
/// три ветки, `:126-128`) — с ними носильщик обычный.
///
/// СЛОТ ОРУЖИЯ — номер ствола из скрипта, который оригинал
/// кладёт в тег в `_unit_TryAttack` (`unit.script:7918-7922`) и вынимает
/// обратно кадром удара (`onaclanimationreachedattack.inc:16-21`): у мушкетёра
/// штык слот 0 → `attack0`, мушкет слот 1 → `attack1`, у гренадёра граната
/// слот 2 → `attack2` (`weapon-slots.md` §3.3, §5).
///
/// Тег ЛИПКИЙ и живёт дальше удара: выбор анимации покоя и ходьбы читает тот
/// же слот (`unit.script:10942-10947` → `idle1`/`walk1`,
/// `:10949-10954` → `idle2`/`walk2`), поэтому отстрелявшийся стрелок стоит с
/// мушкетом, а гренадёр с гранатой ходит `walk2` (`infantrygrenadier.acl:3-4,
/// 37-38, 30, 51`). Условие «оружие вообще в руках» у нас — `weapon_ready`
/// (`gc_statetag_weapon_*` против `weapon_none`, `miscext.script:623` — ход
/// без оружия, `:585`, `:626` — патруль и атак-мув с оружием); чем именно
/// заняты руки, говорит слот. Промах по имени деградирует в `idle0`/`walk0`
/// и лишь потом в голое имя ([`StateTag::names`]).
fn state_tag(c: &UnitView, mode: Mode) -> StateTag {
    let carried = carried_res(c);
    // Тег работы включается ПЕРВЫМ УДАРОМ, а не приказом: гейт стои́т в
    // `logic::work_of` (`Order::Gather::hitting`, `unit.script:9866-9873`).
    // До удара сюда приезжает `WorkKind::None`, и крестьянин идёт походной
    // анимацией — пустой `walk` по дороге к дереву и `walkwood` с бревном
    // домой. Долг «крестьянин рубит воздух всю дорогу» (m4-economy.md §9.1)
    // этим закрыт (баг владельца 7).
    //
    // Остаётся мелочь на ПЕРВЫЙ замах ходки: тег ресурса оригинал ставит по
    // НОШЕ (`settagstates.inc:123-134`), а она растёт кадром удара
    // (`onaclanimationreachedwork.inc:49-50`) — значит самый первый цикл у
    // оригинала идёт с пустым тегом ресурса, а у нас уже с видом работы.
    let (action, resource) = match mode {
        Mode::Work { kind, .. } => match kind {
            WorkKind::Construct => (Action::Build, carried),
            WorkKind::Food => (Action::Extract, Some(Res::Food)),
            WorkKind::Wood => (Action::Extract, Some(Res::Wood)),
            WorkKind::Stone => (Action::Extract, Some(Res::Stone)),
            WorkKind::None => (Action::None, carried),
        },
        Mode::Attack { .. } => (Action::Attack, carried),
        _ => (Action::None, carried),
    };
    StateTag {
        death: false,
        mv: if matches!(mode, Mode::Walk) {
            Move::Walk
        } else {
            Move::Idle
        },
        action,
        // Бьёт — оружие в руках по определению; вне удара его держит
        // `weapon_ready`, а НОМЕР слота один и тот же (тег липкий).
        weapon: (matches!(mode, Mode::Attack { .. }) || c.weapon_ready).then_some(c.weapon_slot),
        resource,
    }
}

/// Ресурс В РУКАХ по ноше юнита: тег ставится только при `resamount > 0`
/// (`settagstates.inc:123`), и только для трёх видов (`:126-128`).
fn carried_res(c: &UnitView) -> Option<Res> {
    match c.carry.shown()? {
        sim::economy::RES_FOOD => Some(Res::Food),
        sim::economy::RES_WOOD => Some(Res::Wood),
        sim::economy::RES_STONE => Some(Res::Stone),
        _ => None,
    }
}

/// Change only presentation tags; the hit and timing lookups retain sim indices.
fn with_visual_weapon(mut unit: UnitView, slot: u8) -> UnitView {
    let visual = |weapon| if weapon == 0 { slot } else { weapon };
    if unit.weapon_slot == 0 {
        unit.weapon_slot = slot;
    }
    unit.attack_state = unit.attack_state.map(visual);
    unit.prev_weapon_tag = unit.prev_weapon_tag.map(visual);
    unit
}

/// Тег «этот юнит бьёт» — нужен до выбора режима, чтобы понять, есть ли у
/// класса вообще состояние атаки.
fn attack_tag(c: &UnitView) -> StateTag {
    StateTag {
        action: Action::Attack,
        // Тот же слот, что и в [`state_tag`]: у гренадёра с гранатой ищется
        // `attack2`, а не `attack0` (`unit.script:7917-7922`).
        weapon: Some(c.weapon_slot),
        ..StateTag::default()
    }
}

/// Фаза-сдвиг лупа [0, 1) из UnitId — толпа идёт вразнобой.
fn phase_offset(id: UnitId) -> f32 {
    let h = id
        .index
        .wrapping_mul(2654435761)
        .wrapping_add(id.generation.wrapping_mul(0x9E3779B9));
    (h >> 16) as f32 / 65536.0
}

// Смещаем только середину движения. На обоих концах поправка равна
// нулю, скорость остаётся положительной, а в новом залпе меняется разброс.
fn volley_offset(id: UnitId, strike_seq: u16) -> f32 {
    (phase_offset(id) + f32::from(strike_seq) * 0.618_034).fract() - 0.5
}

fn volley_phase(offset: f32, phase: f32, first: f32, last: f32) -> f32 {
    if phase <= first || phase >= last {
        return phase;
    }
    let progress = (phase - first) / (last - first);
    phase + (phase - first) * (1. - progress) * offset * 0.75
}

impl Animator {
    pub fn new() -> Self {
        Animator::default()
    }

    /// Таблица циклов класса (ставит Bevy-слой после загрузки модели).
    pub fn install_class(&mut self, class: u16, cycles: ClassCycles) {
        let i = class as usize;
        if self.classes.len() <= i {
            self.classes.resize(i + 1, None);
        }
        self.classes[i] = Some(cycles);
    }

    pub fn class(&self, class: u16) -> Option<&ClassCycles> {
        self.classes.get(class as usize)?.as_ref()
    }

    /// Таблица ACL-состояний класса (ставит Bevy-слой рядом с [`Self::install_class`]).
    pub fn install_states(&mut self, class: u16, states: aclplay::ClassStates) {
        let i = class as usize;
        if self.states.len() <= i {
            self.states.resize(i + 1, None);
        }
        self.states[i] = (!states.is_empty()).then_some(states);
    }

    /// ACL-таблица класса; None — контроллера нет, играем цикл по имени.
    pub fn states(&self, class: u16) -> Option<&aclplay::ClassStates> {
        self.states.get(class as usize)?.as_ref()
    }

    /// unit.script:771–775: у 13 стрелков единственный SHOTMUSKET имеет
    /// номер 1. classgen::convert уплотняет список, поэтому сим хранит 0.
    /// Номер клипа берём из привязки фактического меша (vat::attach_musket).
    fn visual_slot(
        cycles: Option<&ClassCycles>,
        class: u16,
        world: Option<&sim::World>,
    ) -> Option<u8> {
        let cycles = cycles?;
        let world = world?;
        let class = world.classes.get(class as usize)?;
        let slot = match class.weapons.as_slice() {
            [] if class.weapon.is_some() => cycles.single_attack_slot,
            [weapon] if world.weapons.get(weapon.weapon_type as usize)?.sid == "SHOTMUSKET" => {
                cycles.musket_clip.map(|(slot, _)| slot)
            }
            _ => None,
        };
        slot.filter(|&slot| slot != 0)
    }

    /// Кадровое время рендера.
    pub fn advance(&mut self, dt_secs: f32) {
        self.clock += dt_secs;
    }

    /// Подтверждённые удары показанных тиков.
    pub fn take_hits(&mut self) -> Vec<StrikeHit> {
        std::mem::take(&mut self.hits)
    }

    /// Мир заменён целиком (снапшот/лечение) — все режимы с нуля.
    pub fn resync(&mut self, curr: &[UnitView]) {
        self.hits.clear();
        self.slots = curr
            .iter()
            .map(|c| {
                // Сидящий внутри здания анимационного слота не занимает:
                // его не рисуют ([`crate::logic::interp::Interp::pos`]), а у
                // оригинала объект под `visual_hide` вообще снят со сцены.
                (c.alive && !c.hidden).then_some(Slot {
                    id: c.id,
                    class: c.class,
                    weapon_slot: c.weapon_slot,
                    blend: None,
                    mode: Mode::Idle,
                    carried: carried_res(c),
                    ready: c.weapon_ready,
                    state: None,
                    cursor: None,
                    acl_frame_secs: 0.0,
                    strike_seq: c.strike_seq,
                    strike_offset: 0.0,
                    preparation: None,
                    volley: Volley::None,
                })
            })
            .collect();
    }

    /// Исполнен один тик: детект удара (`strike_seq` изменился), работы и
    /// движения.
    pub fn on_tick(&mut self, prev: &[UnitView], curr: &[UnitView]) {
        self.on_tick_with_world(prev, curr, None);
    }

    /// Сведения о классе нужны для ветки работы корабля (ontagstates.inc:333–351).
    pub fn on_tick_with_world(
        &mut self,
        prev: &[UnitView],
        curr: &[UnitView],
        world: Option<&sim::World>,
    ) {
        self.slots.resize(curr.len(), None);
        for (i, c) in curr.iter().enumerate() {
            // Вход в здание гасит слот так же, как смерть; на выходе
            // (`ExitUnits`) слот собирается заново с `Mode::Idle` — без хвоста
            // замаха или работы, начатой ещё снаружи.
            if !c.alive || c.hidden {
                self.slots[i] = None;
                continue;
            }
            let p = prev.get(i).filter(|p| p.alive && !p.hidden && p.id == c.id);
            let moving = p.is_some_and(|p| {
                let (dx, dy) = (c.x - p.x, c.y - p.y);
                dx * dx + dy * dy > STILL_EPS * STILL_EPS
            });
            // N-C136 круг 2: `cooldown` растёт и штрафными паузами без
            // выстрела (свои/здание на линии огня, нехватка золота или
            // боеприпаса, `blockshot` при захвате — `combat/fire.rs`,
            // `capture.rs`), поэтому детект удара идёт по отдельному
            // счётчику `strike_seq`, который растёт РОВНО в
            // `combat::shoot`/`combat::shoot_point`. Сравнение — на
            // неравенство, а не «больше»: поле оборачивается.
            let sim_weapon_slot = c.weapon_slot;
            let sim_attack_state = c.attack_state;
            let cycles = self.class(c.class);
            let states = self.states(c.class);
            let visual_slot = Self::visual_slot(cycles, c.class, world);
            let visual_c = visual_slot.map(|slot| with_visual_weapon(*c, slot));
            let visual_p = visual_slot.and_then(|slot| p.map(|p| with_visual_weapon(*p, slot)));
            let c = visual_c.as_ref().unwrap_or(c);
            let p = visual_p.as_ref().or(p);
            let carried = self.slots[i]
                .as_ref()
                .filter(|s| s.id == c.id && s.class == c.class);
            let strike = p.is_some_and(|p| c.strike_seq != p.strike_seq)
                && carried.is_none_or(|s| s.strike_seq != c.strike_seq);
            let has_attack = strike
                && (cycles.is_some_and(|cc| cc.attack.is_some())
                    || states.is_some_and(|cs| cs.resolve_tag(&attack_tag(c)).is_some()));
            let work_cycle = cycles.and_then(|cc| cc.work_cycle(c.work));

            let entry =
                if strike || moving || c.walking || c.clip_after_strike || work_cycle.is_some() {
                    None
                } else {
                    self.preparation_entry(c, p, carried, world, sim_attack_state)
                };
            let preparation = entry.map(|(prep, _)| prep);
            let mut mode = carried.map(|s| s.mode).unwrap_or(Mode::Idle);
            if let Some(work_cycle) = work_cycle {
                let natural = work_cycle.len.max(1) as f32 / cycles.unwrap().fps;
                // Работа старше боя и ходьбы: крестьянин на точке не идёт и
                // оружием не машет. Удар — рост счётчика работы при том же её
                // виде (тот же сигнал, что у звука, `logic::work_sound_events`).
                let carried_work = match (p, mode) {
                    (
                        Some(p),
                        Mode::Work {
                            kind,
                            since,
                            period,
                        },
                    ) if kind == c.work && p.work == c.work => Some((p.work_beat, since, period)),
                    _ => None,
                };
                mode = match carried_work {
                    // Цикл идёт; удар — начать заново, уточнив период.
                    Some((beat, since, period)) if c.work_beat > beat => Mode::Work {
                        kind: c.work,
                        since: self.clock,
                        period: hit_period(c, period, self.clock - since, natural),
                    },
                    Some((_, since, period)) => Mode::Work {
                        kind: c.work,
                        since,
                        period,
                    },
                    // Вход в работу: цикл стартует сейчас.
                    None => Mode::Work {
                        kind: c.work,
                        since: self.clock,
                        period: entry_period(c, natural),
                    },
                };
            } else if (strike && has_attack) || preparation.is_some() {
                // Каждый удар перезапускает замах — темп задаёт сим.
                mode = Mode::Attack { since: self.clock };
            } else {
                let attack_running = match mode {
                    // Длительность замаха считается по ТОМУ ЖЕ темпу, каким он
                    // рисуется: у класса с ACL — по кадрам ПЕРЕХОДА
                    // (`StatePlay::duration_ms` = кадры × Interval актёра,
                    // поправленный на [`ATTACK_FACTOR`]), иначе по циклу
                    // `.aaf` ([`ClassCycles::attack_fps`]). Иначе режим пережил
                    // бы анимацию и юнит замирал на последнем кадре.
                    Mode::Attack { since } => carried.is_some_and(|old| {
                        old.preparation.is_none()
                            && self
                                .attack_secs(cycles, states, old)
                                .is_some_and(|duration| {
                                    self.clock - old.cursor.map_or(since, |cur| cur.since)
                                        + old.strike_offset
                                        < duration
                                })
                    }),
                    _ => false,
                };
                if !moving && attack_running && !strike {
                    // Хвост атаки уже содержит курсор, интервал и поправку.
                    // При прежнем оружии и счётчике меняются только теги.
                    let old = carried.unwrap();
                    if old.weapon_slot == c.weapon_slot && old.strike_seq == c.strike_seq {
                        let slot = self.slots[i].as_mut().unwrap();
                        slot.ready = c.weapon_ready;
                        slot.carried = carried_res(c);
                        continue;
                    }
                }
                if moving || !attack_running {
                    mode = if moving { Mode::Walk } else { Mode::Idle };
                }
            }
            // Stop и потеря цели снимают приказ, но оставляют тег оружия.
            // После отменённого подхода держим походный покой до нового приказа.
            let cancelled = c.idle
                && c.weapon_ready
                && !strike
                && matches!(mode, Mode::Idle)
                && carried.is_some_and(|s| {
                    p.is_some_and(|p| p.direct_attack || (p.idle && p.weapon_ready && !s.ready))
                });
            let relaxed;
            let c = if cancelled {
                relaxed = UnitView {
                    weapon_ready: false,
                    ..*c
                };
                &relaxed
            } else {
                c
            };
            // ACL-переход подготовки, кадр события либо хвост состоявшейся атаки.
            let factor = self.mode_factor(c.class, mode);
            let mut volley = Volley::None;
            let (state, cursor) = if let Some((_, cur)) = entry {
                (
                    states.and_then(|cs| cs.transition(cur.trans)).map(|t| t.to),
                    Some(cur),
                )
            } else if strike && has_attack {
                self.strike_cursor(c, p, carried).unwrap_or((None, None))
            } else if matches!(mode, Mode::Attack { .. }) {
                carried.map_or((None, None), |s| (s.state, s.cursor))
            } else {
                let (state, cursor, raise) = self.plan(c, mode, carried, p);
                volley = raise;
                (state, cursor)
            };
            if matches!(mode, Mode::Attack { .. }) {
                volley = if !strike
                    && carried.is_some_and(|s| {
                        s.mode == mode
                            && s.weapon_slot == c.weapon_slot
                            && s.strike_seq == c.strike_seq
                            && s.preparation.is_some() == preparation.is_some()
                            && s.cursor.map(|cur| cur.trans) == cursor.map(|cur| cur.trans)
                    }) {
                    carried.unwrap().volley
                } else {
                    Self::attack_volley(c, cycles, states, cursor, preparation.is_some())
                };
            }
            let acl_frame_secs = states.map_or(0.0, |cs| cs.frame_secs(factor));
            let mut next = Slot {
                weapon_slot: c.weapon_slot,
                id: c.id,
                class: c.class,
                blend: None,
                mode,
                carried: carried_res(c),
                ready: c.weapon_ready,
                state,
                cursor,
                acl_frame_secs,
                strike_seq: c.strike_seq,
                strike_offset: if strike {
                    cursor
                        .and_then(|cur| states?.hit_secs(cur.trans, acl_frame_secs))
                        .unwrap_or(0.)
                } else if preparation.is_none() && matches!(mode, Mode::Attack { .. }) {
                    carried.map_or(0., |s| s.strike_offset)
                } else {
                    0.
                },
                preparation,
                volley,
            };
            next.blend = if strike
                || preparation.is_some()
                || (matches!(mode, Mode::Work { .. })
                    && world.is_some_and(|w| w.classes[c.class as usize].is_water()))
            {
                None
            } else {
                carried.and_then(|old| self.next_blend(old, &next, c.direct_attack))
            };
            self.slots[i] = Some(next);
            if strike {
                let muzzle_local = self
                    .class(c.class)
                    .and_then(|cc| cc.muzzle_track.as_deref())
                    .and_then(|track| sample_muzzle(track, self.sample(i, c.class)?));
                self.hits.push(StrikeHit {
                    weapon_slot: sim_weapon_slot,
                    strike_seq: c.strike_seq,
                    facing: c.facing,
                    slot: i,
                    id: c.id,
                    class: c.class,
                    x: c.x,
                    y: c.y,
                    at: self.clock,
                    muzzle_local,
                });
            }
        }
    }

    fn attack_volley(
        c: &UnitView,
        cycles: Option<&ClassCycles>,
        states: Option<&aclplay::ClassStates>,
        cursor: Option<aclplay::Cursor>,
        preparing: bool,
    ) -> Volley {
        let Some((weapon, clip)) = cycles.and_then(|cc| cc.musket_clip) else {
            return Volley::None;
        };
        let Some(cs) = states else {
            return Volley::None;
        };
        let Some(t) = cursor.and_then(|cur| cs.transition(cur.trans)) else {
            return Volley::None;
        };
        if weapon != c.weapon_slot || t.steps.len() != 1 || t.steps[0].cycles != 1 {
            return Volley::None;
        }
        let offset = volley_offset(c.id, c.strike_seq);
        if preparing {
            Volley::Prepare(offset)
        } else if t.steps[0].start != clip.start || t.steps[0].len != clip.len {
            Volley::None
        } else if clip.start == 99 && clip.len == 26 && cs.sid == "musketeer" {
            Volley::Musketeer(offset)
        } else {
            Volley::Recoil(offset)
        }
    }

    fn attack_entry(cs: &aclplay::ClassStates, from: Option<u8>, to: u8) -> Option<u32> {
        let to_state = cs.state(&format!("attack{to}"))?;
        let names = match from {
            Some(slot) => [
                format!("idle{slot}"),
                format!("walk{slot}"),
                format!("attack{slot}"),
            ],
            None => ["idle".into(), "walk".into(), String::new()],
        };
        names
            .iter()
            .filter_map(|name| cs.state(name))
            .find_map(|from_state| {
                cs.transitions()
                    .iter()
                    .position(|t| t.from == from_state && t.to == to_state && t.playable())
                    .map(|i| i as u32)
            })
    }

    fn preparation_entry(
        &self,
        c: &UnitView,
        p: Option<&UnitView>,
        carried: Option<&Slot>,
        world: Option<&sim::World>,
        sim_slot: Option<u8>,
    ) -> Option<(Preparation, aclplay::Cursor)> {
        let slot = c.attack_state?;
        // Отказ в симе сбрасывает attack_state и непринятый clip_ticks
        // (combat/fire.rs, orders::interrupt_attack). UnitView относится
        // к показываемому тику, тогда как World может быть уже на другом.
        // Из World берём только параметры клипа класса, не казну.
        let weapon = if let Some(world) = world {
            let class = world.classes.get(c.class as usize)?;
            Some(class.slot(sim_slot?)?)
        } else {
            None
        };
        if let Some(old) = carried {
            // AttackPoint с WEAPON_NONE ставит паузу клипа без strike_seq.
            // Новый счётчик клипа после истечения замаха — уже не подготовка.
            if let Some(prep) = old
                .preparation
                .filter(|prep| prep.slot == slot && c.clip_ticks <= prep.remaining)
            {
                return Some((
                    Preparation {
                        remaining: c.clip_ticks,
                        at: self.clock,
                        ..prep
                    },
                    old.cursor?,
                ));
            }
        }
        if c.clip_ticks == 0 {
            return None;
        }
        let from = p.and_then(|p| p.attack_state).or(c.prev_weapon_tag);
        if from == Some(slot) {
            return None;
        }
        let cs = self.states(c.class)?;
        let trans = Self::attack_entry(cs, from, slot)?;
        let t = cs.transition(trans)?;
        if t.hit.is_some() {
            return None;
        }
        let total = if let Some(wp) = weapon {
            match from {
                Some(from) => *wp.swap_ticks.get(from as usize)?,
                None => wp.windup_ticks,
            }
        } else {
            ((cs.duration_ms(trans, ATTACK_FACTOR) as f32 / 50.0).round() as u16).max(1)
        };
        if total == 0 || c.clip_ticks > total {
            return None;
        }
        Some((
            Preparation {
                slot,
                total,
                remaining: c.clip_ticks,
                at: self.clock,
            },
            aclplay::Cursor {
                trans,
                since: self.clock,
                seed: death_seed(c.id),
                phase01: 0.0,
            },
        ))
    }

    fn strike_cursor(
        &self,
        c: &UnitView,
        p: Option<&UnitView>,
        carried: Option<&Slot>,
    ) -> Option<(Option<u16>, Option<aclplay::Cursor>)> {
        let cs = self.states(c.class)?;
        let slot = c.attack_state.unwrap_or(c.weapon_slot);
        let to = cs
            .state(&format!("attack{slot}"))
            .or_else(|| cs.resolve_tag(&attack_tag(c)))?;
        let from = p.and_then(|p| p.attack_state).or(c.prev_weapon_tag);
        let entry = (from != Some(slot) && carried.is_none_or(|s| s.preparation.is_none()))
            .then(|| Self::attack_entry(cs, from, slot))
            .flatten()
            .filter(|&i| cs.transition(i).is_some_and(|t| t.hit.is_some()));
        let trans = entry
            .or_else(|| cs.loop_of(to))
            .or_else(|| cs.enter(Some(to), to))?;
        Some((
            Some(to),
            Some(aclplay::Cursor {
                trans,
                since: self.clock,
                seed: death_seed(c.id),
                phase01: 0.0,
            }),
        ))
    }

    /// Длительность идущего замаха, секунд: по ACL-переходу, если он есть, и
    /// по циклу `.aaf` иначе.
    fn attack_secs(
        &self,
        cycles: Option<&ClassCycles>,
        states: Option<&aclplay::ClassStates>,
        carried: &Slot,
    ) -> Option<f32> {
        let acl = states.zip(carried.cursor).and_then(|(cs, cur)| {
            let t = cs.transition(cur.trans)?;
            (t.frames > 0).then_some(t.frames as f32 * carried.acl_frame_secs)
        });
        acl.or_else(|| {
            let cc = cycles?;
            cc.attack_for(carried.weapon_slot)
                .map(|a| (a.len.max(1) - 1) as f32 / cc.attack_fps())
        })
    }

    /// Планирование ACL-состояния на тик: какое имя нужно тегу, каким
    /// переходом в него войти. Боевые переходы выбираются отдельно.
    fn plan(
        &self,
        c: &UnitView,
        mode: Mode,
        carried: Option<&Slot>,
        previous: Option<&UnitView>,
    ) -> (Option<u16>, Option<aclplay::Cursor>, Volley) {
        let Some(cs) = self.states(c.class) else {
            // Класса нет в ACL — состояние держать не на чем, играет
            // прямой выбор цикла по имени ([`Animator::sample`]).
            return (None, None, Volley::None);
        };
        let tag = state_tag(c, mode);
        let approach = if c.direct_attack && matches!(mode, Mode::Walk) && tag.resource.is_none() {
            cs.approach(c.weapon_slot)
        } else {
            None
        };
        let mut raise = false;
        let want = if approach.is_some() {
            approach
        } else if matches!(mode, Mode::Idle)
            && c.weapon_ready
            && tag.resource.is_none()
            && carried.is_some_and(|s| s.carried.is_none())
        {
            let old = carried.unwrap();
            raise = matches!(old.mode, Mode::Idle)
                && !old.ready
                && c.ranged
                && (c.direct_attack || previous.is_some_and(|p| p.facing != c.facing))
                && self.class(c.class).is_some_and(|cc| {
                    cc.musket_clip
                        .is_some_and(|(slot, _)| slot == c.weapon_slot)
                });
            if raise || (c.direct_attack && !matches!(old.mode, Mode::Attack { .. })) {
                // Прямой приказ поднимает оружие и без доворота. При выходе
                // из удара сохраняем выбор покоя по реально видимому клипу.
                cs.resolve_locomotion(&tag)
            } else if matches!(old.mode, Mode::Idle)
                && old.ready
                && previous.is_some_and(|p| p.weapon_slot == c.weapon_slot)
            {
                old.state
            } else {
                // ontagstates.inc:485–494: переход в покой зависит от
                // реально видимого клипа, даже если тег оружия остался.
                self.acl_sample(c.class, Some(old), old.mode)
                    .and_then(|sample| cs.idle_after_clip(sample.trans, sample.start, sample.len))
            }
            .or_else(|| cs.resolve_locomotion(&tag))
        } else if matches!(mode, Mode::Walk | Mode::Idle) {
            cs.resolve_locomotion(&tag)
        } else {
            cs.resolve_tag(&tag)
        };
        let was = carried.and_then(|s| s.state);
        // Замах перезапускается на КАЖДЫЙ удар сима, даже если имя состояния
        // не сменилось (`attack0 → attack0` — петля).
        let restart = match (mode, carried.map(|s| s.mode)) {
            (Mode::Attack { since }, Some(Mode::Attack { since: was })) => since != was,
            (Mode::Attack { .. }, _) => true,
            _ => false,
        };
        if want == was && !restart && carried.is_some_and(|s| s.cursor.is_some()) {
            let old = carried.unwrap();
            if let Volley::Raise { duration, .. } = old.volley {
                let mut cursor = old.cursor.unwrap();
                if self.clock - cursor.since >= duration {
                    cursor.since += duration;
                    cursor.trans = cs.loop_of(was.unwrap()).unwrap();
                    return (was, Some(cursor), Volley::None);
                }
            }
            return (was, old.cursor, old.volley);
        }
        let Some(to) = want else {
            // Ни одно имя тега у объекта не играется (сплошь дыры, спека §6
            // п.1): состояние в оригинале недостижимо — держим прежнее и
            // деградируем на цикл `.aaf`.
            return if matches!(mode, Mode::Walk | Mode::Idle) {
                (None, None, Volley::None)
            } else {
                (was, carried.and_then(|s| s.cursor), Volley::None)
            };
        };
        // Dragoon и dragoon18 используют hardhorse.acl: idle0→walk и
        // attack0→walk содержат неподвижный unprepare0 (576–599,
        // 1186–1218). В обоих AAF нет walk0. Сим уже сместил юнита,
        // поэтому сразу показываем ходовую петлю.
        let armed_walk = match was.and_then(|state| cs.name_of(state)) {
            Some("attack0" | "idle0") => Some("walk0"),
            Some("attack1" | "idle1") => Some("walk1"),
            Some("attack2" | "idle2") => Some("walk2"),
            _ => None,
        };
        let resume_without_armed_walk = matches!(mode, Mode::Walk)
            && cs.name_of(to) == Some("walk")
            && armed_walk
                .is_some_and(|name| cs.state(name).and_then(|state| cs.loop_of(state)).is_none());
        // У гусара attack0 → idle вставляет кадры 335–336, хотя
        // в hussar.aaf нет ни боевого покоя, ни боевой ходьбы.
        let idle_without_stance = matches!(mode, Mode::Idle)
            && cs.name_of(to) == Some("idle")
            && armed_walk.is_some()
            && self
                .class(c.class)
                .is_some_and(|cc| cc.idle_ready.is_none() && cc.walk_ready.is_none());
        // Переход idle→walk0 у пехоты содержит неподвижный prepare0.
        // При реальном смещении сразу шагаем, сохраняя смешивание поз.
        let Some(trans) = (if approach.is_some() || resume_without_armed_walk || idle_without_stance
        {
            cs.loop_of(to)
        } else {
            cs.enter(was, to)
        }) else {
            return (Some(to), None, Volley::None);
        };
        let cursor = aclplay::Cursor {
            trans,
            since: self.clock,
            // Тот же сид, что у темпа смерти (N-C11c): визуальная случайность
            // клиента растёт из `UnitId`, а не из `sim::rng`.
            seed: death_seed(c.id),
            // Сдвиг фазы петель по юниту — наследство ADR-0010: толпа не
            // обязана дышать и шагать одним движением. Для работы меняется
            // только промежуточная поза молотка в stretched_sample.
            phase01: match mode {
                Mode::Idle | Mode::Walk => phase_offset(c.id),
                Mode::Attack { .. } | Mode::Work { .. } => 0.0,
            },
        };
        let duration = if raise {
            // Без clip_ticks используем длительность окна смены позы актёра.
            // Активировать его можно только у одиночного подготовительного
            // клипа, который действительно ведёт к петле выбранного оружия.
            cs.transition(trans)
                .filter(|t| {
                    !t.is_loop()
                        && t.hit.is_none()
                        && t.steps.len() == 1
                        && t.steps[0].cycles == 1
                        && cs.name_of(t.from) == Some("idle")
                        && cs.idle_after_clip(trans, t.steps[0].start, t.steps[0].len) == Some(t.to)
                        && cs.loop_of(t.to).is_some()
                })
                .map_or(0., |t| {
                    let native = t.frames as f32 * cs.frame_secs(WALK_FACTOR_DEFAULT);
                    native.min(aclplay::BLEND_MAX_FRAMES as f32 * cs.frame_secs(ATTACK_FACTOR))
                })
        } else {
            0.
        };
        let volley = if duration > 0. {
            Volley::Raise {
                duration,
                offset: volley_offset(c.id, c.strike_seq),
            }
        } else {
            Volley::None
        };
        (Some(to), Some(cursor), volley)
    }

    /// Множитель интервала кадра для режима: `walkintervalfactor` у ходьбы,
    /// [`ATTACK_FACTOR`] у замаха, 1 у покоя и работы (темп работы задаёт
    /// период удара ядра, см. [`Mode::Work`]).
    fn mode_factor(&self, class: u16, mode: Mode) -> f32 {
        match mode {
            Mode::Walk => self
                .class(class)
                .map(|cc| cc.walk_factor)
                .unwrap_or(WALK_FACTOR_DEFAULT),
            Mode::Attack { .. } => ATTACK_FACTOR,
            _ => WALK_FACTOR_DEFAULT,
        }
    }

    /// Слот `i` как «состояние тега»: режим, id для фазы, стойка и ноша.
    /// Слот, не прошедший через resync/on_tick, — пустой idle без сдвига.
    fn slot_state(&self, i: usize) -> (Mode, UnitId, bool, Option<Res>) {
        Self::state_of(self.slots.get(i).and_then(Option::as_ref))
    }

    fn state_of(slot: Option<&Slot>) -> (Mode, UnitId, bool, Option<Res>) {
        match slot {
            Some(s) => (s.mode, s.id, s.ready, s.carried),
            None => (
                Mode::Idle,
                UnitId {
                    index: 0,
                    generation: 0,
                },
                false,
                None,
            ),
        }
    }

    /// Сэмпл живого юнита в слоте `i` (None — класс без таблицы, рисуем диск).
    ///
    /// Порядок источников: ACL-машина (клип задаёт переход `.acl`), а если у
    /// класса контроллера нет либо состояние оказалось дырой — прямой выбор
    /// цикла по имени, как было до кирпича N-C24.
    pub fn sample(&self, i: usize, class: u16) -> Option<CycleSample> {
        self.sample_slot(class, self.slots.get(i).and_then(Option::as_ref))
    }

    fn sample_slot(&self, class: u16, slot: Option<&Slot>) -> Option<CycleSample> {
        let cc = self.class(class)?;
        let (mode, id, ready, carried) = Self::state_of(slot);
        if let Some(s) = self.acl_sample(class, slot, mode) {
            return Some(CycleSample {
                start: s.start,
                len: s.len,
                phase: s.phase,
            });
        }
        Some(match mode {
            Mode::Idle => loop_sample(
                cc.idle_for(carried, ready),
                cc.fps,
                self.clock,
                phase_offset(id),
            ),
            // Единственный цикл с поправкой темпа: `walkintervalfactor`
            // оригинал ставит в ветке движения — и ставит её ЛЮБОЙ ходьбе, с
            // ношей в том числе (`u/ontagstates.inc:506-512`).
            Mode::Walk => loop_sample(
                cc.walk_for(carried, ready),
                cc.walk_fps(),
                self.clock,
                phase_offset(id),
            ),
            // Замах — единственный цикл с ПОСТОЯННОЙ поправкой темпа:
            // `animinterval := 0.8` в ветке атаки (`ontagstates.inc:266-270`).
            Mode::Attack { since } => once_sample(
                slot.and_then(|s| cc.attack_for(s.weapon_slot))
                    .unwrap_or(cc.idle),
                cc.attack_fps(),
                self.clock - since,
            ),
            Mode::Work {
                kind,
                since,
                period,
            } => stretched_sample(
                cc.work_cycle(kind).unwrap_or(cc.idle),
                self.clock - since,
                period,
                kind,
                id,
            ),
        })
    }

    /// Сэмпл из ACL-машины; None — у класса нет контроллера, курсор пуст либо
    /// состояние оказалось дырой (тогда сэмпл берёт прямой цикл `.aaf`).
    ///
    /// Работа (`Mode::Work`) — особый случай: КЛИП берётся из ACL-состояния
    /// (`workwood`/`workstone`/`construct`), а ТЕМП остаётся сим-овским.
    /// Схема D говорит «событие на последнем кадре клипа», то есть период
    /// удара и есть длина цикла; период у нас точнее — его считает ядро
    /// (`Build::cooldown`, `Gather::hits`), поэтому цикл растягивается на
    /// него, а не крутится своим `Interval`.
    fn acl_sample(&self, class: u16, slot: Option<&Slot>, mode: Mode) -> Option<aclplay::Sample> {
        let cs = self.states(class)?;
        let slot = slot?;
        let cur = slot.cursor?;
        if let Mode::Work {
            kind,
            since,
            period,
        } = mode
        {
            let t = cs.transition(cur.trans)?;
            let step = t.steps.iter().find(|s| s.len > 0)?;
            let s = stretched_sample(
                CycleRange {
                    start: step.start,
                    len: step.len,
                },
                self.clock - since,
                period,
                kind,
                slot.id,
            );
            return Some(aclplay::Sample {
                trans: cur.trans,
                start: s.start,
                len: s.len,
                phase: s.phase,
            });
        }
        if matches!(mode, Mode::Attack { .. }) {
            let elapsed = if let Some(prep) = slot.preparation {
                let fraction = (f32::from(prep.total.saturating_sub(prep.remaining))
                    + ((self.clock - prep.at) / TICK_SECS).clamp(0.0, 1.0))
                    / f32::from(prep.total);
                let frames = cs.transition(cur.trans)?.frames;
                fraction.clamp(0.0, 1.0) * frames as f32 * slot.acl_frame_secs
            } else {
                self.clock - cur.since + slot.strike_offset
            };
            let mut sample = cs.sample_once(&cur, elapsed, slot.acl_frame_secs)?;
            let end = sample.len.saturating_sub(1) as f32;
            match slot.volley {
                Volley::Prepare(offset) => {
                    sample.phase = volley_phase(offset, sample.phase, 0., end)
                }
                Volley::Recoil(offset) | Volley::Musketeer(offset) => {
                    // Защищаем первые три кадра выстрела и последнюю позу.
                    sample.phase = volley_phase(offset, sample.phase, 3., end);
                    // У musketeer.oss растягиваем возврат за счёт части
                    // неподвижной выдержки на кадрах 117…124.
                    if matches!(slot.volley, Volley::Musketeer(_))
                        && sample.phase > 7.
                        && sample.phase < end
                    {
                        let delay = (sample.phase - 7.) * (4. / 15.);
                        sample.phase -= delay.min((end - sample.phase) * (4. / 3.));
                    }
                }
                _ => {}
            }
            Some(sample)
        } else {
            let elapsed = self.clock - cur.since;
            if let Volley::Raise {
                duration: raise_secs,
                offset,
            } = slot.volley
            {
                let t = cs.transition(cur.trans)?;
                let duration = t.frames as f32 * slot.acl_frame_secs;
                if elapsed < raise_secs {
                    let mut sample =
                        cs.sample_once(&cur, elapsed * duration / raise_secs, slot.acl_frame_secs)?;
                    sample.phase = volley_phase(offset, sample.phase, 0., (sample.len - 1) as f32);
                    return Some(sample);
                }
                return cs.sample(&cur, elapsed - raise_secs + duration, slot.acl_frame_secs);
            }
            cs.sample(&cur, elapsed, slot.acl_frame_secs)
        }
    }

    /// Инструмент ИЛИ НОША в руке крестьянина для слота `i`: номер варианта
    /// дочернего меша ([`TOOL_HAMMER`] и соседи) или None — объект СКРЫТ.
    ///
    /// Таблица — `_unit_ManagePeasantAttach` (`unit.script:6991-7012`), и она
    /// смотрит на ИМЯ АНИМАЦИИ целиком, а не только на вид работы:
    ///
    /// * `workfood → hoe`, `workwood → axe`, `workstone → pick`,
    ///   `construct → hammer`, `attack0 → axe`;
    /// * `walkfood`/`idlefood → bag`, `walkwood`/`idlewood → lumber`,
    ///   `walkstone`/`idlestone → cart` — **ноша видна и вне работы**;
    /// * голые `walk`, `idle`, `death` и всё прочее — `bVisible := False`.
    ///
    /// Ключ — ИМЯ ТОГО ЦИКЛА, КОТОРЫЙ ИГРАЕТСЯ ([`Animator::played`]), а не
    /// вид ноши: `_unit_ManagePeasantAttach(hnd, anim)` получает уже
    /// выбранную строку (`u/ontagstates.inc:533-534`). Поэтому бревно в руке
    /// не может разойтись с телом, которое его несёт: нет клипа `walkwood` —
    /// играется пустой `walk`, и ребёнок скрыт. Классы без набора
    /// инструментов (все, кроме крестьянина) вариантных частей не имеют, и
    /// значение просто некуда применить.
    pub fn tool(&self, i: usize, class: u16) -> Option<u32> {
        // ACL-машина жива — играет ЕЁ состояние, и имя берётся у неё: клип
        // мог деградировать (`walkwood` объявлен, а у объекта дыра), и тогда
        // ноша обязана исчезнуть вместе с ним ([`ClassStates::enter`]).
        let slot = self.slots.get(i).copied().flatten()?;
        if slot.cursor.is_some() {
            if let Some(name) = slot
                .state
                .and_then(|st| self.states(class).and_then(|cs| cs.name_of(st)))
            {
                return tool_of_name(name);
            }
        }
        self.played(i, class)?.tool()
    }

    /// Какой цикл слот `i` играет прямо сейчас ([`Played`]) — None у класса
    /// без таблицы циклов. Это ВЫБОР ПО ИМЕНИ (`.aaf`), тот самый, что
    /// работает у классов без ACL-контроллера («цикл по имени») и когда
    /// состояние ACL оказалось дырой.
    ///
    /// Ветка ноши стоит между работой и стойкой ровно там, где она стоит у
    /// оригинала: действие (`work*`/`construct`/`attack*`, `:290`) → ноша
    /// (`walk*`/`idle*` по ресурсу, `:367`) → тег оружия (`:396`) —
    /// `u/ontagstates.inc`. Клипа ноши у класса нет — значит и «ноши» нет:
    /// играется пустой `walk`/`idle`, как в `else anim := gc_anim_walk`
    /// (`:506-508`).
    pub fn played(&self, i: usize, class: u16) -> Option<Played> {
        let cc = self.class(class)?;
        let (mode, _, _, carried) = self.slot_state(i);
        Some(match mode {
            Mode::Work { kind, .. } => Played::Work(kind),
            Mode::Attack { .. } => Played::Attack,
            Mode::Walk => match carried.filter(|_| cc.carry_walk(carried).is_some()) {
                Some(r) => Played::WalkCarry(r),
                None => Played::Walk,
            },
            Mode::Idle => match carried.filter(|_| cc.carry_idle(carried).is_some()) {
                Some(r) => Played::IdleCarry(r),
                None => Played::Idle,
            },
        })
    }

    /// Сэмпл трупа: death-цикл один раз по возрасту, вариант — от сида
    /// ([`death_seed`] от `UnitId` погибшего); нет death-циклов — замирание на
    /// первом кадре idle.
    ///
    /// Темп падения у каждого трупа свой ([`death_factor`], диапазон
    /// [0.7, 1.3) от того же сида) — оригинал разводит их случайным
    /// множителем именно затем, чтобы залп не валил шеренгу одним движением
    /// (`ontagstates.inc:599`).
    pub fn death_sample(&self, class: u16, seed: u64, age_secs: f32) -> Option<CycleSample> {
        let cc = self.class(class)?;
        if cc.deaths.is_empty() {
            return Some(CycleSample {
                start: cc.idle.start,
                len: 1,
                phase: 0.0,
            });
        }
        let d = cc.deaths[(seed % cc.deaths.len() as u64) as usize];
        let frames = aclplay::frame_phase(age_secs, self.death_frame_secs(class, cc, seed));
        Some(once_at_phase(d, frames))
    }
}

/// Same row selection and interpolation as the VAT vertex shader.
fn sample_muzzle(track: &[[f32; 3]], sample: CycleSample) -> Option<[f32; 3]> {
    let len = sample.len.max(1);
    let row = (sample.phase.floor() as u32).min(len - 1);
    let fraction = (sample.phase - row as f32).clamp(0.0, 1.0);
    let a = track.get((sample.start + row) as usize)?;
    let b = track.get((sample.start + (row + 1) % len) as usize)?;
    Some(std::array::from_fn(|i| a[i] + (b[i] - a[i]) * fraction))
}

fn loop_sample(r: CycleRange, fps: f32, clock: f32, offset01: f32) -> CycleSample {
    let len = r.len.max(1) as f32;
    let phase = (clock * fps + offset01 * len).rem_euclid(len);
    CycleSample {
        start: r.start,
        len: r.len.max(1),
        phase,
    }
}

fn once_sample(r: CycleRange, fps: f32, elapsed_secs: f32) -> CycleSample {
    once_at_phase(r, elapsed_secs.max(0.0) * fps)
}

fn once_at_phase(r: CycleRange, frames: f32) -> CycleSample {
    let len = r.len.max(1) as f32;
    let phase = frames.min(len - 1.0);
    CycleSample {
        start: r.start,
        len: r.len.max(1),
        phase,
    }
}

/// Цикл, РАСТЯНУТЫЙ на период удара: за `period` секунд фаза проходит цикл
/// ровно один раз, то есть последний кадр приходится на удар. Собственный fps
/// модели здесь не при чём — темп задаёт сим (см. [`Mode::Work`]).
/// Период кончился, а удара нет — держим конец цикла, а не начинаем второй.
fn stretched_sample(
    r: CycleRange,
    elapsed_secs: f32,
    period: f32,
    kind: WorkKind,
    id: UnitId,
) -> CycleSample {
    let len = r.len.max(1);
    let u = if period > 1e-4 {
        (elapsed_secs.max(0.0) / period).clamp(0.0, 1.0)
    } else {
        0.0
    };
    // M4-build-queue §9. Разводим позы строителей внутри маха. У начала
    // и конца поправка нулевая, выборка тела и инструмента общая.
    let u = if kind == WorkKind::Construct {
        u + phase_offset(id) * u * (1.0 - u)
    } else {
        u
    };
    // Верхний край (u = 1) — это уже начало следующего цикла, поэтому фаза
    // прижимается изнутри: сэмпл остаётся в [0, len).
    let phase = (u * len as f32).min(len as f32 - 1e-3);
    CycleSample {
        start: r.start,
        len,
        phase,
    }
}

/// Период цикла работы в момент входа в неё.
///
/// **Стройка**: число даёт ЯДРО. `work_beat` у стройки — это `Build::cooldown`,
/// «сколько 1/16 тика осталось до удара», и в момент входа он равен полному
/// периоду (`construction.rs`: при посадке на точку ставится `HIT_PERIOD_16`).
/// Клиент своей копии периода не держит: изменится число в ядре — мах поедет
/// за ним сам.
///
/// **Добыча**: обратного отсчёта нет (`Gather::hits` монотонен), поэтому
/// стартуем с натуральной длины цикла и уточняем по первому же удару.
fn entry_period(v: &UnitView, natural: f32) -> f32 {
    match v.work {
        WorkKind::Construct => beat_period(v.work_beat).max(TICK_SECS),
        _ => natural,
    }
}

/// Период на очередном ударе: у стройки — максимум увиденного счётчика (после
/// удара он равен периоду минус остаток прошлого тика, поэтому именно
/// максимум), у добычи — измеренный интервал между ударами, зажатый вокруг
/// натуральной длины, чтобы спайк кадра не растянул мах на секунды.
fn hit_period(v: &UnitView, prev: f32, measured: f32, natural: f32) -> f32 {
    match v.work {
        WorkKind::Construct => beat_period(v.work_beat).max(prev).max(TICK_SECS),
        _ => measured.clamp(natural * 0.25, natural * 4.0),
    }
}

/// Счётчик в 1/16 тика → секунды.
fn beat_period(beat_16: u16) -> f32 {
    beat_16 as f32 / 16.0 * TICK_SECS
}

#[cfg(test)]
mod volley;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn muzzle_track_samples_the_same_rows_as_vat() {
        let track = [[0., 0., 0.], [1., 1., 1.], [3., 5., 7.]];
        let sample = CycleSample {
            start: 1,
            len: 2,
            phase: 0.5,
        };
        assert_eq!(sample_muzzle(&track, sample), Some([2., 3., 4.]));
        assert_eq!(
            sample_muzzle(
                &track,
                CycleSample {
                    phase: 1.0,
                    ..sample
                }
            ),
            Some(track[2])
        );
        assert_eq!(
            sample_muzzle(
                &track,
                CycleSample {
                    phase: 1.5,
                    ..sample
                }
            ),
            Some([2., 3., 4.])
        );
    }

    fn cyc(name: &str, start: u32, end: u32) -> AnimCycle {
        AnimCycle {
            name: name.into(),
            start,
            end,
            kind: "morph".into(),
        }
    }

    fn pikeman_like() -> Vec<AnimCycle> {
        vec![
            cyc("walk", 1, 24),
            cyc("attack0", 32, 46),
            cyc("death", 80, 134),
            cyc("idle", 209, 258),
            cyc("idle0", 260, 309),
        ]
    }

    /// Пикинёр целиком: у него есть и `idle0`, и `walk0`
    /// (`data/animations/aaf/pikeman.aaf`).
    fn pikeman_ready() -> Vec<AnimCycle> {
        vec![
            cyc("walk", 1, 24),
            cyc("walk0", 26, 49),
            cyc("attack0", 51, 65),
            cyc("death", 80, 134),
            cyc("idle", 209, 258),
            cyc("idle0", 260, 309),
        ]
    }

    /// Четвёртый параметр — `strike_seq` (N-C136 круг 2): рост/смена значения
    /// = удар состоялся (`combat::shoot`/`combat::shoot_point`); `cooldown`
    /// растёт и без удара (штрафные паузы), поэтому детект по нему больше не
    /// идёт и тестам сам по себе не нужен.
    fn uv(index: u32, x: f32, y: f32, strike_seq: u16) -> UnitView {
        UnitView {
            naval: Default::default(),
            facing: (0.0, -1.0),
            id: UnitId {
                index,
                generation: 0,
            },
            alive: true,
            owner: 0,
            class: 0,
            squad: None,
            stand_ground: false,
            search_enemy: true,
            x,
            y,
            radius: 0.2,
            pick_box: crate::logic::pick::HitBox::UNIT,
            hp_frac: 1.0,
            ranged: false,
            cooldown: 0,
            strike_seq,
            attack_state: None,
            clip_ticks: 0,
            clip_after_strike: false,
            prev_weapon_tag: None,
            weapon_ready: false,
            direct_attack: false,
            hidden: false,
            birth: false,
            stance: sim::Stance::Normal,
            guarding: false,
            walking: false,
            carry: sim::Carry::NONE,
            weapon_slot: 0,
            work: crate::logic::WorkKind::None,
            work_beat: 0,
            work_face: None,
            idle: false,
        }
    }

    fn animator_with(cycles: Vec<AnimCycle>, frames: u32) -> Animator {
        animator_walking(cycles, frames, WALK_FACTOR_DEFAULT)
    }

    #[test]
    fn blend_walk_is_not_recaptured_and_ordinary_idle_and_attack_reset_it() {
        let mut a = animator_walking(pikeman_like(), 310, 1.0);
        let idle = uv(0, 0., 0., 0);
        let walk = uv(0, 1., 0., 0);
        let step = uv(0, 2., 0., 0);
        a.resync(&[idle]);
        a.on_tick(&[idle], &[walk]);
        let p = a.pose(0, 0).unwrap();
        assert_eq!(p.current.start, 1);
        assert_eq!(p.previous, Some((209, 210, 1.0)));
        a.advance(3.5 / 30.);
        a.on_tick(&[walk], &[step]);
        let p = a.pose(0, 0).unwrap();
        assert_eq!(p.previous, Some((212, 213, 0.5625)));
        assert_eq!(p.current, a.sample(0, 0).unwrap());
        a.on_tick(&[step], &[step]);
        assert!(a.pose(0, 0).unwrap().previous.is_none());
        a.on_tick(&[step], &[walk]);
        assert!(a.pose(0, 0).unwrap().previous.is_some());
        a.on_tick(&[walk], &[uv(0, 1., 0., 1)]);
        assert!(a.pose(0, 0).unwrap().previous.is_none());
        assert_eq!(a.take_hits().len(), 1);
    }

    #[test]
    fn blend_acl_prepare_is_capped_by_the_new_clip() {
        let mut a = animator_walking(pikeman_like(), 700, 1.);
        a.install_states(0, aclplay::tests::fixture());
        let idle = uv(0, 0., 0., 0);
        a.on_tick(&[], &[idle]);
        a.on_tick(&[idle], &[uv(0, 1., 0., 0)]);
        assert_eq!(a.pose(0, 0).unwrap().current.start, 300);
        a.advance(0.0495);
        let (_, _, w) = a.pose(0, 0).unwrap().previous.unwrap();
        assert!((w - 0.5).abs() < 1e-5);
        a.advance(0.051);
        assert!(a.pose(0, 0).unwrap().previous.is_none());
    }

    /// Установленные данные нужны только для эксперимента с настоящим актёром.
    #[test]
    #[ignore = "требует установленную игру"]
    fn installed_hussar_keeps_gallop_phase_and_skips_missing_stance() {
        let dir = importer::find_game_dir(None).unwrap();
        let binding = importer::acl::AnimBinder::load(&dir);
        for sid in ["hussar", "hussarhun"] {
            let actor = binding.object(sid).unwrap();
            let (states, _) = aclplay::ClassStates::compile(&actor);
            let model = &importer::load_unit_parts(&dir, sid).unwrap()[0].model;
            let (cc, _) = resolve_cycles(sid, &model.cycles, model.frame_count() as u32, model.fps);
            let walk = cc.walk;
            let mut a = Animator::new();
            a.install_class(0, cc);
            a.install_states(0, states);
            let mut u = uv(0, 0., 0., 0);
            u.weapon_ready = true;
            a.on_tick(&[], &[u]);
            assert_eq!(
                a.slots[0].unwrap().state,
                a.states(0).unwrap().state("idle")
            );
            let mut phase = None::<f32>;
            for _ in 0..48 {
                let prev = u;
                u.x += 0.18;
                u.weapon_ready = !u.weapon_ready;
                a.advance(0.033);
                a.on_tick(&[prev], &[u]);
                let p = a.pose(0, 0).unwrap().current;
                assert_eq!((p.start, p.len), (walk.start, walk.len));
                if let Some(old) = phase {
                    assert!(((p.phase - old).rem_euclid(p.len as f32) - 1.).abs() < 0.001);
                }
                phase = Some(p.phase);
            }
            let prev = u;
            u.strike_seq += 1;
            a.on_tick(&[prev], &[u]);
            a.advance(2.);
            a.on_tick(&[u], &[u]);
            assert!(a.pose(0, 0).unwrap().current.len > 2, "{sid}");
        }
    }

    #[test]
    #[ignore = "требует установленную игру"]
    fn installed_drummer_stops_walking_after_arrival() {
        let dir = importer::find_game_dir(None).unwrap();
        let binding = importer::acl::AnimBinder::load(&dir);
        for sid in ["drummer", "drummer18", "drummerrus", "drummertur"] {
            let actor = binding.object(sid).unwrap();
            let (states, _) = aclplay::ClassStates::compile(&actor);
            let model = &importer::load_unit_parts(&dir, sid).unwrap()[0].model;
            let (cc, _) = resolve_cycles(sid, &model.cycles, model.frame_count() as u32, model.fps);
            let idle = cc.idle;
            let mut a = Animator::new();
            a.install_class(0, cc);
            a.install_states(0, states);
            for ready in [false, true] {
                let mut unit = uv(0, 1., 0., 0);
                unit.weapon_ready = ready;
                a.on_tick(&[uv(0, 0., 0., 0)], &[unit]);
                assert_eq!(a.played(0, 0), Some(Played::Walk));
                for _ in 0..80 {
                    a.advance(0.05);
                    a.on_tick(&[unit], &[unit]);
                    let pose = a.pose(0, 0).unwrap().current;
                    assert_eq!(
                        (pose.start, pose.len),
                        (idle.start, idle.len),
                        "{sid} {ready}"
                    );
                }
            }
        }
    }

    #[test]
    #[ignore = "требует установленную игру и extracted/units.ron"]
    fn blend_installed_pikeman_uses_actor_time_and_absolute_vat_rows() {
        let dir = importer::find_game_dir(None).unwrap();
        let binding = importer::acl::AnimBinder::load(&dir);
        let actor = binding.object("pikeman").unwrap();
        let (states, _) = aclplay::ClassStates::compile(&actor);
        let model = &importer::load_unit_parts(&dir, "pikeman").unwrap()[0].model;
        let db = sim::classgen::SpecDb::load(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extracted/units.ron"),
        )
        .unwrap();
        let factor = walk_factors(&db)["pikeman"];
        let frames = model.frame_count() as u32;
        let (mut cc, _) = resolve_cycles("pikeman", &model.cycles, frames, model.fps);
        cc.walk_factor = factor;
        let mut a = Animator::new();
        assert_eq!(states.interval_ms, 33);
        let walk_dt = states.frame_secs(factor);
        let idle = uv(0, 0., 0., 0);
        let death_dt = states.frame_secs(death_factor(death_seed(idle.id)));
        a.install_class(0, cc);
        a.install_states(0, states);
        a.on_tick(&[], &[idle]);
        a.on_tick(&[idle], &[uv(0, 1., 0., 0)]);
        let at_start = a.pose(0, 0).unwrap();
        assert_eq!(at_start.previous.unwrap().2, 1.);
        assert_eq!(walk_dt, 0.026);
        for i in [1, 7, 8] {
            a.clock = i as f32 * walk_dt;
            let pose = a.pose(0, 0).unwrap();
            assert_eq!(pose.current.phase, i as f32);
            let first = at_start.previous.unwrap().0 + i;
            assert_eq!(
                pose.previous,
                (i < 8).then_some((first, first + 1, (8 - i) as f32 / 8.))
            );
        }
        a.clock = 0.;
        a.advance(3.5 * walk_dt);
        let walking = a.pose(0, 0).unwrap();
        let (q, q1, w) = walking.previous.unwrap();
        assert_eq!(q, at_start.previous.unwrap().0 + 3);
        assert!(q1 < frames && walking.current.start + walking.current.len <= frames);
        assert!((walking.current.phase - 3.5).abs() < 1e-5);
        assert!((w - 0.5625).abs() < 1e-5);
        let mut interp = crate::logic::interp::Interp::new();
        interp.resync(vec![idle]);
        interp.push(vec![]);
        let corpse = &mut interp.corpses[0];
        a.resync(&[idle]);
        a.begin_death(corpse, false);
        corpse.age = 3.5 * death_dt;
        let death = a.death_pose(corpse).unwrap();
        assert!((death.current.phase - 3.5).abs() < 1e-5);
        assert!((death.previous.unwrap().2 - 0.5625).abs() < 1e-5);
        println!(
            "frames={frames} factor={factor} walk={walk_dt} death={death_dt} start={at_start:?} mid={walking:?} death={death:?}"
        );
    }

    #[test]
    fn blend_work_does_not_leak_across_a_generation_or_resync() {
        let mut a = animator_with(peasant_like(), 500);
        let idle = uv(0, 0., 0., 0);
        let work = worker(0, WorkKind::Construct, 10);
        a.resync(&[idle]);
        a.on_tick(&[idle], &[work]);
        assert_eq!(a.pose(0, 0).unwrap().previous.unwrap().0, 64);
        let mut replacement = work;
        replacement.id.generation += 1;
        a.on_tick(&[work], &[replacement]);
        assert!(a.pose(0, 0).unwrap().previous.is_none());
        a.resync(&[idle]);
        assert!(a.pose(0, 0).unwrap().previous.is_none());
    }

    #[test]
    fn blend_death_uses_rounded_interval_for_both_poses() {
        let mut a = animator_with(pikeman_like(), 310);
        a.install_states(0, aclplay::tests::fixture());
        let units = (0..4).map(|id| uv(id, 0., 0., 0)).collect::<Vec<_>>();
        let mut interp = crate::logic::interp::Interp::new();
        interp.resync(units.clone());
        a.resync(&units);
        // Для index=3 начальный сдвиг оставляет лишь семь кадров до конца
        // idle. Переходим через край петли для проверки полного окна 8.
        a.advance(8. / 30.);
        interp.push(units[..3].to_vec());
        let corpse = &mut interp.corpses[0];
        assert_eq!(
            corpse.id,
            UnitId {
                index: 3,
                generation: 0
            }
        );
        assert!((death_factor(corpse.seed) - 0.8166814).abs() < 1e-6);
        // 0x00568baf–0x00568bc7: Round(33 / 0,8166814) = 40 мс.
        assert_eq!(
            a.death_frame_secs(0, a.class(0).unwrap(), corpse.seed),
            0.040
        );
        a.begin_death(corpse, false);
        let q0 = a.death_pose(corpse).unwrap().previous.unwrap().0;
        for i in 1..=8 {
            corpse.age = i as f32 * 0.040;
            let pose = a.death_pose(corpse).unwrap();
            assert_eq!(pose.current.phase, i as f32);
            assert_eq!(
                pose.previous,
                (i < 8).then_some((q0 + i, q0 + i + 1, (8 - i) as f32 / 8.))
            );
        }
    }

    #[test]
    fn blend_death_is_owned_by_the_corpse_and_excludes_artillery() {
        let mut a = animator_with(pikeman_like(), 310);
        let idle = uv(0, 0., 0., 0);
        let mut interp = crate::logic::interp::Interp::new();
        interp.resync(vec![idle]);
        a.resync(&[idle]);
        let mut replacement = idle;
        replacement.id.generation += 1;
        interp.push(vec![replacement]);
        let corpse = &mut interp.corpses[0];
        a.begin_death(corpse, true);
        assert!(a.death_pose(corpse).unwrap().previous.is_none());
        a.begin_death(corpse, false);
        a.on_tick(&[idle], &[replacement]);
        assert_eq!(
            a.death_pose(corpse).unwrap().previous,
            Some((209, 210, 1.0))
        );
        assert!(a.pose(0, 0).unwrap().previous.is_none());
        corpse.age = 1.;
        assert!(a.death_pose(corpse).unwrap().previous.is_none());
    }

    /// Сидящий внутри здания анимационного слота не держит — его не
    /// рисуют; на выходе слот собирается заново и выборка возвращается.
    #[test]
    fn a_unit_inside_a_building_holds_no_animation_slot() {
        let mut a = animator_with(peasant_like(), 483);
        // Ноша в руках видна в слоте — по ней и смотрим, жив ли слот.
        let u = carrier(0, sim::economy::RES_WOOD);
        a.on_tick(&[], &[u]);
        assert_eq!(a.tool(0, 0), Some(TOOL_LUMBER), "снаружи слот занят");

        let mut hid = u;
        hid.hidden = true;
        a.on_tick(&[u], &[hid]);
        assert_eq!(a.tool(0, 0), None, "в здании слот освобождён");
        assert!(a.take_hits().is_empty(), "и ударов изнутри нет");

        let mut out = u;
        out.x = 2.0;
        a.on_tick(&[hid], &[out]);
        assert_eq!(
            a.tool(0, 0),
            Some(TOOL_LUMBER),
            "после выхода слот вернулся"
        );
    }

    /// Тот же аниматор, но с заданным темпом ходьбы класса.
    fn animator_walking(cycles: Vec<AnimCycle>, frames: u32, walk_factor: f32) -> Animator {
        let mut a = Animator::new();
        let (mut cc, _) = resolve_cycles("test", &cycles, frames, 30);
        cc.walk_factor = walk_factor;
        a.install_class(0, cc);
        a
    }

    /// Крестьянин ЦЕЛИКОМ — все 18 строк `data/animations/aaf/peaaus.aaf`,
    /// числа перенесены из файла игры один в один (сверено 2026-09-03).
    /// У него нет `walk0`, а `idle0` — АЛИАС обычного `idle` (64..113), то
    /// есть боевой стойки у крестьянина нет; зато есть три рабочих цикла,
    /// шесть циклов ноши и три мёртвых (`reaction`, `prepare0`,
    /// `unprepare0`), которых не играет и сам оригинал
    /// (`anim-binding-plan.md` §6).
    fn peasant_like() -> Vec<AnimCycle> {
        vec![
            cyc("idle", 64, 113),
            cyc("idle0", 64, 113),
            cyc("walk", 1, 20),
            cyc("death", 115, 149),
            cyc("attack0", 237, 254),
            cyc("workfood", 278, 299),
            cyc("workwood", 237, 254),
            cyc("workstone", 217, 234),
            cyc("idlefood", 405, 454),
            cyc("idlewood", 354, 403),
            cyc("idlestone", 303, 352),
            cyc("walkfood", 257, 276),
            cyc("walkwood", 22, 41),
            cyc("walkstone", 43, 62),
            cyc("construct", 186, 198),
            cyc("reaction", 456, 481),
            cyc("prepare0", 64, 65),
            cyc("unprepare0", 64, 65),
        ]
    }

    /// Крестьянин с ношей: вид ресурса в руках и его количество.
    fn carrier(index: u32, kind: u8) -> UnitView {
        carrier_at(index, Some(kind), 0.0)
    }

    /// Он же в точке `x` — чтобы отличить ходьбу от стояния; `None` —
    /// порожний (`resamount = 0`, `settagstates.inc:123`).
    fn carrier_at(index: u32, kind: Option<u8>, x: f32) -> UnitView {
        let mut v = uv(index, x, 0.0, 0);
        v.carry = sim::Carry {
            kind,
            amount: kind.map_or(0, |_| 3),
        };
        v
    }

    /// Крестьянин на работе: вид работы и её счётчик.
    fn worker(index: u32, work: WorkKind, beat: u16) -> UnitView {
        let mut v = uv(index, 0.0, 0.0, 0);
        v.work = work;
        v.work_beat = beat;
        v
    }

    /// Период удара молотком, который ядро отдаёт клиенту счётчиком
    /// `Build::cooldown` (137/16 тика = 0.428125 с при 20 Гц).
    ///
    /// Здесь это ФИКСТУРА, а не источник правды: клиент своей копии числа не
    /// держит и читает `Build::cooldown` (`entry_period`). Держим её равной
    /// ядру только чтобы тесты считали по тем же секундам, что игрок видит.
    const HIT_PERIOD_16: u16 = 137;
    const HIT_SECS: f32 = HIT_PERIOD_16 as f32 / 16.0 / sim::TICK_RATE as f32;

    #[test]
    fn resolve_picks_exact_names() {
        let (cc, warns) = resolve_cycles("pikeman", &pikeman_like(), 312, 30);
        assert_eq!(
            cc.idle,
            CycleRange {
                start: 209,
                len: 50
            }
        );
        assert_eq!(cc.walk, CycleRange { start: 1, len: 24 });
        assert_eq!(cc.attack, Some(CycleRange { start: 32, len: 15 }));
        assert_eq!(cc.deaths, vec![CycleRange { start: 80, len: 55 }]);
        assert!(warns.is_empty(), "{warns:?}");
    }

    #[test]
    fn resolve_musketeer_attack1_and_death_variants() {
        // У мушкетёра выстрел — attack1 (attack0 нет), смертей три.
        let cycles = vec![
            cyc("walk", 1, 24),
            cyc("attack1", 99, 124),
            cyc("idle", 153, 202),
            cyc("death", 433, 495),
            cyc("death1", 498, 559),
            cyc("death0", 564, 628),
        ];
        let (cc, _) = resolve_cycles("musketeer", &cycles, 630, 30);
        assert_eq!(cc.attack, Some(CycleRange { start: 99, len: 26 }));
        assert_eq!(cc.deaths.len(), 3, "death/death1/death0 в порядке файла");
        assert_eq!(
            cc.deaths[1],
            CycleRange {
                start: 498,
                len: 62
            }
        );
    }

    #[test]
    fn resolve_skips_attackpause_as_attack() {
        // attackpause0 (officer) — не атака; берётся attackmisc.
        let cycles = vec![
            cyc("idle", 0, 9),
            cyc("attackpause0", 10, 19),
            cyc("attackmisc", 20, 29),
        ];
        let (cc, _) = resolve_cycles("officer", &cycles, 30, 30);
        assert_eq!(cc.attack, Some(CycleRange { start: 20, len: 10 }));
    }

    #[test]
    fn resolve_fallbacks_warn_once_paths() {
        // drummer: нет attack — предупреждение, атака None.
        let cycles = vec![
            cyc("idle", 81, 131),
            cyc("walk", 1, 24),
            cyc("death", 26, 80),
        ];
        let (cc, warns) = resolve_cycles("drummer", &cycles, 133, 30);
        assert_eq!(cc.attack, None);
        // Два предупреждения: нет attack и нет боевой стойки idle0/walk0.
        assert_eq!(warns.len(), 2, "{warns:?}");

        // Пустой .aaf: idle = все кадры, walk = idle, всё с предупреждениями.
        let (cc, warns) = resolve_cycles("husk", &[], 42, 30);
        assert_eq!(cc.idle, CycleRange { start: 0, len: 42 });
        assert_eq!(cc.walk, cc.idle);
        assert!(warns.len() >= 3);

        // Цикл за пределами кадров модели отбрасывается.
        let (cc, warns) = resolve_cycles("bad", &[cyc("idle", 10, 99)], 50, 30);
        assert_eq!(cc.idle.start, 0, "битый idle заменён фолбэком");
        assert!(warns.iter().any(|w| w.contains("вне модели")));
    }

    #[test]
    fn stand_walk_by_position_delta() {
        let mut a = animator_with(pikeman_like(), 312);
        a.resync(&[uv(0, 0.0, 0.0, 0)]);
        a.advance(0.1);
        let s = a.sample(0, 0).unwrap();
        assert_eq!(s.start, 209, "стоя — idle");

        a.on_tick(&[uv(0, 0.0, 0.0, 0)], &[uv(0, 0.5, 0.0, 0)]);
        assert_eq!(a.sample(0, 0).unwrap().start, 1, "движется — walk");

        a.on_tick(&[uv(0, 0.5, 0.0, 0)], &[uv(0, 0.5, 0.0, 0)]);
        assert_eq!(a.sample(0, 0).unwrap().start, 209, "встал — снова idle");
    }

    /// «Оружие в руках» (attack-move, атака) переводит стойку в idle0/walk0
    /// (`unit.script:10935-10940`), обычный Move возвращает походную.
    #[test]
    fn weapon_ready_switches_to_combat_stance() {
        let mut a = animator_with(pikeman_ready(), 312);
        let mut ready = uv(0, 0.0, 0.0, 0);
        ready.weapon_ready = true;
        a.resync(&[ready]);
        assert_eq!(a.sample(0, 0).unwrap().start, 260, "стоя с оружием — idle0");

        let mut moved = uv(0, 0.5, 0.0, 0);
        moved.weapon_ready = true;
        a.on_tick(&[ready], &[moved]);
        assert_eq!(a.sample(0, 0).unwrap().start, 26, "идёт с оружием — walk0");

        // Приказ сменился на обычный Move — ядро сбросило тег, стойка походная.
        let plain = uv(0, 1.0, 0.0, 0);
        a.on_tick(&[moved], &[plain]);
        assert_eq!(a.sample(0, 0).unwrap().start, 1, "без тега — обычный walk");
        a.on_tick(&[plain], &[uv(0, 1.0, 0.0, 0)]);
        assert_eq!(a.sample(0, 0).unwrap().start, 209, "и обычный idle");
    }

    /// Нет `walk0` в `.aaf` (конница, лучники, офицеры, крестьяне) — боевая
    /// ходьба деградирует в обычную, а `idle0` при этом работает.
    #[test]
    fn missing_walk0_degrades_to_walk() {
        let cycles = vec![
            cyc("walk", 1, 24),
            cyc("idle", 100, 149),
            cyc("idle0", 150, 199),
        ];
        let (cc, warns) = resolve_cycles("dragoon", &cycles, 200, 30);
        assert_eq!(
            cc.idle_ready,
            Some(CycleRange {
                start: 150,
                len: 50
            })
        );
        assert_eq!(cc.walk_ready, None);
        assert_eq!(
            cc.walk_for(None, true),
            cc.walk,
            "walk0 нет — идём обычным walk"
        );
        assert_eq!(
            cc.idle_for(None, true),
            CycleRange {
                start: 150,
                len: 50
            }
        );
        assert!(
            !warns.iter().any(|w| w.contains("боевая стойка")),
            "idle0 есть — предупреждения быть не должно: {warns:?}"
        );

        // Ни того, ни другого (барабанщик) — стойка не отличается, есть варн.
        let (cc, warns) =
            resolve_cycles("drummer", &[cyc("idle", 0, 9), cyc("walk", 10, 19)], 20, 30);
        assert_eq!(cc.idle_for(None, true), cc.idle);
        assert_eq!(cc.walk_for(None, true), cc.walk);
        assert!(
            warns.iter().any(|w| w.contains("боевая стойка")),
            "{warns:?}"
        );
    }

    /// `idle` найден префиксом из `idle0` (обычного idle в файле нет) — тогда
    /// боевая стойка не заводится: она совпала бы с походной.
    #[test]
    fn idle0_taken_as_idle_is_not_a_stance() {
        let (cc, _) = resolve_cycles("weird", &[cyc("idle0", 0, 9), cyc("walk", 10, 19)], 20, 30);
        assert_eq!(cc.idle, CycleRange { start: 0, len: 10 });
        assert_eq!(cc.idle_ready, None);
    }

    #[test]
    fn direct_approach_tracks_the_active_order_without_restarting_the_stride() {
        use sim::{Command, OrderRequest, Target, V2};

        let mut world = sim::World::new(1, sim::Map::open(64, 64), sim::scenario::m1_classes());
        let unit = world.spawn(0, 0, V2::from_int(8, 8));
        let enemy = world.spawn(1, 0, V2::from_int(40, 8));
        let target = Target::Unit(enemy);
        let attack = Command::Attack {
            units: vec![unit],
            target,
        };
        let mut a = animator_with(pikeman_ready(), 312);
        let mut prev = crate::logic::view_units(&world);
        let mut step = |world: &mut sim::World, command: &[Command]| {
            world.step(command);
            let curr = crate::logic::view_units(world);
            a.advance(TICK_SECS);
            a.on_tick_with_world(&prev, &curr, Some(world));
            assert!(a.take_hits().is_empty());
            prev = curr;
            a.sample(0, 0).unwrap()
        };
        let walk = Command::Move {
            units: vec![unit],
            goal: V2::from_int(16, 8),
            attack: false,
            dir: V2::ZERO,
        };
        step(&mut world, std::slice::from_ref(&walk));
        let queued = Command::Enqueue {
            units: vec![unit],
            order: OrderRequest::Attack { target },
        };
        assert_eq!(step(&mut world, &[queued]).start, 1);
        assert_eq!(world.units[0].queue.len(), 1);
        let first = step(&mut world, std::slice::from_ref(&attack));
        assert_eq!(first.start, 26);
        let repeat = step(&mut world, std::slice::from_ref(&attack));
        assert_eq!(repeat.start, 26);
        assert!(repeat.phase > first.phase);
        assert_eq!(
            step(&mut world, &[Command::Stop { units: vec![unit] }]).start,
            209
        );
        assert_eq!(step(&mut world, &[]).start, 209);
        assert_eq!(step(&mut world, std::slice::from_ref(&attack)).start, 26);
        assert_eq!(step(&mut world, &[walk]).start, 1);
        assert_eq!(step(&mut world, std::slice::from_ref(&attack)).start, 26);
        world.kill(enemy);
        assert_eq!(step(&mut world, &[]).start, 209);
        assert_eq!(step(&mut world, &[attack]).start, 209);
    }

    #[test]
    fn legacy_single_weapon_uses_unique_numbered_attack_and_sim_timing() {
        use importer::acl::{AclAction, AclEntry, AclOptions, ObjectAnim};
        let cycles = vec![
            cyc("idle", 0, 9),
            cyc("prepare0", 10, 19),
            cyc("prepare1", 20, 29),
            cyc("attack1", 30, 39),
            cyc("walk", 40, 49),
            cyc("walk0", 50, 59),
            cyc("idle1", 60, 69),
        ];
        let (resolved, _) = resolve_cycles("fixture", &cycles, 70, 30);
        assert_eq!(resolved.single_attack_slot, Some(1));
        let animation = |clip: &str| AclAction::Animation {
            clip: clip.into(),
            cycles: 1,
        };
        let entry = |from: &str, to: &str, items: Vec<AclAction>| AclEntry {
            from: from.into(),
            name: to.into(),
            cycles_list: true,
            options: AclOptions::default(),
            global: None,
            items,
        };
        let anim = ObjectAnim {
            sid: "fixture".into(),
            acl_lib: None,
            acl_file: None,
            aaf_lib: None,
            default_clip: None,
            interval_ms: 33,
            cycles,
            entries: vec![
                entry("idle", "idle", vec![animation("idle")]),
                entry("idle1", "idle1", vec![animation("idle1")]),
                entry("walk", "walk", vec![animation("walk")]),
                entry("walk0", "walk0", vec![animation("walk0")]),
                entry("walk1", "walk1", vec![animation("walk1")]),
                entry("idle", "attack0", vec![animation("prepare0")]),
                entry("attack0", "attack0", vec![animation("prepare0")]),
                entry("idle", "attack1", vec![animation("prepare1")]),
                entry(
                    "attack1",
                    "attack1",
                    vec![
                        AclAction::ExecuteState {
                            state: "OnAclAnimationReachedAttack".into(),
                        },
                        animation("attack1"),
                    ],
                ),
            ],
        };
        let (states, _) = aclplay::ClassStates::compile(&anim);
        let mut world = sim::World::new(1, sim::Map::open(8, 8), sim::scenario::m1_classes());
        let mut idle = uv(0, 0.0, 0.0, 0);
        idle.class = sim::scenario::CLASS_MUSKETEER;
        let class = idle.class;
        let mut prep = idle;
        prep.attack_state = Some(0);
        prep.clip_ticks = world.classes[class as usize].slot(0).unwrap().windup_ticks;
        let mut strike = prep;
        strike.strike_seq = 1;
        strike.clip_after_strike = true;
        for (legacy, bound_musket) in [(true, false), (false, false), (false, true)] {
            let mut animator = Animator::new();
            let mut cycles = resolved.clone();
            if bound_musket {
                // unit.script:771–775: SHOTMUSKET в единственном плотном
                // слоте 0 играет prepare1 и attack1 из фактической модели.
                cycles.musket_clip = Some((1, CycleRange { start: 30, len: 10 }));
                cycles.muzzle_track = Some((0..40).map(|row| [row as f32, 0., 0.]).collect());
            }
            animator.install_class(class, cycles);
            animator.install_states(class, states.clone());
            if !legacy {
                let wp = world.classes[class as usize].weapon.clone().unwrap();
                world.classes[class as usize].weapons = vec![wp];
            }
            animator.resync(&[idle]);
            let mut approach = idle;
            approach.direct_attack = true;
            approach.weapon_ready = true;
            animator.on_tick_with_world(&[idle], &[approach], Some(&world));
            assert_eq!(
                animator.sample(0, class).unwrap().start,
                if legacy || bound_musket { 60 } else { 0 }
            );
            let mut moving = approach;
            moving.x += 1.;
            animator.on_tick_with_world(&[approach], &[moving], Some(&world));
            assert_eq!(animator.sample(0, class).unwrap().start, 50);
            assert!(animator.take_hits().is_empty());
            if legacy || bound_musket {
                moving.direct_attack = false;
                let mut next = moving;
                next.x += 1.;
                animator.on_tick_with_world(&[moving], &[next], Some(&world));
                assert_eq!(animator.sample(0, class).unwrap().start, 40);
            }
            animator.resync(&[idle]);
            animator.on_tick_with_world(&[idle], &[prep], Some(&world));
            assert_eq!(
                animator.sample(0, class).unwrap().start,
                if legacy || bound_musket { 20 } else { 10 }
            );
            assert!(animator.take_hits().is_empty());
            animator.on_tick_with_world(&[prep], &[strike], Some(&world));
            assert_eq!(
                animator.sample(0, class).unwrap().start,
                if legacy || bound_musket { 30 } else { 10 }
            );
            let hits = animator.take_hits();
            assert_eq!(hits.len(), 1);
            assert_eq!(hits[0].weapon_slot, 0, "sim weapon index is unchanged");
            if bound_musket {
                assert_eq!(hits[0].muzzle_local, Some([30., 0., 0.]));
            }
        }
        let mut mixed = anim.cycles.clone();
        mixed.push(cyc("attack0", 10, 19));
        assert_eq!(
            resolve_cycles("mixed", &mixed, 70, 30).0.single_attack_slot,
            None
        );
        mixed.pop();
        mixed.push(cyc("attack0before", 10, 19));
        assert_eq!(
            resolve_cycles("mixed-split", &mixed, 70, 30)
                .0
                .single_attack_slot,
            None
        );
    }

    #[test]
    fn direct_attack_uses_musket_clip_only_for_the_firing_slot() {
        let mut cycles = pikeman_like();
        cycles.push(cyc("attack1", 99, 124));
        let (mut cc, _) = resolve_cycles("musketeer", &cycles, 312, 30);
        cc.musket_clip = Some((1, CycleRange { start: 99, len: 26 }));
        cc.muzzle_track = Some((0..312).map(|row| [row as f32, 0., 0.]).collect());
        let mut a = Animator::new();
        a.install_class(0, cc);
        let idle = uv(0, 0., 0., 0);
        let mut strike = uv(0, 0., 0., 1);
        strike.weapon_slot = 1;
        a.on_tick(&[idle], &[strike]);
        assert_eq!(a.sample(0, 0).unwrap().start, 99);
        assert_eq!(a.take_hits()[0].muzzle_local, Some([99., 0., 0.]));
        let mut melee = strike;
        melee.weapon_slot = 0;
        melee.strike_seq += 1;
        a.on_tick(&[strike], &[melee]);
        assert_eq!(a.sample(0, 0).unwrap().start, 32);
    }

    #[test]
    fn strike_freezes_the_muzzle_from_its_pose() {
        let mut a = animator_with(pikeman_like(), 312);
        let mut cycles = a.class(0).unwrap().clone();
        cycles.muzzle_track = Some((0..312).map(|row| [row as f32, 0., 0.]).collect());
        a.install_class(0, cycles);
        a.resync(&[uv(0, 0.0, 0.0, 0)]);
        a.on_tick(&[uv(0, 0.0, 0.0, 0)], &[uv(0, 0.0, 0.0, 1)]);
        assert_eq!(a.sample(0, 0).unwrap().start, 32);
        a.advance(0.2);
        let hit = a.take_hits().pop().unwrap();
        assert_eq!(hit.muzzle_local, Some([32., 0., 0.]));
    }

    #[test]
    fn strike_plays_attack_once_then_returns() {
        let mut a = animator_with(pikeman_like(), 312);
        a.resync(&[uv(0, 0.0, 0.0, 0)]);
        // strike_seq 0 → 1: удар случился в этот тик.
        a.on_tick(&[uv(0, 0.0, 0.0, 0)], &[uv(0, 0.0, 0.0, 1)]);
        let s = a.sample(0, 0).unwrap();
        assert_eq!((s.start, s.len), (32, 15));
        assert_eq!(s.phase, 0.0, "атака стартует с нуля");

        // The stationary tail continues without another strike.
        a.advance(0.2);
        a.on_tick(&[uv(0, 0.0, 0.0, 1)], &[uv(0, 0.0, 0.0, 1)]);
        let s = a.sample(0, 0).unwrap();
        assert_eq!(s.start, 32);
        assert!(
            (s.phase - 4.8).abs() < 0.01,
            "0.2 c × 30 × 0.8 = 4.8 кадра, got {}",
            s.phase
        );

        // Цикл кончился (15 кадров при 24 fps = 0.625 с — `IntervalFactor`
        // ДЕЛИТ такт, замах МЕДЛЕННЕЕ модели, а не быстрее) — вернулись к
        // состоянию. strike_seq по-прежнему не меняется.
        a.advance(0.45);
        a.on_tick(&[uv(0, 0.0, 0.0, 1)], &[uv(0, 0.0, 0.0, 1)]);
        assert_eq!(a.sample(0, 0).unwrap().start, 209, "после атаки — idle");

        // Several shown ticks can share one render clock. The new shot starts
        // its own pose, but actual movement on the next tick releases the tail.
        a.take_hits();
        a.on_tick(&[uv(0, 0.0, 0.0, 1)], &[uv(0, 0.0, 0.0, 2)]);
        assert_eq!(a.sample(0, 0).unwrap().start, 32);
        a.on_tick(&[uv(0, 0.0, 0.0, 2)], &[uv(0, 0.4, 0.0, 2)]);
        assert_eq!(a.sample(0, 0).unwrap().start, 1);
        assert_eq!(a.take_hits().len(), 1);
    }

    #[test]
    fn strike_restarts_running_attack() {
        let mut a = animator_with(pikeman_like(), 312);
        a.resync(&[uv(0, 0.0, 0.0, 0)]);
        a.on_tick(&[uv(0, 0.0, 0.0, 0)], &[uv(0, 0.0, 0.0, 1)]);
        a.advance(0.3);
        // Второй удар: strike_seq снова меняется (1 → 2), а не «растёт назад
        // к тому же числу» — сравнение на неравенство, не на «больше».
        a.on_tick(&[uv(0, 0.0, 0.0, 1)], &[uv(0, 0.0, 0.0, 2)]);
        let s = a.sample(0, 0).unwrap();
        assert_eq!(s.phase, 0.0, "новый удар перезапускает замах");
    }

    /// N-C136 круг 2: `cooldown` растёт БЕЗ выстрела в пяти ветках штрафа
    /// (`refuse_shot`/`attack_point` — свои или здание на линии огня,
    /// `enough_res_for_shot` — нехватка золота или боеприпаса,
    /// `capture::check_unit` — `blockshot`), все — `crate/sim/src/combat/
    /// fire.rs:210,427,569,576`, `crate/sim/src/capture.rs:405`. Детект удара
    /// идёт по `strike_seq`, который эти ветки не трогают вовсе — штрафная
    /// пауза не должна переигрывать замах.
    #[test]
    fn cooldown_penalty_without_strike_is_not_a_phantom_hit() {
        let mut a = animator_with(pikeman_like(), 312);
        a.resync(&[uv(0, 0.0, 0.0, 0)]);
        // Пример «свои на линии огня» (`refuse_shot`, `fire.rs:210`):
        // cooldown прыгает 0 → OBSTACLE_DELAY_TICKS, strike_seq на месте.
        let mut penalised = uv(0, 0.0, 0.0, 0);
        penalised.cooldown = 20;
        a.on_tick(&[uv(0, 0.0, 0.0, 0)], &[penalised]);
        assert_eq!(
            a.sample(0, 0).unwrap().start,
            209,
            "штрафная пауза без strike_seq — idle, не замах"
        );

        // Тот же кадр ещё раз, пауза тикает вниз своим чередом — по-прежнему
        // не удар.
        let mut penalised2 = penalised;
        penalised2.cooldown = 19;
        a.on_tick(&[penalised], &[penalised2]);
        assert_eq!(a.sample(0, 0).unwrap().start, 209, "и на следующем тике");

        // Реальный удар тем временем детектируется как обычно.
        let mut hit = penalised2;
        hit.strike_seq = 1;
        a.on_tick(&[penalised2], &[hit]);
        assert_eq!(
            a.sample(0, 0).unwrap().start,
            32,
            "strike_seq изменился — вот он, единственный законный триггер"
        );
    }

    /// N-C136 п.3: сбросы `Unit::attack_state` (сим) теперь исполняются
    /// ПОСРЕДИ паузы ствола (кирпич N-K138) — стрелок, потерявший цель,
    /// перестаёт быть кандидатом на `From = attack{M}` до конца паузы. Клиенту
    /// это поле не видно: он держит бой по своему таймеру `attack_secs`,
    /// а позу вне замаха выбирает по-прежнему через `weapon_ready`
    /// (`state_tag`, `anim.rs:713`) — сим не трогает это поле, когда цель
    /// пропадает (только `orders.rs`/`refuse_shot` это делают). Поэтому
    /// стрелок, отбивший цикл и не дострелявший паузу, обязан остаться в
    /// боевой стойке `idle0`, а не съехать в голый `idle`.
    #[test]
    fn attack_ends_into_ready_idle_during_leftover_pause() {
        let mut a = animator_with(pikeman_ready(), 312);
        let mut ready = uv(0, 0.0, 0.0, 0);
        ready.weapon_ready = true;
        a.resync(&[ready]);

        // Удар: strike_seq меняется, cooldown ставится на паузу длиннее
        // замаха (15 кадров/24фпс) — сама пауза для детекта уже не нужна,
        // но несёт остаток для второго шага теста (N-C136 круг 2).
        let mut hit = ready;
        hit.strike_seq = 1;
        hit.cooldown = 20;
        a.on_tick(&[ready], &[hit]);
        assert_eq!(a.sample(0, 0).unwrap().start, 51, "замах — attack0");

        // Замах доигран (0.7с > 0.625с), а пауза ствола — ещё нет: цель
        // потеряна, cooldown тикает вниз своим чередом (штрафа тут нет —
        // просто остаток), а strike_seq НЕ меняется — второго удара не было.
        a.advance(0.7);
        let mut waiting = hit;
        waiting.cooldown = 10;
        a.on_tick(&[hit], &[waiting]);
        assert_eq!(
            a.sample(0, 0).unwrap().start,
            260,
            "пауза не кончилась, оружие в руках — боевой idle0, не голый idle"
        );
    }

    #[test]
    fn strike_without_attack_cycle_keeps_state() {
        // drummer: удара в данных нет, но и падать нельзя.
        let cycles = vec![cyc("idle", 81, 131), cyc("walk", 1, 24)];
        let mut a = animator_with(cycles, 133);
        a.resync(&[uv(0, 0.0, 0.0, 0)]);
        a.on_tick(&[uv(0, 0.0, 0.0, 0)], &[uv(0, 0.0, 0.0, 10)]);
        assert_eq!(a.sample(0, 0).unwrap().start, 81);
    }

    #[test]
    fn loop_phase_differs_per_unit() {
        let mut a = animator_with(pikeman_like(), 312);
        a.resync(&[uv(0, 0.0, 0.0, 0), uv(1, 0.0, 0.0, 0)]);
        a.advance(1.0);
        let s0 = a.sample(0, 0).unwrap();
        let s1 = a.sample(1, 0).unwrap();
        assert_ne!(s0.phase, s1.phase, "фазы сдвинуты хэшем UnitId");
        assert!(s0.phase >= 0.0 && s0.phase < s0.len as f32);
    }

    /// Стройка: играется цикл `construct` (кадры 186..198), а не idle, и он
    /// РАСТЯНУТ на период удара, который задаёт ядро (`Build::cooldown` в
    /// `work_beat`). Конец цикла приходится ровно на удар — как в оригинале,
    /// где удар и есть событие конца цикла (`peasant.acl:2245-2253`).
    #[test]
    fn construct_cycle_is_stretched_to_core_hit_period() {
        let mut a = animator_with(peasant_like(), 483);
        let idle = worker(0, WorkKind::None, 0);
        a.resync(&[idle]);
        assert_eq!(a.sample(0, 0).unwrap().start, 64, "до стройки — idle");

        // Пришёл на точку: сим ставит working и полный счётчик периода.
        let entry = worker(0, WorkKind::Construct, HIT_PERIOD_16);
        a.on_tick(&[idle], &[entry]);
        let s = a.sample(0, 0).unwrap();
        assert_eq!((s.start, s.len), (186, 13), "цикл construct 186..198");
        assert_eq!(s.phase, 0.0, "мах стартует с начала");
        assert_eq!(a.tool(0, 0), Some(TOOL_HAMMER), "в руке молоток");

        // Полпериода — половина цикла (fps модели тут ни при чём: темп
        // задаёт сим). 13 кадров пополам — 6.5.
        a.advance(HIT_SECS / 2.0);
        let s = a.sample(0, 0).unwrap();
        assert!(
            (s.phase - 6.5).abs() < 0.05,
            "середина маха, got {}",
            s.phase
        );

        // Период вышел, удара ещё нет — держим конец цикла, второй мах не
        // начинаем.
        a.advance(HIT_SECS);
        let s = a.sample(0, 0).unwrap();
        assert!(s.phase > 12.9 && s.phase < 13.0, "конец цикла: {}", s.phase);

        // Удар: счётчик 1/16 тика скакнул вверх — мах начинается заново.
        let pre = worker(0, WorkKind::Construct, 3);
        let hit = worker(0, WorkKind::Construct, 3 + HIT_PERIOD_16 - 16);
        a.on_tick(&[pre], &[hit]);
        assert_eq!(a.sample(0, 0).unwrap().phase, 0.0, "удар перезапускает мах");

        // Стройка кончилась — молоток исчезает, поза возвращается в idle.
        a.on_tick(&[hit], &[idle]);
        assert_eq!(a.sample(0, 0).unwrap().start, 64);
        assert_eq!(a.tool(0, 0), None, "вне работы инструмент скрыт");
    }

    /// Период маха берётся ИЗ ЯДРА, а не из fps модели: удвойте счётчик — и
    /// мах вдвое медленнее, ничего в клиенте не меняя. Ровно это и есть ответ
    /// на открытый вопрос владельца о темпе (`observed-timings.md` §4.1.1):
    /// поменяется `HIT_PERIOD_16` — поедет и картинка.
    #[test]
    fn simultaneous_hammers_share_endpoints_but_not_midpoints() {
        let mut a = animator_with(peasant_like(), 483);
        let idle = [worker(0, WorkKind::None, 0), worker(1, WorkKind::None, 0)];
        let start = idle.map(|v| worker(v.id.index, WorkKind::Construct, HIT_PERIOD_16));
        a.resync(&idle);
        a.on_tick(&idle, &start);
        let phases = |a: &Animator| [0, 1].map(|i| a.sample(i, 0).unwrap().phase);
        assert_eq!(phases(&a), [0.0; 2]);
        a.advance(HIT_SECS / 2.0);
        let middle = phases(&a);
        assert_eq!(middle[0], 6.5);
        assert_eq!(middle[1], 6.5 + phase_offset(start[1].id) * 3.25);
        assert!(middle[1] > middle[0]);
        let mut cues = Vec::new();
        super::super::work_sound_events(&idle, &start, &mut cues);
        let before = start.map(|v| worker(v.id.index, WorkKind::Construct, 3));
        a.on_tick(&start, &before);
        super::super::work_sound_events(&start, &before, &mut cues);
        assert_eq!(cues.len(), 2);
        a.advance(HIT_SECS / 2.0);
        assert_eq!(phases(&a), [12.999; 2]);
        a.on_tick(&before, &start);
        super::super::work_sound_events(&before, &start, &mut cues);
        assert_eq!(cues.len(), 4);
        assert_eq!(phases(&a), [0.0; 2]);
        a.advance(HIT_SECS / 2.0);
        for (phase, expected) in phases(&a).into_iter().zip(middle) {
            assert!((phase - expected).abs() < 1e-5);
        }
        let mut replaced = start;
        replaced[0].id.generation += 1;
        a.on_tick(&start, &replaced);
        assert_eq!(phases(&a)[0], 0.0);
        a.advance(HIT_SECS / 2.0);
        assert!((phases(&a)[0] - middle[1]).abs() < 1e-5);
        let wood = CycleRange {
            start: 237,
            len: 18,
        };
        for v in replaced {
            assert_eq!(
                stretched_sample(wood, 0.5, 1.0, WorkKind::Wood, v.id).phase,
                9.0
            );
        }
    }

    #[test]
    #[ignore = "требует установленную игру"]
    fn installed_peasant_hammer_matches_direct_cycle() {
        let dir = importer::find_game_dir(None).unwrap();
        let binding = importer::acl::AnimBinder::load(&dir);
        let actor = binding.object("peaaus").unwrap();
        let (states, _) = aclplay::ClassStates::compile(&actor);
        let mut a = animator_with(peasant_like(), 483);
        a.install_states(0, states);
        let idle = [worker(0, WorkKind::None, 0), worker(1, WorkKind::None, 0)];
        let start = idle.map(|v| worker(v.id.index, WorkKind::Construct, HIT_PERIOD_16));
        a.resync(&idle);
        a.on_tick(&idle, &start);
        a.advance(HIT_SECS / 2.0);
        for (i, v) in start.iter().enumerate() {
            let slot = a.slots[i].as_ref().unwrap();
            let sample = a.acl_sample(0, Some(slot), slot.mode).unwrap();
            let direct = stretched_sample(
                CycleRange {
                    start: 186,
                    len: 13,
                },
                HIT_SECS / 2.0,
                HIT_SECS,
                WorkKind::Construct,
                v.id,
            );
            assert_eq!(
                (sample.start, sample.len, sample.phase),
                (direct.start, direct.len, direct.phase)
            );
            assert_eq!(a.tool(i, 0), Some(TOOL_HAMMER));
        }
    }

    #[test]
    fn swing_period_follows_the_core_counter() {
        let phase_after = |beat: u16, secs: f32| {
            let mut a = animator_with(peasant_like(), 483);
            let idle = worker(0, WorkKind::None, 0);
            a.resync(&[idle]);
            a.on_tick(&[idle], &[worker(0, WorkKind::Construct, beat)]);
            a.advance(secs);
            a.sample(0, 0).unwrap().phase
        };
        // Через 0.359375 с при периоде ядра 115/16 мах кончился...
        assert!(phase_after(HIT_PERIOD_16, HIT_SECS) > 12.9);
        // ...а при вдвое большем периоде прошёл ровно половину.
        let half = phase_after(HIT_PERIOD_16 * 2, HIT_SECS);
        assert!((half - 6.5).abs() < 0.05, "got {half}");
    }

    /// Таблица «анимация → инструмент» (`unit.script:6991-7012`): молоток на
    /// стройке, топор на дереве и в бою, кирка на камне, в остальном — ничего.
    #[test]
    fn tool_follows_the_animation() {
        let mut a = animator_with(peasant_like(), 483);
        let idle = worker(0, WorkKind::None, 0);
        a.resync(&[idle]);
        assert_eq!(a.tool(0, 0), None, "стоит — руки пустые");

        for (work, want) in [
            (WorkKind::Construct, TOOL_HAMMER),
            (WorkKind::Food, TOOL_HOE),
            (WorkKind::Wood, TOOL_AXE),
            (WorkKind::Stone, TOOL_PICK),
        ] {
            a.on_tick(&[idle], &[worker(0, work, 1)]);
            assert_eq!(a.tool(0, 0), Some(want), "{work:?}");
            assert_eq!(
                a.sample(0, 0).unwrap().start,
                match work {
                    WorkKind::Construct => 186,
                    WorkKind::Food => 278,
                    WorkKind::Wood => 237,
                    _ => 217,
                },
                "{work:?}: не тот цикл"
            );
        }

        // Ходьба С ПУСТЫМИ РУКАМИ инструмента не показывает: `gc_anim_walk` →
        // `bVisible := False` (unit.script:6993).
        let mut moved = idle;
        moved.x = 1.0;
        a.on_tick(&[idle], &[moved]);
        assert_eq!(a.sample(0, 0).unwrap().start, 1, "идёт — walk");
        assert_eq!(a.tool(0, 0), None);

        // Крестьянин дерётся: `attack0` — тот же замах топором, топор виден.
        let mut hit = moved;
        hit.strike_seq = 1;
        a.on_tick(&[moved], &[hit]);
        assert_eq!(a.tool(0, 0), Some(TOOL_AXE));
    }

    /// Индексы дочерних актёров крестьянина — ровно порядок
    /// `dmscript.global:928-934`, он же порядок мешей в `peaaus.prop:29-38`,
    /// откуда их берёт [`importer::UnitPart`]. Сторож на перенумерацию: сдвинь
    /// один индекс — и носильщик пойдёт на склад с киркой вместо бревна, а
    /// проверить это глазами можно только в игре.
    #[test]
    fn peasant_actor_indices_match_the_script_order() {
        assert_eq!(
            (TOOL_AXE, TOOL_BAG, TOOL_CART, TOOL_HAMMER),
            (0, 1, 2, 3),
            "axe/bag/cart/hammer"
        );
        assert_eq!(
            (TOOL_HOE, TOOL_LUMBER, TOOL_PICK),
            (4, 5, 6),
            "hoe/lumber/pick"
        );
    }

    /// НОША видна и вне работы: `walkfood`/`idlefood → bag`,
    /// `walkwood`/`idlewood → lumber`, `walkstone`/`idlestone → cart`
    /// (`unit.script:6993-7002`). До правки носильщик шёл на склад с пустыми
    /// руками — ни мешка, ни бревна, ни тачки.
    #[test]
    fn carried_resource_is_visible_outside_of_work() {
        for (kind, want) in [
            (sim::economy::RES_FOOD, TOOL_BAG),
            (sim::economy::RES_WOOD, TOOL_LUMBER),
            (sim::economy::RES_STONE, TOOL_CART),
        ] {
            let mut a = animator_with(peasant_like(), 483);
            let stands = carrier(0, kind);
            a.resync(&[stands]);
            assert_eq!(a.tool(0, 0), Some(want), "стоит с ношей {kind}");

            let mut moved = stands;
            moved.x = 1.0;
            a.on_tick(&[stands], &[moved]);
            assert_eq!(a.tool(0, 0), Some(want), "идёт с ношей {kind}");

            // Сдал ношу — руки пусты (`resamount = 0`, `settagstates.inc:123`).
            let mut empty = moved;
            empty.carry = sim::Carry::NONE;
            a.on_tick(&[moved], &[empty]);
            assert_eq!(a.tool(0, 0), None, "ноша {kind} сдана");
        }
    }

    /// Золото/железо/уголь своего тега ноши не имеют (`case restype of` знает
    /// только три ветки, `settagstates.inc:126-128`) — и в руках у них ничего.
    #[test]
    fn mine_resources_have_no_carried_object() {
        let mut a = animator_with(peasant_like(), 483);
        let stands = carrier(0, sim::economy::RES_GOLD);
        a.resync(&[stands]);
        assert_eq!(a.tool(0, 0), None);
    }

    /// N-K16b-1, главное: крестьянин с ношей играет СВОЙ цикл тела, а не
    /// пустой `walk`, сквозь который рука протыкает бревно. Числа — из
    /// `peaaus.aaf` (`walkwood` 22..41, `idlewood` 354..403 и соседи),
    /// правило выбора — `u/ontagstates.inc:367-392`.
    #[test]
    fn load_picks_its_own_body_cycle() {
        let mut a = animator_with(peasant_like(), 483);
        a.resync(&[carrier_at(0, None, 0.0)]);

        for (kind, walk, idle) in [
            (None, (1, 20), (64, 50)),
            (Some(sim::economy::RES_FOOD), (257, 20), (405, 50)),
            (Some(sim::economy::RES_WOOD), (22, 20), (354, 50)),
            (Some(sim::economy::RES_STONE), (43, 20), (303, 50)),
        ] {
            let moved = carrier_at(0, kind, 1.0);
            a.on_tick(&[carrier_at(0, kind, 0.0)], &[moved]);
            let s = a.sample(0, 0).unwrap();
            assert_eq!((s.start, s.len), walk, "walk с ношей {kind:?}");

            // Тот же слот без движения — idle-вариант той же ноши.
            a.on_tick(&[moved], &[moved]);
            let s = a.sample(0, 0).unwrap();
            assert_eq!((s.start, s.len), idle, "idle с ношей {kind:?}");
        }
    }

    /// Ноша старше боевой стойки: ветка `iResource` в оригинале стоит ПЕРЕД
    /// разбором тега оружия (`u/ontagstates.inc:367` против `:396`). Проверяем
    /// на классе, у которого есть и стойка, и циклы ноши.
    #[test]
    fn load_beats_the_weapon_stance() {
        let mut cycles = peasant_like();
        cycles.push(cyc("walk0", 500, 519));
        let mut a = animator_with(cycles, 600);

        let mut moved = carrier_at(0, Some(sim::economy::RES_WOOD), 1.0);
        moved.weapon_ready = true;
        let mut prev = moved;
        prev.x = 0.0;
        a.resync(&[prev]);
        a.on_tick(&[prev], &[moved]);
        assert_eq!(
            a.sample(0, 0).unwrap().start,
            22,
            "с бревном идут walkwood, а не walk0"
        );

        // Ношу сдали — вернулась боевая стойка.
        let mut empty = moved;
        empty.carry = sim::Carry::NONE;
        empty.x = 2.0;
        a.on_tick(&[moved], &[empty]);
        assert_eq!(a.sample(0, 0).unwrap().start, 500, "без ноши — walk0");
    }

    /// Класс без циклов ноши (вся пехота): ноша не ломает ничего — играется
    /// обычный `walk`, и ребёнок при этом СКРЫТ, как в
    /// `_unit_ManagePeasantAttach` (`gc_anim_walk → bVisible := False`).
    #[test]
    fn load_without_a_clip_falls_back_to_plain_walk() {
        let mut a = animator_with(pikeman_like(), 312);
        let prev = carrier_at(0, Some(sim::economy::RES_WOOD), 0.0);
        let moved = carrier_at(0, Some(sim::economy::RES_WOOD), 1.0);
        a.resync(&[prev]);
        a.on_tick(&[prev], &[moved]);
        assert_eq!(a.sample(0, 0).unwrap().start, 1, "walk пикинёра");
        assert_eq!(a.played(0, 0), Some(Played::Walk), "ноши в цикле нет");
        assert_eq!(a.tool(0, 0), None, "и ребёнка на нём нет");
    }

    /// Резолвер читает все шесть циклов ноши точными именами — числа из
    /// `data/animations/aaf/peaaus.aaf`, допуск ноль.
    #[test]
    fn resolve_reads_the_six_load_cycles() {
        let (cc, warns) = resolve_cycles("peaaus", &peasant_like(), 483, 30);
        assert_eq!(cc.walk_wood, Some(CycleRange { start: 22, len: 20 }));
        assert_eq!(cc.walk_stone, Some(CycleRange { start: 43, len: 20 }));
        assert_eq!(
            cc.walk_food,
            Some(CycleRange {
                start: 257,
                len: 20
            })
        );
        assert_eq!(
            cc.idle_stone,
            Some(CycleRange {
                start: 303,
                len: 50
            })
        );
        assert_eq!(
            cc.idle_wood,
            Some(CycleRange {
                start: 354,
                len: 50
            })
        );
        assert_eq!(
            cc.idle_food,
            Some(CycleRange {
                start: 405,
                len: 50
            })
        );
        assert_eq!(
            cc.work_food,
            Some(CycleRange {
                start: 278,
                len: 22
            }),
            "workfood 278..299, а не диапазон attack0"
        );
        // `idle0` крестьянина — алиас обычного `idle` (64..113), поэтому
        // боевой стойки у него нет и предупреждение об этом законно.
        assert_eq!(cc.idle_ready, None);
        assert!(
            warns.iter().all(|w| w.contains("боевая стойка")),
            "лишние предупреждения: {warns:?}"
        );

        // У класса без крестьянских клипов все шесть — None, и молча.
        let (cc, warns) = resolve_cycles("pikeman", &pikeman_like(), 312, 30);
        assert_eq!(
            (cc.walk_wood, cc.idle_wood, cc.walk_food, cc.idle_stone),
            (None, None, None, None)
        );
        assert!(
            !warns
                .iter()
                .any(|w| w.contains("food") || w.contains("wood")),
            "{warns:?}"
        );
    }

    /// У класса без рабочих циклов (вся пехота) работа ничего не ломает:
    /// режим остаётся обычным, инструмента нет.
    #[test]
    fn work_without_cycle_falls_back_to_idle() {
        let mut a = animator_with(pikeman_like(), 312);
        let idle = worker(0, WorkKind::None, 0);
        a.resync(&[idle]);
        a.on_tick(&[idle], &[worker(0, WorkKind::Construct, 115)]);
        assert_eq!(a.sample(0, 0).unwrap().start, 209, "idle пикинёра");
        assert_eq!(a.tool(0, 0), None);
    }

    /// Фазировка соседей (решение владельца §25.3, `construction-visual.md`
    /// §8.2): молотки бригады НЕ бьют в унисон. Фазу задаёт тик входа в
    /// стройку — правило детерминированное, а не случайное.
    #[test]
    fn neighbours_swing_out_of_phase() {
        let mut a = animator_with(peasant_like(), 483);
        let (i0, i1) = (worker(0, WorkKind::None, 0), worker(1, WorkKind::None, 0));
        a.resync(&[i0, i1]);
        // Первый сел на точку сразу...
        a.on_tick(
            &[i0, i1],
            &[worker(0, WorkKind::Construct, HIT_PERIOD_16), i1],
        );
        // ...второй — на четверть периода позже.
        a.advance(HIT_SECS / 4.0);
        a.on_tick(
            &[worker(0, WorkKind::Construct, HIT_PERIOD_16 - 16), i1],
            &[
                worker(0, WorkKind::Construct, HIT_PERIOD_16 - 16),
                worker(1, WorkKind::Construct, HIT_PERIOD_16),
            ],
        );
        let (p0, p1) = (a.sample(0, 0).unwrap().phase, a.sample(1, 0).unwrap().phase);
        assert!(
            (p0 - 13.0 / 4.0).abs() < 0.1,
            "первый ушёл на четверть: {p0}"
        );
        assert_eq!(p1, 0.0, "второй только начал");
        assert!(p0 - p1 > 3.0, "махи не в унисон");
    }

    /// Чистая цепочка «класс → фактор → длительность кадра».
    ///
    /// Числа оригинала: пехота и тяжёлый конь 1.25, шотландский мечник 1.12,
    /// ослик 1.4, остальные 1 (`unit.script:595-598`, `748`, `2065`,
    /// `classes.script:3667`). Базовый интервал кадра — 33 мс
    /// (`refobj.actor:82`), то есть fps модели ≈ 30.
    #[test]
    fn walk_factor_scales_the_frame_interval() {
        // Разбор строки из `extra_named` (там оно нецелым числом-текстом).
        assert_eq!(walk_factor_of(Some("1.25")), 1.25, "пехота");
        assert_eq!(walk_factor_of(Some("1.4")), 1.4, "ослик");
        assert_eq!(walk_factor_of(Some(" 1.12 ")), 1.12, "мечник sco");
        assert_eq!(walk_factor_of(Some("1")), 1.0);
        assert_eq!(walk_factor_of(None), WALK_FACTOR_DEFAULT, "не задан");
        for bad in ["", "нет", "0", "-2", "nan"] {
            assert_eq!(
                walk_factor_of(Some(bad)),
                WALK_FACTOR_DEFAULT,
                "мусор {bad:?} не имеет права ломать темп"
            );
        }

        // Длительность кадра: базовый интервал / фактор (`IntervalFactor`
        // ДЕЛИТ такт, `docs/spec/acl-lod.md` §5.3).
        let base = walk_frame_secs(30.0, WALK_FACTOR_DEFAULT);
        assert!((base - 1.0 / 30.0).abs() < 1e-6, "{base}");
        let inf = walk_frame_secs(30.0, 1.25);
        assert!((inf - (1.0 / 30.0) / 1.25).abs() < 1e-6, "{inf}");
        assert!(
            (inf / base - 1.0 / 1.25).abs() < 1e-6,
            "фактор ДЕЛИТ интервал: цикл в 1/1.25 раза короче (быстрее)"
        );
        let donkey = walk_frame_secs(30.0, 1.4);
        assert!((donkey / base - 1.0 / 1.4).abs() < 1e-6, "ослик");
        // Порченые входы не превращают темп в ноль или бесконечность.
        assert!(walk_frame_secs(0.0, 1.25).is_finite());
        assert!(walk_frame_secs(30.0, 0.0) > 0.0);
        assert!(
            (walk_fps(30.0, 1.25) - 37.5).abs() < 1e-4,
            "30 × 1.25 = 37.5"
        );

        // И то же число, доехавшее до таблицы класса.
        let (mut cc, _) = resolve_cycles("pikeman", &pikeman_like(), 312, 30);
        assert_eq!(cc.walk_factor, WALK_FACTOR_DEFAULT, "резолв темпа не знает");
        cc.walk_factor = 1.25;
        assert!((cc.walk_fps() - 37.5).abs() < 1e-4);
    }

    /// Фактор правит ТОЛЬКО ходьбу: за одну секунду walk-цикл пехоты проходит
    /// 37.5 кадра вместо 30 (`IntervalFactor` ДЕЛИТ такт — 1.25 быстрее), а
    /// idle, атака и смерть идут своим темпом (`animinterval` оригинала
    /// возвращается к 1 вне ветки движения, `ontagstates.inc:266-270`; у
    /// смерти вообще свой множитель, `:599`).
    #[test]
    fn only_walk_is_scaled_by_the_factor() {
        let mut a = animator_walking(pikeman_like(), 312, 1.25);
        let still = uv(0, 0.0, 0.0, 0);
        a.resync(&[still]);
        // Фаза сдвинута хэшем UnitId — меряем ПРИРАЩЕНИЕ за секунду.
        let phase_step = |a: &mut Animator, secs: f32| {
            let before = a.sample(0, 0).unwrap();
            a.advance(secs);
            let after = a.sample(0, 0).unwrap();
            let len = before.len as f32;
            (after.phase - before.phase).rem_euclid(len)
        };
        let idle_step = phase_step(&mut a, 0.5);
        assert!((idle_step - 15.0).abs() < 0.01, "idle: 30 fps, {idle_step}");

        a.on_tick(&[still], &[uv(0, 0.5, 0.0, 0)]);
        let moving = uv(0, 0.5, 0.0, 0);
        let walk_step = phase_step(&mut a, 0.5);
        assert!(
            (walk_step - 18.75).abs() < 0.01,
            "walk: 30 × 1.25 = 37.5 fps, {walk_step}"
        );

        // Атака и смерть `walkintervalfactor` не знают — у них СВОИ множители
        // (`ontagstates.inc:266-270` и `:599`), и они от 1.25 не зависят.
        a.on_tick(&[moving], &[uv(0, 0.5, 0.0, 10)]);
        let start = a.sample(0, 0).unwrap();
        assert_eq!(start.phase, 0.0);
        a.advance(0.2);
        let hit = a.sample(0, 0).unwrap();
        assert!(
            (hit.phase - 0.2 * 30.0 * ATTACK_FACTOR).abs() < 0.01,
            "атака: 30 × 0.8 fps, {}",
            hit.phase
        );
        let dead = a.death_sample(0, 0, 0.2).unwrap();
        assert!(
            (dead.phase - 0.2 * 30.0 * death_factor(0)).abs() < 0.01,
            "смерть: 30 × {} fps, {}",
            death_factor(0),
            dead.phase
        );

        // Класс без фактора ходит ровно по fps модели.
        let mut plain = animator_walking(pikeman_like(), 312, WALK_FACTOR_DEFAULT);
        plain.resync(&[still]);
        plain.on_tick(&[still], &[moving]);
        let step = phase_step(&mut plain, 0.5);
        assert!((step - 15.0).abs() < 0.01, "без фактора 30 fps, {step}");
    }

    /// Цепочка «класс → фактор атаки → длительность»: `animinterval := 0.8` в
    /// ветке атаки (`ontagstates.inc:266-270`), а фактор ДЕЛИТ интервал кадра
    /// (`docs/spec/acl-lod.md` §5.3) — значит замах идёт МЕДЛЕННЕЕ модели, а
    /// не быстрее.
    #[test]
    fn attack_cycle_is_slower_by_the_attack_factor() {
        assert_eq!(
            ATTACK_FACTOR, 0.8,
            "`animinterval := 0.8`, ontagstates.inc:266-270"
        );
        assert!(
            (cycle_fps(30.0, ATTACK_FACTOR) - 24.0).abs() < 1e-4,
            "30 × 0.8 = 24 кадра в секунду"
        );
        let (cc, _) = resolve_cycles("pikeman", &pikeman_like(), 312, 30);
        assert!((cc.attack_fps() - 24.0).abs() < 1e-4);
        // Замах пикинёра — 15 кадров: 14/24 = 0.583 с вместо 14/30 = 0.467 с.
        let slow = 14.0 / cc.attack_fps();
        let plain = 14.0 / cc.fps;
        assert!(
            (slow / plain - 1.0 / ATTACK_FACTOR).abs() < 1e-4,
            "цикл длиннее ровно в 1/0.8 раза: {slow} против {plain}"
        );

        let mut a = animator_with(pikeman_like(), 312);
        let still = uv(0, 0.0, 0.0, 0);
        a.resync(&[still]);
        a.on_tick(&[still], &[uv(0, 0.0, 0.0, 1)]);
        a.advance(0.3);
        a.on_tick(&[uv(0, 0.0, 0.0, 1)], &[uv(0, 0.0, 0.0, 1)]);
        let s = a.sample(0, 0).unwrap();
        assert_eq!(s.start, 32, "0.3 с — замах ещё идёт");
        assert!(
            (s.phase - 7.2).abs() < 0.01,
            "0.3 c × 24 = 7.2 кадра, got {}",
            s.phase
        );
        // Ещё 0.4 с (итого 0.7 с): цикл в 15 кадров при 24 fps длится 0.625 с
        // — 0.8 его УДЛИНИЛ (по fps модели было бы 15/30 = 0.5 с) — юнит уже
        // вернулся в idle.
        a.advance(0.4);
        a.on_tick(&[uv(0, 0.0, 0.0, 1)], &[uv(0, 0.0, 0.0, 1)]);
        assert_eq!(
            a.sample(0, 0).unwrap().start,
            209,
            "режим обязан кончиться вместе с анимацией"
        );
    }

    /// Темп смерти: `0.7 + random*0.6` (`ontagstates.inc:599`, «to
    /// desyncronise visual part»). Случайность у нас детерминированная — хэш
    /// от `UnitId` погибшего (спека `corpses.md` §12 п. 4): разброс чисто
    /// визуальный, в сим не идёт, но обязан переживать реджойн.
    #[test]
    fn death_spin_is_deterministic_and_inside_the_original_range() {
        assert_eq!(
            (DEATH_FACTOR_MIN, DEATH_FACTOR_SPAN),
            (0.7, 0.6),
            "0.7 + random*0.6"
        );
        let seed = |index: u32, generation: u32| death_seed(UnitId { index, generation });
        let (mut min, mut max) = (f32::MAX, f32::MIN);
        for index in 0..1000u32 {
            let f = death_factor(seed(index, 0));
            assert!((0.7..1.3).contains(&f), "юнит {index}: {f} вне [0.7, 1.3)");
            assert_eq!(
                f,
                death_factor(seed(index, 0)),
                "хэш обязан быть детерминированным"
            );
            min = min.min(f);
            max = max.max(f);
        }
        assert!(
            min < 0.75 && max > 1.25,
            "разброс занимает весь диапазон: {min}..{max}"
        );
        // Шеренга рождается подряд — соседние `UnitId` обязаны падать с РАЗНЫМ
        // темпом, иначе множитель не выполняет своей работы.
        let close = (0..200u32)
            .filter(|i| (death_factor(seed(*i, 0)) - death_factor(seed(i + 1, 0))).abs() < 0.02)
            .count();
        assert!(close < 20, "соседние юниты слиплись {close} раз из 200");
        // Переиспользованный слот (то же `index`, другое поколение) — другой
        // юнит и другая смерть.
        assert_ne!(seed(7, 0), seed(7, 1), "поколение входит в сид");
        assert_ne!(death_factor(seed(7, 0)), death_factor(seed(7, 1)));

        // И это доезжает до сэмпла трупа.
        let a = {
            let mut a = Animator::new();
            let (cc, _) = resolve_cycles("m", &[cyc("idle", 0, 9), cyc("death", 10, 69)], 70, 30);
            a.install_class(0, cc);
            a
        };
        let phase = |index: u32| a.death_sample(0, seed(index, 0), 0.5).unwrap().phase;
        assert!(
            (phase(3) - 0.5 * 30.0 * death_factor(seed(3, 0))).abs() < 0.01,
            "фаза = возраст × fps × фактор (`IntervalFactor` ДЕЛИТ такт), got {}",
            phase(3)
        );
        assert_ne!(phase(3), phase(4), "соседние трупы валятся вразнобой");
    }

    /// Множители не текут друг в друга: замах со своим 0.8 не ускоряет idle,
    /// `walkintervalfactor` ходьбы не трогает смерть, а темп смерти зависит
    /// ТОЛЬКО от ключа трупа.
    #[test]
    fn attack_and_death_factors_do_not_leak_into_other_cycles() {
        let mut a = animator_walking(pikeman_like(), 312, 1.25);
        let still = uv(0, 0.0, 0.0, 0);
        a.resync(&[still]);
        // Удар и его конец: цикл 15 кадров при 24 fps (30 × 0.8) длится
        // 0.625 с — 0.7 с заведомо после конца.
        let hit = uv(0, 0.0, 0.0, 10);
        a.on_tick(&[still], &[hit]);
        a.advance(0.7);
        // Никакого нового удара — strike_seq не меняется, юнит просто стоит:
        // из атаки в idle его выводит истёкшая длительность цикла, не отказ
        // strike-сигнала.
        a.on_tick(&[hit], &[hit]);
        let before = a.sample(0, 0).unwrap();
        assert_eq!(before.start, 209, "после замаха — idle");
        a.advance(0.5);
        let after = a.sample(0, 0).unwrap();
        let step = (after.phase - before.phase).rem_euclid(before.len as f32);
        assert!(
            (step - 15.0).abs() < 0.01,
            "idle остался на 30 fps: {step} кадров за 0.5 с"
        );

        // Ходьба — по-прежнему 30 × 1.25 = 37.5 fps (`IntervalFactor` ДЕЛИТ
        // такт).
        a.on_tick(&[still], &[uv(0, 0.5, 0.0, 0)]);
        let b = a.sample(0, 0).unwrap();
        a.advance(0.5);
        let c = a.sample(0, 0).unwrap();
        let walk_step = (c.phase - b.phase).rem_euclid(b.len as f32);
        assert!((walk_step - 18.75).abs() < 0.01, "walk: {walk_step}");

        // Смерть от `walkintervalfactor` не зависит вовсе.
        let mut plain = animator_walking(pikeman_like(), 312, WALK_FACTOR_DEFAULT);
        plain.resync(&[still]);
        assert_eq!(
            a.death_sample(0, 7, 0.2).unwrap().phase,
            plain.death_sample(0, 7, 0.2).unwrap().phase,
            "темп падения задаёт только ключ трупа"
        );
    }

    /// Таблица «sid → фактор» из справочника юнитов: пехота 1.25, ослик 1.4,
    /// у класса без свойства — [`WALK_FACTOR_DEFAULT`].
    #[test]
    fn walk_factors_read_from_the_spec_db() {
        let mut db = sim::classgen::SpecDb::default();
        let mut named = |sid: &str, v: Option<&str>| {
            let mut spec = sim::classgen::UnitSpec {
                sid: sid.into(),
                ..Default::default()
            };
            if let Some(v) = v {
                spec.extra_named
                    .insert("walkintervalfactor".into(), v.into());
            }
            db.units.insert(sid.into(), spec);
        };
        named("pikeman", Some("1.25"));
        named("donkey", Some("1.4"));
        named("cannon", None);

        let t = walk_factors(&db);
        assert_eq!(t["pikeman"], 1.25);
        assert_eq!(t["donkey"], 1.4);
        assert_eq!(
            t["cannon"], WALK_FACTOR_DEFAULT,
            "артиллерии фактор не ставят"
        );
        assert!(!t.contains_key("нет такого"), "класса нет — нет и записи");
    }

    #[test]
    fn sample_none_without_class_table() {
        let a = Animator::new();
        assert!(a.sample(0, 7).is_none(), "класс без модели — рисуем диск");
    }

    #[test]
    fn death_sample_clamps_and_varies_by_seed() {
        let cycles = vec![
            cyc("idle", 0, 9),
            cyc("death", 10, 19),
            cyc("death1", 20, 39),
        ];
        let a = {
            let mut a = Animator::new();
            let (cc, _) = resolve_cycles("m", &cycles, 40, 30);
            a.install_class(0, cc);
            a
        };
        let s = a.death_sample(0, 0, 0.0).unwrap();
        assert_eq!((s.start, s.phase), (10, 0.0));
        let s = a.death_sample(0, 0, 100.0).unwrap();
        assert_eq!(s.phase, 9.0, "замер на последнем кадре");
        let s = a.death_sample(0, 1, 0.1).unwrap();
        assert_eq!(s.start, 20, "вариант смерти — от сида трупа");
        assert!(
            (s.phase - 0.1 * 30.0 * death_factor(1)).abs() < 0.01,
            "и темп — от него же: {}",
            s.phase
        );
    }

    #[test]
    fn death_without_cycle_freezes_idle_pose() {
        let a = {
            let mut a = Animator::new();
            let (cc, _) = resolve_cycles("m", &[cyc("idle", 5, 14)], 20, 30);
            a.install_class(0, cc);
            a
        };
        let s = a.death_sample(0, 3, 9.0).unwrap();
        assert_eq!((s.start, s.len, s.phase), (5, 1, 0.0));
    }

    /// Ноша в руках даёт `walkwood`/`idlewood` (спека `acl-lod.md` §3.7,
    /// `settagstates.inc:123-131`): тег ставится по ВИДУ НОШИ, а не по виду
    /// работы, поэтому крестьянин с бревном остаётся носильщиком и когда идёт,
    /// и когда стоит.
    #[test]
    fn carried_wood_names_walkwood_and_idlewood() {
        let mut v = uv(0, 0.0, 0.0, 0);
        v.carry = sim::Carry {
            kind: Some(sim::economy::RES_WOOD),
            amount: 3,
        };
        assert_eq!(
            state_tag(&v, Mode::Walk).names(),
            vec!["walkwood".to_string(), "walk".to_string()]
        );
        assert_eq!(
            state_tag(&v, Mode::Idle).names(),
            vec!["idlewood".to_string(), "idle".to_string()]
        );
    }

    /// `resamount = 0` тега не даёт (`settagstates.inc:123`): взялся за камень,
    /// но ещё не ударил — идёт с пустыми руками. И у золота своего тега нет
    /// вовсе (`case restype of` знает три вида, `:126-128`).
    #[test]
    fn empty_and_untagged_loads_stay_a_plain_walk() {
        let mut v = uv(0, 0.0, 0.0, 0);
        v.carry = sim::Carry {
            kind: Some(sim::economy::RES_STONE),
            amount: 0,
        };
        assert_eq!(state_tag(&v, Mode::Walk).names(), vec!["walk".to_string()]);
        v.carry = sim::Carry {
            kind: Some(sim::economy::RES_GOLD),
            amount: 5,
        };
        assert_eq!(state_tag(&v, Mode::Walk).names(), vec!["walk".to_string()]);
    }

    /// Слот оружия выбирает `attack0`/`attack1`/`attack2`: у мушкетёра штык —
    /// слот 0, мушкет — слот 1, у гренадёра граната — слот 2
    /// (`weapon-slots.md` §3.3; `unit.script:7917-7922`). Промах по имени
    /// деградирует в соседний слот, а не оставляет юнита без замаха.
    #[test]
    fn attack_name_follows_the_weapon_slot() {
        let mut v = uv(0, 0.0, 0.0, 0);
        let first = |v: &UnitView| state_tag(v, Mode::Attack { since: 0.0 }).names()[0].clone();
        assert_eq!(first(&v), "attack0", "штык — нулевой слот");
        v.weapon_slot = 1;
        assert_eq!(first(&v), "attack1", "мушкет — первый слот");
        v.weapon_slot = 2;
        assert_eq!(first(&v), "attack2", "граната — второй слот");
        assert_eq!(
            state_tag(&v, Mode::Attack { since: 0.0 }).names(),
            vec![
                "attack2".to_string(),
                "attack0".to_string(),
                "attack1".to_string(),
                "attack".to_string(),
                // Хвост — общая деградация тега: класс без единого `attack*`
                // остаётся в покое, а не пропадает.
                "idle2".to_string(),
                "idle0".to_string(),
                "idle".to_string(),
            ],
            "деградация слота идёт от точного имени к соседним"
        );
    }

    /// Слот оружия виден и в покое, и в ходьбе (спека `acl-lod.md` §3.7,
    /// «`move_idle` + `weapon_N` → `idle<N>`»): тег ЛИПКИЙ — поставленный
    /// в `_unit_TryAttack` (`unit.script:7918-7922`), он читается выбором
    /// анимации покоя и ходьбы (`:10942-10947` → `idle1`/`walk1`,
    /// `:10949-10954` → `idle2`/`walk2`). Отстрелявшийся мушкетёр стоит с
    /// мушкетом, гренадёр с гранатой ходит `walk2`
    /// (`infantrygrenadier.acl:3-4, 37-38, 30, 51`). Промах по имени
    /// деградирует через нулевой слот, а не сразу в голое имя.
    #[test]
    fn weapon_slot_reaches_idle_and_walk() {
        let mut v = uv(0, 0.0, 0.0, 0);
        v.weapon_ready = true;
        v.weapon_slot = 1;
        assert_eq!(
            state_tag(&v, Mode::Idle).names(),
            vec!["idle1".to_string(), "idle0".to_string(), "idle".to_string()]
        );
        v.weapon_slot = 2;
        assert_eq!(
            state_tag(&v, Mode::Walk).names(),
            vec!["walk2".to_string(), "walk".to_string()]
        );
        // Оружие убрано — тега слота нет вовсе (`weapon_none`,
        // `miscext.script:623`: обычный ход снимает оружие).
        v.weapon_ready = false;
        assert_eq!(state_tag(&v, Mode::Idle).names(), vec!["idle".to_string()]);
    }
}
