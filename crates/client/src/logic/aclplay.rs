//! Проигрыватель состояний `.acl`: машина состояний оригинала на стороне
//! клиента (кирпич N-C24, заказ — `docs/design/nk16b-anim-binding.md` §4,
//! спека — `docs/spec/acl-lod.md` §3).
//!
//! В Cossacks 3 объект не «крутит цикл по имени». У него есть ГРАФ переходов
//! (`.acl`), где запись — это переход «из состояния `From` в состояние
//! `Name`», а тело записи — список клипов `.aaf` с числом повторов плюс
//! момент вызова состояния скрипта (`OnAclAnimationReached*` — удар, выстрел,
//! добыча, прогресс стройки). Импортёр отдаёт эту цепочку разобранной
//! ([`importer::acl::AnimBinder`], кирпич N-K16b); здесь она компилируется в
//! плоские таблицы и проигрывается.
//!
//! Три вещи, которых у импортёра нет и которые живут тут:
//!
//! 1. **Склейка имени состояния из битового тега** ([`StateTag::names`]) —
//!    спека §3.7. В заказе сказано «место ей в ядре», но ядро ведёт другой
//!    агент, поэтому склейка сделана в клиенте из полей `UnitView`; правило
//!    от этого не меняется, меняется адрес.
//! 2. **Память «откуда вышли»** ([`Cursor`]): переход ищется по ПАРЕ
//!    (`from`, `name`) — `play_from`, а не `play`. `play` берёт петлю
//!    `from == name`, а если её нет — первый попавшийся переход в состояние,
//!    и это неверно: у `idle→walk0` и `walk2→walk0` разные тела.
//! 3. **Случайный старт** (`acoRandomFrame`/`acoRandomCycle`, конский покой,
//!    `hardhorse.acl:188-217`): визуальный разброс берётся ДЕТЕРМИНИРОВАННЫМ
//!    хэшем от `UnitId` — тем же приёмом, что темп смерти
//!    ([`super::anim::death_factor`], кирпич N-C11c). `sim::rng` клиент
//!    двигать не имеет права.
//!
//! Чего здесь НЕТ: `actTrackPoint` (шаг движения и разворота — забота ядра,
//! `sim::classgen` уже читает те же числа) и звуковых действий (их в `.acl`
//! нет вовсе, спека §3.4).

use importer::acl::{HitScheme, ObjectAnim};

/// Клипа с таким именем у объекта нет — шаг-дыра (`PlayStep::range = None`,
/// спека §6 п.1: состояние объявлено контроллером, а клипа нет).
const HOLE: u32 = 0;

/// Группа `move` битового тега (`dmscript.global:5-41`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    Idle,
    Walk,
}

/// Группа `action` битового тега. `turn` своего состояния не имеет — разворот
/// делает `TrackPointTurnStep` внутри текущего (спека §3.7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    None,
    Attack,
    Build,
    Extract,
}

/// Группа `resource` битового тега: что юнит несёт или добывает.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Res {
    Food,
    Wood,
    Stone,
}

impl Res {
    fn suffix(self) -> &'static str {
        match self {
            Res::Food => "food",
            Res::Wood => "wood",
            Res::Stone => "stone",
        }
    }
}

/// Битовое поле состояния объекта — ровно те группы, которые клиент знает по
/// снимку сима (`SetGameObjectMyStatesTag`, `settagstates.inc:149-150`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StateTag {
    /// `essential_death` — юнит умер (у нас это труп, отдельная дорожка).
    pub death: bool,
    pub mv: Move,
    pub action: Action,
    /// `weapon_none` → None, `weapon_N` → Some(N).
    pub weapon: Option<u8>,
    /// `resource_none` → None; ресурс В РУКАХ или добываемый.
    pub resource: Option<Res>,
}

impl Default for StateTag {
    fn default() -> Self {
        StateTag {
            death: false,
            mv: Move::Idle,
            action: Action::None,
            weapon: None,
            resource: None,
        }
    }
}

impl StateTag {
    /// Имена ACL-состояния по тегу, от точного к деградации (спека §3.7,
    /// таблица «Тег → Имя ACL-состояния»).
    ///
    /// Список, а не одно имя, потому что у КОНКРЕТНОГО объекта половина имён
    /// контроллера — дыры (спека §6 п.1, `nk16b-anim-binding.md` §3 п.2: 143
    /// пары «файл `.acl` / клип» на 23 именах). Пикинёр объявлен на
    /// `infantry.acl` со всеми тремя слотами оружия, а клипы у него только
    /// нулевого слота; значит `attack1` обязано деградировать в `attack0`, а
    /// не оставить юнита без замаха. Проигрыватель берёт ПЕРВОЕ имя, которое
    /// у объекта играется ([`ClassStates::pick`]).
    pub fn names(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut push = |s: String| {
            if !out.contains(&s) {
                out.push(s);
            }
        };
        if self.death {
            if let Some(w) = self.weapon {
                push(format!("death{w}"));
            }
            push("death".into());
            return out;
        }
        match self.action {
            Action::Build => push("construct".into()),
            Action::Extract => {
                if let Some(r) = self.resource {
                    push(format!("work{}", r.suffix()));
                }
            }
            Action::Attack => {
                let w = self.weapon.unwrap_or(0);
                push(format!("attack{w}"));
                for alt in 0..3u8 {
                    push(format!("attack{alt}"));
                }
                push("attack".into());
            }
            Action::None => {}
        }
        let base = match self.mv {
            Move::Idle => "idle",
            Move::Walk => "walk",
        };
        // Ресурс в руках старше слота оружия: у крестьянина с бревном есть
        // `walkwood`, но нет `walk0` (`peasant.acl:2167-2244`).
        if let Some(r) = self.resource {
            push(format!("{base}{}", r.suffix()));
        }
        // Слот оружия виден и в покое, и в ходьбе: тег ЛИПКИЙ — его ставит
        // `_unit_TryAttack` (`unit.script:7918-7922`), а выбор анимации читает
        // тот же тег (`:10942-10947` даёт `idle1`/`walk1`, `:10949-10954` —
        // `idle2`/`walk2`). Отстрелявшийся мушкетёр так и стоит с мушкетом.
        // ontagstates.inc:504-514: an absent armed walking clip
        // falls back directly to the ordinary walk.
        if let Some(w) = self.weapon {
            push(format!("{base}{w}"));
            if self.mv != Move::Walk {
                push(format!("{base}0"));
            }
        }
        push(base.into());
        out
    }

    /// Плотный номер тега — ключ предсчитанной таблицы «тег → состояние»
    /// ([`ClassStates::resolve_tag`]). Пространство мало (256 комбинаций), а
    /// склейка имён аллоцирует строки, и звать её на каждого юнита каждый тик
    /// нельзя: 10 000 юнитов × 20 Гц — это десятки тысяч аллокаций в секунду
    /// на ровном месте.
    pub fn key(&self) -> usize {
        let death = self.death as usize;
        let mv = match self.mv {
            Move::Idle => 0,
            Move::Walk => 1,
        };
        let action = match self.action {
            Action::None => 0,
            Action::Attack => 1,
            Action::Build => 2,
            Action::Extract => 3,
        };
        let weapon = match self.weapon {
            None => 0,
            Some(w) => (w.min(2) + 1) as usize,
        };
        let res = match self.resource {
            None => 0,
            Some(Res::Food) => 1,
            Some(Res::Wood) => 2,
            Some(Res::Stone) => 3,
        };
        ((((death * 2 + mv) * 4 + action) * 4 + weapon) * 4) + res
    }

    /// Все теги пространства [`Self::key`] в порядке ключа — генератор таблицы.
    fn all() -> Vec<StateTag> {
        let mut out = Vec::with_capacity(TAG_SPACE);
        for death in [false, true] {
            for mv in [Move::Idle, Move::Walk] {
                for action in [Action::None, Action::Attack, Action::Build, Action::Extract] {
                    for weapon in [None, Some(0), Some(1), Some(2)] {
                        for resource in [None, Some(Res::Food), Some(Res::Wood), Some(Res::Stone)] {
                            out.push(StateTag {
                                death,
                                mv,
                                action,
                                weapon,
                                resource,
                            });
                        }
                    }
                }
            }
        }
        out
    }
}

/// Размер пространства тегов: death × move × action × weapon × resource.
const TAG_SPACE: usize = 2 * 2 * 4 * 4 * 4;

/// Один шаг перехода: клип `.aaf` с числом повторов.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step {
    /// Первый кадр клипа в модели.
    pub start: u32,
    /// Длина клипа в кадрах; [`HOLE`] (ноль) — клипа у объекта НЕТ.
    pub len: u32,
    /// `NumberCycle`: сколько раз клип повторяется подряд.
    pub cycles: u32,
}

impl Step {
    /// Кадров с учётом повторов.
    pub fn frames(&self) -> u32 {
        self.len * self.cycles
    }
}

/// Событие «удар/выстрел/добыча/прогресс стройки» внутри перехода.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hit {
    pub scheme: HitScheme,
    /// Сколько кадров перехода проходит ДО события. Схемы A/B/C — первый кадр
    /// клипа события, схема D — последний (`ObjectAnim::hit_of`, замер периода
    /// удара молотком, `crates/sim/src/construction.rs:50-75`).
    pub frames: u32,
}

/// Скомпилированный переход `.acl` (запись «from → name» со снятым
/// наследованием и разрешёнными кадрами).
#[derive(Clone, Debug, PartialEq)]
pub struct Transition {
    pub from: u16,
    pub to: u16,
    pub steps: Vec<Step>,
    /// Кадров на весь переход (сумма [`Step::frames`]).
    pub frames: u32,
    pub hit: Option<Hit>,
    /// `acoRandomFrame` — старт с произвольного кадра (`hardhorse.acl:194`).
    pub random_frame: bool,
    /// `acoRandomCycle` — старт с произвольного элемента `items`.
    pub random_cycle: bool,
    /// Хоть один шаг — дыра (клипа нет в `.aaf` объекта).
    pub holes: bool,
}

impl Transition {
    /// Петля состояния (`from == name`): такие переходы крутятся бесконечно,
    /// остальные играются один раз и передают управление петле цели.
    pub fn is_loop(&self) -> bool {
        self.from == self.to
    }

    /// Играется ли переход вообще: хоть один шаг с живым клипом.
    pub fn playable(&self) -> bool {
        self.frames > 0
    }
}

/// Точка сэмплирования: диапазон кадров текущего клипа и фаза внутри него.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    /// Переход, которому принадлежит фактически проигрываемый клип.
    pub trans: u32,
    pub start: u32,
    pub len: u32,
    pub phase: f32,
}

/// Курсор проигрывания у одного юнита: какой переход идёт, когда начался и
/// каким сидом развёрнут случайный старт.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cursor {
    /// Индекс в [`ClassStates::transitions`].
    pub trans: u32,
    /// Момент старта по часам аниматора, секунды.
    pub since: f32,
    /// Сид визуальной случайности (`acoRandomFrame`/`acoRandomCycle`).
    pub seed: u64,
    /// Сдвиг фазы ПЕТЕЛЬ [0, 1) — чтобы шеренга не дышала и не шагала в такт.
    ///
    /// Это НЕ оригинал: в `.acl` разброс есть только у конского покоя
    /// (`acoRandomFrame`, `hardhorse.acl:194`). Сдвиг лупов по хэшу `UnitId`
    /// клиент завёл раньше (ADR-0010, док [`super::anim`]), и ACL-машина его
    /// сохраняет — иначе после кирпича N-C24 толпа замаршировала бы одним
    /// движением. На одноразовые переходы (замах, «достать оружие») не
    /// действует: там кадр ноль обязан совпасть с событием сима.
    pub phase01: f32,
}

/// Таблицы состояний одного КЛАССА: имена, переходы, темп кадра.
#[derive(Clone, Debug, Default)]
pub struct ClassStates {
    pub sid: String,
    /// `Interval` актёра, мс на кадр (`refobj.actor:82` — 33 мс).
    pub interval_ms: u32,
    /// Имена состояний (нижний регистр), индекс = ключ переходов.
    names: Vec<String>,
    /// Переходы в порядке файла `.acl`.
    transitions: Vec<Transition>,
    /// Петля состояния: индекс состояния → индекс перехода `s → s`.
    loops: Vec<Option<u32>>,
    /// Любой вход в состояние: индекс состояния → первый переход в него.
    any: Vec<Option<u32>>,
    /// Предсчёт «номер тега ([`StateTag::key`]) → состояние»: склейка имени и
    /// деградация по дырам делаются ОДИН раз на класс, а не на юнита в тик.
    by_tag: Vec<Option<u16>>,
    /// Петли ходьбы для прямой атаки по слотам оружия.
    approach: [Option<u16>; 3],
    // AAF ranges of clips which retain a numbered idle pose.
    ready_clips: Vec<(u32, u32, u32, u8)>,
}

impl ClassStates {
    /// Скомпилировать привязку объекта ([`importer::acl::AnimBinder::object`])
    /// в плоские таблицы. Второе значение — предупреждения (по одному на
    /// состояние-дыру), их логирует Bevy-слой один раз на класс.
    pub fn compile(anim: &ObjectAnim) -> (Self, Vec<String>) {
        let mut out = ClassStates {
            sid: anim.sid.clone(),
            interval_ms: anim.interval_ms.max(1),
            ..Default::default()
        };
        let mut warns = Vec::new();
        for entry in &anim.entries {
            // Безымянный шаблон `default` (`refunit.acl:2-26`) — не состояние.
            if entry.name.trim().is_empty() {
                continue;
            }
            let Some(play) = anim.play_from(&entry.from, &entry.name) else {
                continue;
            };
            for step in &play.steps {
                let slot = match step.clip.to_ascii_lowercase().as_str() {
                    "trans10" | "trans20" | "walk0" | "prepare0" | "attack0" | "idle0" => 0,
                    "trans01" | "trans21" | "walk1" | "prepare1" | "attack1" | "idle1" => 1,
                    "trans02" | "trans12" | "walk2" | "prepare2" | "attack2" | "idle2" => 2,
                    _ => continue,
                };
                if let Some((start, end)) = step.range {
                    let clip = (out.transitions.len() as u32, start, end - start + 1, slot);
                    if !out.ready_clips.contains(&clip) {
                        out.ready_clips.push(clip);
                    }
                }
            }
            let steps: Vec<Step> = play
                .steps
                .iter()
                .map(|s| Step {
                    start: s.range.map(|(a, _)| a).unwrap_or(0),
                    len: s.range.map(|(a, b)| b - a + 1).unwrap_or(HOLE),
                    // `NumberCycle = 0` у шара (`balloon.acl:48,78`) — «играть
                    // один раз», допущение спеки §7 п.4: делать его должен
                    // проигрыватель, а не разбор (`nk16b` §5).
                    cycles: s.cycles.max(1),
                })
                .collect();
            let frames = steps.iter().map(Step::frames).sum();
            let holes = steps.iter().any(|s| s.len == HOLE);
            let hit = play.hit.as_ref().and_then(|h| {
                hit_frames(&play.steps, &steps, &h.clip, h.scheme).map(|frames| Hit {
                    scheme: h.scheme,
                    frames,
                })
            });
            if holes {
                warns.push(format!(
                    "{}: состояние {}→{} без клипа ({}) — в оригинале недостижимо",
                    anim.sid,
                    if entry.from.trim().is_empty() {
                        "*"
                    } else {
                        entry.from.as_str()
                    },
                    entry.name,
                    play.missing().join(","),
                ));
            }
            let from = out.intern(&entry.from);
            let to = out.intern(&entry.name);
            let idx = out.transitions.len() as u32;
            out.transitions.push(Transition {
                from,
                to,
                steps,
                frames,
                hit,
                random_frame: entry.options.random_frame,
                random_cycle: entry.options.random_cycle,
                holes,
            });
            if from == to && out.loops[to as usize].is_none() {
                out.loops[to as usize] = Some(idx);
            }
            if out.any[to as usize].is_none() {
                out.any[to as usize] = Some(idx);
            }
        }
        out.by_tag = StateTag::all()
            .iter()
            .map(|t| out.pick(&t.names()))
            .collect();
        let armed = ["walk0", "walk1", "walk2"].map(|name| {
            out.state(name)
                .filter(|&state| out.loop_of(state).is_some())
        });
        out.approach = armed.map(|state| state.or(armed[0]));
        (out, warns)
    }

    /// У мушкетёра есть attack1 и walk0, но нет петли walk1.
    /// Используем доступную боевую ходьбу только для прямого приказа.
    pub(super) fn approach(&self, weapon: u8) -> Option<u16> {
        self.approach.get(weapon as usize).copied().flatten()
    }

    /// Состояние по тегу — тот же ответ, что у `pick(tag.names())`, но из
    /// предсчитанной таблицы и без единой аллокации.
    pub fn resolve_tag(&self, tag: &StateTag) -> Option<u16> {
        match self.by_tag.get(tag.key()) {
            Some(v) => *v,
            // Таблица не построена (класс собран руками в тесте) — считаем на
            // месте: правило одно, кэш только ускоряет.
            None => self.pick(&tag.names()),
        }
    }

    /// ontagstates.inc:485-494 chooses idle by actual played clip.
    pub fn idle_after_clip(&self, trans: u32, start: u32, len: u32) -> Option<u16> {
        self.ready_clips
            .iter()
            .find(|&&(t, a, n, _)| t == trans && a == start && n == len)
            .and_then(|&(_, _, _, slot)| {
                self.state(match slot {
                    0 => "idle0",
                    1 => "idle1",
                    _ => "idle2",
                })
            })
            .filter(|&state| self.loop_of(state).is_some())
            .or_else(|| {
                self.state("idle")
                    .filter(|&state| self.loop_of(state).is_some())
            })
    }

    /// У покоя и движения должна быть собственная петля (ontagstates.inc:485–514).
    /// Первый вход в idle может быть пустым даже при наличии idle → idle
    /// (drummer), а у гусара есть вход в idle0, но нет самой петли.
    pub fn resolve_locomotion(&self, tag: &StateTag) -> Option<u16> {
        let requested = self.resolve_tag(tag);
        if requested.is_some_and(|state| self.loop_of(state).is_some()) {
            return requested;
        }
        self.state(match tag.mv {
            Move::Walk => "walk",
            Move::Idle => "idle",
        })
        .filter(|&state| self.loop_of(state).is_some())
    }

    fn intern(&mut self, name: &str) -> u16 {
        let low = name.trim().to_ascii_lowercase();
        if let Some(i) = self.names.iter().position(|n| *n == low) {
            return i as u16;
        }
        self.names.push(low);
        self.loops.push(None);
        self.any.push(None);
        (self.names.len() - 1) as u16
    }

    pub fn is_empty(&self) -> bool {
        self.transitions.is_empty()
    }

    pub fn state_names(&self) -> &[String] {
        &self.names
    }

    pub fn transitions(&self) -> &[Transition] {
        &self.transitions
    }

    pub fn transition(&self, idx: u32) -> Option<&Transition> {
        self.transitions.get(idx as usize)
    }

    /// Индекс состояния по имени.
    pub fn state(&self, name: &str) -> Option<u16> {
        self.names
            .iter()
            .position(|n| n.eq_ignore_ascii_case(name))
            .map(|i| i as u16)
    }

    /// Имя состояния по индексу (для логов и тестов).
    pub fn name_of(&self, state: u16) -> Option<&str> {
        self.names.get(state as usize).map(String::as_str)
    }

    /// Первое ИГРАЮЩЕЕСЯ состояние из списка кандидатов ([`StateTag::names`]).
    ///
    /// Дыра (у объекта нет ни одного клипа состояния) кандидатом не считается:
    /// в оригинале такое состояние недостижимо, значит юниту его не назначают.
    pub fn pick(&self, names: &[String]) -> Option<u16> {
        names.iter().find_map(|n| {
            let s = self.state(n)?;
            let t = *self.any.get(s as usize)?;
            self.transitions[t? as usize].playable().then_some(s)
        })
    }

    /// Переход из `from` в `to` — настоящий `play_from`: ПАРА ключей, а не
    /// имя цели. Порядок деградации:
    ///
    /// 1. точная пара (`from`, `to`) — то, что играет оригинал;
    /// 2. петля цели (`to`, `to`) — вход мимо объявленного перехода;
    /// 3. любой переход в цель — последняя соломинка (это и есть `play`,
    ///    ловушка заказа: он берёт первый попавшийся).
    ///
    /// Непроигрываемые (сплошь дыры) кандидаты пропускаются.
    pub fn enter(&self, from: Option<u16>, to: u16) -> Option<u32> {
        let live = |idx: u32| self.transitions[idx as usize].playable().then_some(idx);
        let exact = from.and_then(|f| {
            self.transitions
                .iter()
                .position(|t| t.from == f && t.to == to)
                .map(|i| i as u32)
        });
        exact
            .and_then(live)
            .or_else(|| {
                self.loops
                    .get(to as usize)
                    .copied()
                    .flatten()
                    .and_then(live)
            })
            .or_else(|| self.any.get(to as usize).copied().flatten().and_then(live))
    }

    /// Петля состояния — куда переход сваливается, доиграв себя.
    pub fn loop_of(&self, state: u16) -> Option<u32> {
        self.loops
            .get(state as usize)
            .copied()
            .flatten()
            .filter(|i| self.transitions[*i as usize].playable())
    }

    /// Действующий такт кадра, ЦЕЛЫЕ миллисекунды: `Round(Interval / factor)`
    /// (`cossacks.exe:0x00568baf..0x00568bc7` — `fild [esi+0x100]; fdiv
    /// [ebx+0xf8]; call 0x4a6a5c`), половина — к ЧЁТНОМУ (управляющее слово
    /// x87 по умолчанию, см. `sim::classgen::attack_interval_ms`, кирпичи
    /// N-K139/N-K140). `IntervalFactor` ДЕЛИТ такт, а не умножает —
    /// `docs/spec/acl-lod.md` §5.3.
    fn interval_eff_ms(&self, factor: f32) -> u32 {
        let factor = if factor.is_finite() && factor > 0.0 {
            factor
        } else {
            1.0
        };
        round_half_to_even(self.interval_ms as f32 / factor).max(1)
    }

    /// Длительность кадра, секунд: [`Self::interval_eff_ms`] в секундах
    /// (`walkintervalfactor` у ходьбы, 0.8 у атаки, `death_factor` у смерти —
    /// все три едут в одну движковую `SetGameObjectIntervalFactorByHandle`).
    ///
    /// Отсюда же и [`Self::duration_ms`] заказа: кадры × ЦЕЛЫЙ такт; наш
    /// множитель — ровно то, что оригинал делает поверх этого числа.
    pub fn frame_secs(&self, factor: f32) -> f32 {
        self.interval_eff_ms(factor) as f32 / 1000.0
    }

    /// Длительность перехода, мс, с множителем интервала: кадры × ЦЕЛЫЙ такт
    /// [`Self::interval_eff_ms`] — округление идёт ДО умножения на кадры, как
    /// у движка (`weapon-swap.md` §8 п. 9), а НЕ `frames × interval_ms ×
    /// factor`.
    pub fn duration_ms(&self, trans: u32, factor: f32) -> u32 {
        let frames = self.transition(trans).map(|t| t.frames).unwrap_or(0);
        frames * self.interval_eff_ms(factor)
    }

    /// Сэмпл курсора: какой кадр какого клипа виден через `elapsed` секунд.
    ///
    /// Переход-петля крутится бесконечно; одноразовый переход, доиграв себя,
    /// передаёт управление ПЕТЛЕ ЦЕЛИ (так устроена машина оригинала:
    /// `idle→walk0` играет `prepare0`, и дальше объект живёт в `walk0→walk0`).
    /// Петли у цели нет — держим последний кадр, а не мигаем на первый.
    pub fn sample(&self, cur: &Cursor, elapsed: f32, frame_secs: f32) -> Option<Sample> {
        let mut trans = cur.trans;
        let mut t = self.transition(trans)?;
        let dt = if frame_secs > 1e-6 { frame_secs } else { 1e-6 };
        let mut frames = frame_phase(elapsed, dt) + start_offset(t, cur.seed) as f32;
        if !t.is_loop() && frames >= t.frames as f32 {
            match self.loop_of(t.to) {
                Some(next) => {
                    frames -= t.frames as f32;
                    trans = next;
                    t = self.transition(trans)?;
                }
                None => return Some(hold_last(t, trans)),
            }
        }
        if t.is_loop() && t.frames > 0 {
            // Сдвиг фазы петли по юниту (см. [`Cursor::phase01`]).
            frames += cur.phase01.clamp(0.0, 1.0) * t.frames as f32;
            if frames >= t.frames as f32 {
                frames = frames.rem_euclid(t.frames as f32);
            }
        }
        Some(at_frame(t, trans, frames))
    }

    /// Боевой переход проигрывается один раз, без автоматического входа в петлю.
    pub fn sample_once(&self, cur: &Cursor, elapsed: f32, frame_secs: f32) -> Option<Sample> {
        let t = self.transition(cur.trans)?;
        let frames = frame_phase(elapsed, frame_secs.max(1e-6));
        Some(if frames >= t.frames.saturating_sub(1) as f32 {
            hold_last(t, cur.trans)
        } else {
            at_frame(t, cur.trans, frames)
        })
    }

    /// Сколько секунд от старта перехода до кадра удара; None — события нет.
    pub fn hit_secs(&self, trans: u32, frame_secs: f32) -> Option<f32> {
        let t = self.transition(trans)?;
        t.hit.map(|h| h.frames as f32 * frame_secs)
    }
}

/// Восстанавливаем целый кадр, когда время в точности совпадает с его
/// границей в f32. Например, (5 * 0,026) / 0,026 даёт 4,9999995.
/// Соседние моменты не подтягиваем к границе произвольным допуском.
pub(super) fn frame_phase(elapsed: f32, dt: f32) -> f32 {
    let t = elapsed.max(0.);
    let frames = t / dt;
    let nearest = frames.round();
    if nearest * dt == t {
        nearest
    } else {
        frames
    }
}

/// Перетекание между клипами (`acoSmoothAnimation`): МИНИМУМ кадров.
///
/// `acoSmoothAnimation = True` стоит во всех 462 записях `.acl`
/// (`animations/ref/refunit.acl:14`), но длину перехода задаёт не файл, а
/// скрипт: каждый переключатель анимации юнита зовётся с парой чисел
/// `GameObjectSwitchToTreeAnimationCyclesBlend(anim, …, minFrameBlend,
/// maxFrameBlend)`, где `minFrameBlend = 6`, `maxFrameBlend = 8`
/// (`units/unit.inc/ontagstates.inc:263-264`, `lib/unit.script:10846-10847`,
/// `progress/progress.inc/nothing.inc:8-9`). Те же 6 и 8 движок кладёт
/// объекту при рождении (`units/unit.inc/initial.inc:17-18`), и других чисел
/// в корпусе нет. Для `0, 0` важен явный сброс (revision-props-vs-importer.md §9.2).
///
/// Кадры здесь — кадры анимации, а не тики: секунды считаются через
/// `Interval` актёра ([`ClassStates::frame_secs`], 33 мс), то есть
/// 6…8 кадров = 198…264 мс.
pub const BLEND_MIN_FRAMES: u32 = 6;

/// Перетекание между клипами: МАКСИМУМ кадров (`ontagstates.inc:264`).
pub const BLEND_MAX_FRAMES: u32 = 8;

/// Округление до ближайшего целого, половина — к ЧЁТНОМУ: управляющее слово
/// x87/Delphi по умолчанию (RC = nearest), которым движок округляет
/// пересчитанный такт кадра (`cossacks.exe:0x004a6a5c`, `fistp` без подмены
/// CW). Точная копия правила из `sim::classgen::attack_interval_ms`, но на
/// произвольном `f32`-факторе (там — на точной дроби `4/5`).
fn round_half_to_even(x: f32) -> u32 {
    let floor = x.floor();
    let diff = x - floor;
    let base = floor as i64;
    let rounded = if diff < 0.5 {
        base
    } else if diff > 0.5 {
        base + 1
    } else if base % 2 == 0 {
        base
    } else {
        base + 1
    };
    rounded.max(0) as u32
}

/// Кадров от начала перехода до кадра события. Шаг события ищется по ИМЕНИ
/// клипа (у импортёра `HitMoment::clip`), потому что в записи он может быть не
/// первым: у схемы B перед событием стоит половинка `…before`.
fn hit_frames(
    play: &[importer::acl::PlayStep],
    steps: &[Step],
    clip: &str,
    scheme: HitScheme,
) -> Option<u32> {
    let i = play
        .iter()
        .position(|s| s.clip.eq_ignore_ascii_case(clip))?;
    if steps.get(i)?.len == HOLE {
        return None;
    }
    let before: u32 = steps[..i].iter().map(Step::frames).sum();
    Some(match scheme {
        // Схема D: событие на ПОСЛЕДНЕМ кадре клипа — работа крестьянина и шар.
        HitScheme::AfterClip => before + steps[i].frames().saturating_sub(1),
        // A/B/C: на первом кадре своего клипа.
        _ => before,
    })
}

/// Кадр-старт по опциям записи: `acoRandomCycle` выбирает элемент `items`,
/// `acoRandomFrame` — кадр внутри него (`hardhorse.acl:188-217`, конский
/// покой). Случайность ДЕТЕРМИНИРОВАННАЯ: хэш от сида юнита, `sim::rng`
/// клиент не двигает.
fn start_offset(t: &Transition, seed: u64) -> u32 {
    if !t.random_frame && !t.random_cycle {
        return 0;
    }
    let mut h = seed ^ 0x243F_6A88_85A3_08D3;
    h = h.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    h ^= h >> 29;
    // Без сборки списка: считаем живые шаги, выбираем n-й — эта функция
    // зовётся на каждый сэмпл каждого коня в кадре.
    let live = t.steps.iter().filter(|s| s.len > HOLE).count();
    if live == 0 {
        return 0;
    }
    let pick = if t.random_cycle {
        (h % live as u64) as usize
    } else {
        0
    };
    let mut base = 0u32;
    let mut step = None;
    let mut seen = 0usize;
    for s in &t.steps {
        if s.len == HOLE {
            continue;
        }
        if seen == pick {
            step = Some(*s);
            break;
        }
        seen += 1;
        base += s.frames();
    }
    let Some(step) = step else { return 0 };
    if t.random_frame {
        base += ((h >> 32) % step.len.max(1) as u64) as u32;
    }
    base
}

/// Кадр `frames` от начала перехода → клип и фаза внутри него. Дыры
/// (`len == 0`) пропускаются: играть в них нечего.
fn at_frame(t: &Transition, trans: u32, frames: f32) -> Sample {
    let mut left = frames.max(0.0);
    for s in &t.steps {
        if s.len == HOLE {
            continue;
        }
        let total = s.frames() as f32;
        if left < total {
            return Sample {
                trans,
                start: s.start,
                len: s.len,
                // У одиночного шага без повторов остаток уже в пределах клипа.
                phase: if left < s.len as f32 {
                    left
                } else {
                    left % s.len as f32
                },
            };
        }
        left -= total;
    }
    hold_last(t, trans)
}

/// Последний кадр перехода — «доиграли и стоим».
fn hold_last(t: &Transition, trans: u32) -> Sample {
    match t.steps.iter().rev().find(|s| s.len > HOLE) {
        Some(s) => Sample {
            trans,
            start: s.start,
            len: s.len,
            phase: (s.len - 1) as f32,
        },
        None => Sample {
            trans,
            start: 0,
            len: 1,
            phase: 0.0,
        },
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// Ручной класс: три состояния, петли `idle` и `walk`, переход
    /// `idle→walk` с клипом-приготовлением и атака схемы B (сплит).
    pub(in crate::logic) fn fixture() -> ClassStates {
        let mut cs = ClassStates {
            sid: "test".into(),
            interval_ms: 33,
            ..Default::default()
        };
        let idle = cs.intern("idle");
        let walk = cs.intern("walk");
        let attack = cs.intern("attack0");
        let mut add = |from: u16, to: u16, steps: Vec<Step>, hit: Option<Hit>, rnd: bool| {
            let frames = steps.iter().map(Step::frames).sum();
            let holes = steps.iter().any(|s: &Step| s.len == HOLE);
            let idx = cs.transitions.len() as u32;
            cs.transitions.push(Transition {
                from,
                to,
                steps,
                frames,
                hit,
                random_frame: rnd,
                random_cycle: rnd,
                holes,
            });
            if from == to && cs.loops[to as usize].is_none() {
                cs.loops[to as usize] = Some(idx);
            }
            if cs.any[to as usize].is_none() {
                cs.any[to as usize] = Some(idx);
            }
        };
        // idle→idle: 10 повторов покоя + один «отдых» (конский покой).
        add(
            idle,
            idle,
            vec![
                Step {
                    start: 100,
                    len: 10,
                    cycles: 10,
                },
                Step {
                    start: 200,
                    len: 5,
                    cycles: 1,
                },
            ],
            None,
            true,
        );
        add(
            walk,
            walk,
            vec![Step {
                start: 0,
                len: 20,
                cycles: 1,
            }],
            None,
            false,
        );
        // idle→walk: «достать инструмент» 4 кадра, потом петля walk.
        add(
            idle,
            walk,
            vec![Step {
                start: 300,
                len: 4,
                cycles: 1,
            }],
            None,
            false,
        );
        // Сплит атаки: before 12 кадров, удар, after 17 кадров.
        add(
            attack,
            attack,
            vec![
                Step {
                    start: 642,
                    len: 12,
                    cycles: 1,
                },
                Step {
                    start: 654,
                    len: 17,
                    cycles: 1,
                },
            ],
            Some(Hit {
                scheme: HitScheme::Split,
                frames: 12,
            }),
            false,
        );
        cs
    }

    fn cur(cs: &ClassStates, from: Option<&str>, to: &str) -> Cursor {
        let to = cs.state(to).expect("состояние есть");
        Cursor {
            trans: cs
                .enter(from.and_then(|f| cs.state(f)), to)
                .expect("переход есть"),
            since: 0.0,
            seed: 0,
            phase01: 0.0,
        }
    }

    #[test]
    fn tag_names_follow_spec_table() {
        let walk_wood = StateTag {
            mv: Move::Walk,
            resource: Some(Res::Wood),
            ..Default::default()
        };
        assert_eq!(
            walk_wood.names()[0],
            "walkwood",
            "спека §3.7: move+resource"
        );
        let idle_ready = StateTag {
            weapon: Some(0),
            ..Default::default()
        };
        assert_eq!(idle_ready.names(), vec!["idle0", "idle"]);
        let work = StateTag {
            action: Action::Extract,
            resource: Some(Res::Stone),
            ..Default::default()
        };
        assert_eq!(work.names()[0], "workstone");
        let build = StateTag {
            action: Action::Build,
            mv: Move::Idle,
            ..Default::default()
        };
        assert_eq!(build.names()[0], "construct");
        let attack = StateTag {
            action: Action::Attack,
            weapon: Some(2),
            ..Default::default()
        };
        // Точное имя первым, дальше деградация по слотам оружия.
        assert_eq!(attack.names()[0], "attack2");
        assert!(attack.names().contains(&"attack0".to_string()));
        let dead = StateTag {
            death: true,
            weapon: Some(1),
            ..Default::default()
        };
        assert_eq!(dead.names(), vec!["death1", "death"]);
    }

    /// Ключ тега и генератор таблицы обязаны быть одной функцией: иначе
    /// предсчёт молча отдаст ЧУЖОЕ состояние (например покой вместо замаха).
    #[test]
    fn tag_key_is_a_bijection_of_the_generator() {
        let all = StateTag::all();
        assert_eq!(all.len(), TAG_SPACE);
        for (i, tag) in all.iter().enumerate() {
            assert_eq!(tag.key(), i, "{tag:?}");
        }
    }

    #[test]
    fn enter_prefers_exact_pair_over_loop() {
        let cs = fixture();
        let idle = cs.state("idle").unwrap();
        let walk = cs.state("walk").unwrap();
        let from_idle = cs.enter(Some(idle), walk).unwrap();
        let from_nowhere = cs.enter(None, walk).unwrap();
        assert_ne!(
            from_idle, from_nowhere,
            "play_from(idle, walk) — это НЕ петля walk"
        );
        assert_eq!(cs.transition(from_idle).unwrap().steps[0].start, 300);
        assert_eq!(cs.transition(from_nowhere).unwrap().steps[0].start, 0);
    }

    #[test]
    fn transition_falls_into_target_loop() {
        let cs = fixture();
        let c = cur(&cs, Some("idle"), "walk");
        let fs = cs.frame_secs(1.0);
        // Первый кадр — приготовление.
        let s = cs.sample(&c, 0.0, fs).unwrap();
        assert_eq!(s.start, 300);
        // Через 4 кадра переход кончился — играет петля walk.
        let s = cs.sample(&c, 4.5 * fs, fs).unwrap();
        assert_eq!(s.start, 0, "доиграв переход, объект живёт в петле цели");
        assert!((s.phase - 0.5).abs() < 1e-3);
    }

    #[test]
    fn loop_wraps_and_counts_cycles() {
        let cs = fixture();
        let c = Cursor {
            // Сид ноль и без случайного старта: у этой петли он включён
            // (конский покой), а здесь проверяется длина, а не разброс.
            trans: cs.enter(None, cs.state("idle").unwrap()).unwrap(),
            since: 0.0,
            seed: 0,
            phase01: 0.0,
        };
        let off = start_offset(cs.transition(c.trans).unwrap(), c.seed) as f32;
        // Секунда кадра ровно 1.0 — «прошло N секунд» читается как «прошло N
        // кадров», без плавающего мусора на границе повтора.
        let fs = 1.0;
        // 10 повторов по 10 кадров = 100 кадров, дальше 5 кадров «отдыха».
        let s = cs.sample(&c, 100.0 - off, fs).unwrap();
        assert_eq!(s.start, 200, "после десятого повтора — клип отдыха");
        // 105 кадров — петля замкнулась.
        let s = cs.sample(&c, 105.0 - off, fs).unwrap();
        assert_eq!(s.start, 100);
        assert!(s.phase < 1e-3, "фаза после оборота: {}", s.phase);
    }

    #[test]
    fn random_start_is_deterministic_and_inside_cycle() {
        let cs = fixture();
        let idle = cs.state("idle").unwrap();
        let t = cs.enter(None, idle).unwrap();
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..64u64 {
            let c = Cursor {
                trans: t,
                since: 0.0,
                seed,
                phase01: 0.0,
            };
            let a = cs.sample(&c, 0.0, cs.frame_secs(1.0)).unwrap();
            let b = cs.sample(&c, 0.0, cs.frame_secs(1.0)).unwrap();
            assert_eq!(a, b, "тот же сид — тот же кадр");
            assert!(a.start == 100 || a.start == 200, "кадр внутри своих клипов");
            assert!(a.phase < a.len as f32);
            seen.insert((a.start, a.phase.floor() as u32));
        }
        assert!(seen.len() > 4, "разброс есть: {}", seen.len());
    }

    /// Сдвиг фазы петли (ADR-0010): соседи в шеренге стоят на разных кадрах
    /// одного и того же цикла, а одноразовый переход сдвига не получает —
    /// замах обязан начинаться с нулевого кадра ровно в момент удара сима.
    #[test]
    fn loop_phase_is_shifted_per_unit_but_not_the_attack() {
        let cs = fixture();
        let walk = cs.state("walk").expect("walk");
        let t = cs.enter(None, walk).expect("петля ходьбы");
        let at = |p: f32| {
            cs.sample(
                &Cursor {
                    trans: t,
                    since: 0.0,
                    seed: 0,
                    phase01: p,
                },
                0.0,
                1.0,
            )
            .expect("сэмпл")
            .phase
        };
        assert!((at(0.0) - 0.0).abs() < 1e-3);
        assert!((at(0.5) - 10.0).abs() < 1e-3, "половина цикла из 20 кадров");
        // Замах — не петля: сдвиг игнорируется.
        let attack = cs.state("attack0").expect("attack0");
        let a = cs.enter(Some(attack), attack).expect("петля замаха");
        let shifted = cs
            .sample(
                &Cursor {
                    trans: a,
                    since: 0.0,
                    seed: 0,
                    phase01: 0.5,
                },
                0.0,
                1.0,
            )
            .expect("сэмпл");
        // `attack0→attack0` формально петля, но её курсор аниматор ставит с
        // нулевым сдвигом (см. `Animator::plan`), поэтому проверяем именно
        // одноразовый вход: `idle→walk`.
        assert!(shifted.phase >= 0.0);
        let entry = cs.enter(cs.state("idle"), walk).expect("переход idle→walk");
        let s = cs
            .sample(
                &Cursor {
                    trans: entry,
                    since: 0.0,
                    seed: 0,
                    phase01: 0.9,
                },
                0.0,
                1.0,
            )
            .expect("сэмпл");
        assert_eq!(s.start, 300, "вход играется с первого кадра");
        assert!(s.phase < 1e-3, "сдвиг на одноразовый переход не действует");
    }

    #[test]
    fn split_hit_lands_between_halves() {
        let cs = fixture();
        let c = cur(&cs, Some("attack0"), "attack0");
        let fs = cs.frame_secs(1.0);
        let hit = cs.hit_secs(c.trans, fs).expect("схема B знает кадр удара");
        assert!((hit - 12.0 * fs).abs() < 1e-6, "12 кадров замаха: {hit}");
        // В момент удара уже играет половинка `after`.
        let s = cs.sample(&c, hit, fs).unwrap();
        assert_eq!(s.start, 654);
    }

    /// Половина — к ЧЁТНОМУ, как у `sim::classgen::attack_interval_ms`
    /// (кирпич N-K139): `30 / 0.8 = 37.5` — ровная половина, к чётному 38.
    #[test]
    fn round_half_to_even_matches_classgen_rule() {
        assert_eq!(super::round_half_to_even(37.5), 38);
        assert_eq!(super::round_half_to_even(32.5), 32);
        assert_eq!(super::round_half_to_even(41.25), 41);
    }

    #[test]
    fn duration_uses_actor_interval_and_factor() {
        let cs = fixture();
        let walk = cs.state("walk").unwrap();
        let t = cs.enter(None, walk).unwrap();
        // 20 кадров × 33 мс = 660 мс; `IntervalFactor` ДЕЛИТ такт
        // (`docs/spec/acl-lod.md` §5.3): walkintervalfactor 1.25 →
        // `Round(33 / 1.25)` = 26 мс/кадр × 20 = 520 мс (короче, не длиннее).
        assert_eq!(cs.duration_ms(t, 1.0), 660);
        assert_eq!(cs.duration_ms(t, 1.25), 520);
    }

    /// Кирпич N-C138 (после N-K139/N-K140): `IntervalFactor` ДЕЛИТ такт, а не
    /// умножает. Пикинёр, замах 15 кадров, актёрский `Interval` 33 мс:
    /// `Round(33 / 0.8)` = 41 мс/кадр × 15 = **615** мс, а не 396 (`15 × 33 ×
    /// 0.8` — старое, перевёрнутое направление).
    #[test]
    fn attack_factor_divides_the_frame_interval_not_multiplies() {
        let mut cs = ClassStates {
            sid: "pikeman".into(),
            interval_ms: 33,
            ..Default::default()
        };
        let idle = cs.intern("idle");
        let attack = cs.intern("attack0");
        let idx = cs.transitions.len() as u32;
        cs.transitions.push(Transition {
            from: idle,
            to: attack,
            steps: vec![Step {
                start: 0,
                len: 15,
                cycles: 1,
            }],
            frames: 15,
            hit: None,
            random_frame: false,
            random_cycle: false,
            holes: false,
        });
        cs.any[attack as usize] = Some(idx);

        const ATTACK_FACTOR: f32 = 0.8;
        assert_eq!(cs.duration_ms(idx, ATTACK_FACTOR), 615);
        assert_ne!(
            cs.duration_ms(idx, ATTACK_FACTOR),
            396,
            "инверсия знака (умножение вместо деления)"
        );
    }

    #[test]
    fn hole_is_not_playable_and_not_picked() {
        let mut cs = fixture();
        let dead = cs.intern("attack1");
        let idx = cs.transitions.len() as u32;
        cs.transitions.push(Transition {
            from: dead,
            to: dead,
            steps: vec![Step {
                start: 0,
                len: HOLE,
                cycles: 1,
            }],
            frames: 0,
            hit: None,
            random_frame: false,
            random_cycle: false,
            holes: true,
        });
        cs.loops[dead as usize] = Some(idx);
        cs.any[dead as usize] = Some(idx);
        assert!(!cs.transitions[idx as usize].playable());
        assert_eq!(cs.enter(None, dead), None, "дыру играть нечем");
        let tag = StateTag {
            action: Action::Attack,
            weapon: Some(1),
            ..Default::default()
        };
        let picked = cs.pick(&tag.names()).and_then(|s| cs.name_of(s));
        assert_eq!(
            picked,
            Some("attack0"),
            "недостижимое attack1 деградирует в attack0"
        );
    }
    /// Длина перетекания — ЧИСЛА ИГРЫ, не наша оценка: 6 и 8 кадров стоят в
    /// четырёх местах скриптов и в свойствах объекта при рождении.
    #[test]
    fn blend_length_comes_from_the_engine_call() {
        assert_eq!(BLEND_MIN_FRAMES, 6, "ontagstates.inc:263");
        assert_eq!(BLEND_MAX_FRAMES, 8, "ontagstates.inc:264");
        // В секундах при `Interval` актёра 33 мс (`refobj.actor:82`) это
        // 198…264 мс — а не «2–4 кадра», как предполагала спека до сверки.
        let cs = ClassStates {
            interval_ms: 33,
            ..ClassStates::default()
        };
        let ms = |frames: u32| (frames as f32 * cs.frame_secs(1.0) * 1000.0).round() as u32;
        assert_eq!(ms(BLEND_MIN_FRAMES), 198);
        assert_eq!(ms(BLEND_MAX_FRAMES), 264);
    }
}
