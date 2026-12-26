//! Эффекты СМЕРТИ и ПОВРЕЖДЕНИЯ здания: взрыв обломков, звук `deathbld`, дым
//! горящих точек (`docs/spec/world-effects.md` §3.3-3.4, §4.2-4.3).
//!
//! Здесь — только решения («взрывать ли», «сколько точек горит», «куда лететь
//! обломку»), без Bevy и без ассетов: сущности ставит [`crate::worldfx`]
//! клиента. Стадии руин живут рядом, в [`crate::logic::construct`] (кирпич
//! N-C7) — этот модуль их не дублирует.
//!
//! # Три гейта смерти здания
//!
//! Оригинал решает ТРИЖДЫ и по-разному, поэтому все три условия выписаны
//! отдельными функциями:
//!
//! 1. **Звук** `gc_snd_ind_deathbld` (`building.inc/ontagstates.inc:84-85`):
//!
//!    ```pascal
//!    if (gSoundManager.bprocess) and (not gbool_gui_gatefinished) and
//!       (objprop.usage <> gc_obj_usage_weakwall) then
//!       _unit_RequestPlaySound(myHnd, gc_snd_ind_deathbld);
//!    ```
//!
//!    То есть кадр, в котором апгрейд доделал ворота, молчит про ЛЮБУЮ смерть
//!    здания (флаг глобальный и живёт весь кадр GUI — тот же
//!    `gbool_gui_gatefinished`, что гасит строку потерь в ленте,
//!    `miscext2.script:4253`), а частокол (`weakwall`) не звучит никогда.
//!
//! 2. **Вызов взрыва** (`ontagstates.inc:309-311`): старое состояние —
//!    `essential_none` (готовое здание) ЛИБО `essential_birth` с визуальной
//!    стадией 2/3, то есть недострой меньше 50 % рассыпается беззвучно и без
//!    обломков.
//!
//! 3. **Сам взрыв** (`unit.script:11427-11429`): здание, кроме `weakwall`
//!    (корабль — кроме рыбацкого), и `(not gbool_gui_gatefinished) or (usage <>
//!    gc_obj_usage_hardwall)` — гейт ворот здесь УЖЕ, чем у звука: в кадре
//!    достройки ворот молчат только каменные стены, обычное здание, погибшее в
//!    тот же кадр, взрывается как ни в чём не бывало.
//!
//! # Чего здесь нет
//!
//! Урона от обломка. В оригинале `debrisstone` — настоящий снаряд с уроном 300
//! (`weapon.script:381`), то есть смерть здания добивает всё вокруг; у нас
//! обломки чисто визуальны, потому что снаряды рождает ядро, а ядро правит
//! другой агент. Это долг ядра, а не отступление клиента.

use crate::logic::construct;
use sim::building::{USAGE_HARDWALL, USAGE_WEAKWALL};

/// Визуальная стадия недостроя, начиная с которой смерть даёт взрыв:
/// `visual_stage_2` (`ontagstates.inc:310`), то есть `floor(progress*4) >= 2`,
/// то есть прогресс ≥ 0.5 (`world-effects.md` §4.2).
pub const EXPLOSION_MIN_STAGE: u8 = 2;

/// Условие ВЫЗОВА взрыва по состоянию здания в момент смерти
/// (`ontagstates.inc:309-311`): готовое — всегда, недострой — со стадии 2.
///
/// НЕ ПЕРЕНЕСЕН третий конъюнкт того же условия — `iVisual <>
/// gc_statetag_visual_hide` (`:309`): визуального тега «спрятан» у клиента нет
/// вовсе (в оригинале его носит объект внутри шахты или транспорта), и в спеке
/// `world-effects.md` §3.3 он тоже не разобран. Долг разведки: выяснить, бывает
/// ли `visual_hide` у ЗДАНИЯ, и если бывает — здесь появится ещё один гейт.
pub fn explosion_stage_ok(built: bool, progress: f32) -> bool {
    built || construct::under_stage(progress) >= EXPLOSION_MIN_STAGE
}

/// Взрывается ли здание при смерти: [`explosion_stage_ok`] плюс оба гейта
/// самого `_unit_DoExplosion` (`unit.script:11427`, `:11429`).
pub fn explodes(built: bool, progress: f32, usage: i64, gate_finished: bool) -> bool {
    explosion_stage_ok(built, progress)
        && usage != USAGE_WEAKWALL
        && (!gate_finished || usage != USAGE_HARDWALL)
}

/// Звучит ли `deathbld` (`ontagstates.inc:84`). Гейт ворот здесь шире, чем у
/// взрыва: молчат ВСЕ здания кадра, а не только каменные стены.
pub fn death_sound(usage: i64, gate_finished: bool) -> bool {
    !gate_finished && usage != USAGE_WEAKWALL
}

/// Был ли между двумя сравниваемыми копиями мира тик, в котором апгрейд
/// доделал ворота, — кадровый `gbool_gui_gatefinished` клиента.
///
/// Считается по МОНОТОННОМУ `World::gate_events`, а не по однотиковому
/// `World::gate_finished`, и именно поэтому переживает пропуск тиков: кадр
/// сравнивает снимки зданий с частотой кадра, а копия мира до кадра доезжает
/// не с каждого тика (буфер темпа, догон `budget = 2`, `CatchingUp`
/// чистит очередь тиков совсем). Аргументы — значения счётчика в ТОЙ ЖЕ паре
/// копий, из которой взяты сравниваемые снимки зданий, иначе гейт снова
/// разъедется по каналам (кирпич N-C55).
///
/// У оригинала этой функции нет и быть не может: там флаг, его взвод
/// (player.script:1587) и все три читателя живут в одном кадре GUI и гаснет он
/// в конце того же кадра (doprogress.inc:1737). Наблюдаемое поведение — то же.
pub fn gate_frame(prev_events: u64, curr_events: u64) -> bool {
    prev_events != curr_events
}

/// Попыток обломка на клетку маски (`unit.script:11475`).
pub const DEBRIS_TRIES: u8 = 4;
/// Вероятность попытки (`unit.script:11477`).
pub const DEBRIS_CHANCE: f32 = 0.33;
/// Сторона клетки маски в тайлах: маска коллизий — полутайловая, обход
/// `unit.script:11464-11472` делит смещение клетки пополам.
pub const MASK_CELL: f32 = 0.5;
/// Шаг четверти внутри клетки и её смещение от угла
/// (`unit.script:11480-11481`): четыре четверть-центра полуклетки.
pub const QUARTER: f32 = 0.25;
pub const QUARTER_BIAS: f32 = 0.125;
/// Постоянная добавка к высоте рождения обломка («magic number, same as in
/// C1», `unit.script:11488`).
pub const DEBRIS_BASE_HEIGHT: f32 = 0.3;
/// Коэффициенты высоты: доля AABB здания и «глубинная» поправка
/// (`unit.script:11482-11487`).
pub const DEBRIS_AABB_BIAS: f32 = 0.675;
pub const DEBRIS_AABB_FACTOR: f32 = 0.5;
pub const DEBRIS_DEPTH_FACTOR: f32 = 0.4;

/// `aabbheight` взрыва (`unit.script:11436-11438`):
///
/// ```pascal
/// GetGameObjectCustomBoundingAABBByHandle(hnd, minx, miny, minz, maxx, maxy, maxz);
/// if (miny>0) then miny := 0;
/// var aabbheight : Float = maxy-miny;
/// ```
///
/// Это АВТОРСКИЙ габарит из `.prop` (`CustomBoundingAABBMin/Max`), а не
/// габарит меша: сеттер `SetGameObjectCustomBoundingAABB*` зданиям не зовётся
/// нигде (только юнитам и снарядам, `units/unit.inc/initial.inc:55`), значит у
/// здания в движке лежит ровно то, что записано в файле. У австрийского барака
/// это `ausbar.prop:65-70`: `Min.Y = 0.05`, `Max.Y = 2.45` ⇒ 2.45 тайла. Числа
/// в тайлах и на `DefaultScale` НЕ множатся (`importer::load_shape`).
pub fn aabb_height(min_y: f32, max_y: f32) -> f32 {
    (max_y - min_y.min(0.0)).max(0.0)
}

/// Что рождается в точке: `gDestructListBuilding = [debrisstone, debrisstone,
/// PUEXPBUILDINGDEATH]` (`weapon.script:614-617`) — две трети каменный обломок,
/// треть взрыв.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DebrisKind {
    /// `debrisstone`: летящий меш с гравитацией 3 и шлейфом `fragtrail`
    /// (`weapon.script:381`, `:439`).
    Stone,
    /// `PUEXPBUILDINGDEATH`: взрыв `grenadeexp` с детьми `POINTOTVZRIV` 30…40
    /// (`weapon.script:367`, `:554`).
    Blast,
}

/// Список разрушения здания в порядке оригинала — из него берётся равновероятный
/// элемент (`unit.script:11489-11490`).
pub const DESTRUCT_LIST_BUILDING: [DebrisKind; 3] =
    [DebrisKind::Stone, DebrisKind::Stone, DebrisKind::Blast];

/// Одна точка рождения обломка: мировые тайлы сима (x, y) и высота над землёй.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Debris {
    pub x: f32,
    pub y: f32,
    /// `explY − py`: высота над основанием здания, тайлы.
    pub height: f32,
    pub kind: DebrisKind,
}

/// Поток «случайных» чисел клиента — тот же приём, что у трупов
/// ([`crate::logic::anim::death_factor`]): splitmix64 от сида, потому что
/// клиент не имеет права двигать `sim::rng`. Оригинал засевает движковый
/// генератор ключом объекта (`SetRandomKey(floor(uniqrnd*gc_MaxInt))`,
/// `unit.script:11453`) ровно с той же целью — чтобы обломки у всех клиентов
/// легли одинаково.
#[derive(Clone, Debug)]
pub struct FxRng(u64);

impl FxRng {
    pub fn new(seed: u64) -> Self {
        FxRng(seed ^ 0x9E37_79B9_7F4A_7C15)
    }

    /// Следующее «случайное» в [0, 1) — аналог `RandomExt` оригинала.
    pub fn next_f32(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut h = self.0;
        h ^= h >> 30;
        h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
        h ^= h >> 27;
        h = h.wrapping_mul(0x94D0_49BB_1331_11EB);
        h ^= h >> 31;
        (h >> 40) as f32 / 16_777_216.0
    }
}

/// Сид взрыва здания: `BuildingId` погибшего (`uniqrnd` объекта у оригинала).
pub fn debris_seed(id: sim::BuildingId) -> u64 {
    ((id.index as u64) << 32) | id.generation as u64
}

/// Точки рождения обломков по маске здания (`unit.script:11459-11492`).
///
/// * `cells` — [`sim::building::Footprint::cells`]: смещения занятых полуклеток
///   от якорной, в полуклетках;
/// * `(bx, by)` — центр якорной полуклетки в тайлах сима;
/// * `aabb_h` — высота AABB здания в тайлах (`maxy − min(miny, 0)`,
///   `unit.script:11436-11438`);
/// * `(map_w, map_h)` — размер карты в тайлах: обломок за краем не рождается
///   (`unit.script:11478`).
///
/// Отличие от буквы оригинала ровно одно: карта у нас начинается в нуле, а не в
/// центре (`explX ∈ [−mapW/2, mapW/2]` против нашего `[0, map_w]`), — это
/// разница систем координат, а не поведения.
pub fn debris_spawns(
    cells: &[(i16, i16)],
    bx: f32,
    by: f32,
    aabb_h: f32,
    map_w: f32,
    map_h: f32,
    rng: &mut FxRng,
) -> Vec<Debris> {
    let mut out = Vec::new();
    for &(dx, dy) in cells {
        // Центр клетки маски: полуклетки от якоря (`unit.script:11464-11472`
        // делает то же самое, только считает от края маски).
        let cx = bx + dx as f32 * MASK_CELL;
        let cy = by + dy as f32 * MASK_CELL;
        for k in 0..DEBRIS_TRIES {
            if rng.next_f32() >= DEBRIS_CHANCE {
                continue;
            }
            if cx < 0.0 || cx > map_w || cy < 0.0 || cy > map_h {
                continue;
            }
            // `Floor(2*x)/2 + 0.125 + 0.25*(k div 2)` — четверть-центры клетки.
            let x = (cx * 2.0).floor() * MASK_CELL + QUARTER_BIAS + (k / 2) as f32 * QUARTER;
            let y = (cy * 2.0).floor() * MASK_CELL + QUARTER_BIAS + (k % 2) as f32 * QUARTER;
            let aabbmod =
                ((DEBRIS_AABB_BIAS - rng.next_f32()) * aabb_h * DEBRIS_AABB_FACTOR).max(0.0);
            let depth = ((by - y) * DEBRIS_DEPTH_FACTOR).max(0.0);
            let pick = (rng.next_f32() * DESTRUCT_LIST_BUILDING.len() as f32).floor() as usize;
            let kind = DESTRUCT_LIST_BUILDING[pick.min(DESTRUCT_LIST_BUILDING.len() - 1)];
            out.push(Debris {
                x,
                y,
                height: DEBRIS_BASE_HEIGHT + aabbmod + depth,
                kind,
            });
        }
    }
    out
}

/// Заявки на звук `deathbld` по паре кадровых снимков зданий.
///
/// Клиентский детектор — как у ленты потерь ([`crate::logic::logmsg`]): шины
/// событий в ядре нет и не будет. Смерть = слот БЫЛ жив, а теперь мёртв или
/// занят другим зданием (сравниваем `BuildingId` целиком, поколение ловит
/// «снесли и поставили другое в тот же слот»). Захват здания смертью НЕ
/// считается: у оригинала ветка живёт внутри уничтожения объекта.
///
/// `usages` — `BuildingClass::usage` по индексам классов; гейт кадра
/// `gate_finished` и частокол закрывает [`death_sound`].
pub fn building_death_cues(
    prev: &[crate::logic::BuildingView],
    curr: &[crate::logic::BuildingView],
    usages: &[i64],
    gate_finished: bool,
    out: &mut Vec<crate::logic::WorldCue>,
) {
    for (i, p) in prev.iter().enumerate() {
        if !p.alive {
            continue;
        }
        let gone = curr.get(i).is_none_or(|c| !c.alive || c.id != p.id);
        if !gone {
            continue;
        }
        let usage = usages.get(p.class as usize).copied().unwrap_or(0);
        if !death_sound(usage, gate_finished) {
            continue;
        }
        out.push(crate::logic::WorldCue {
            cue: crate::logic::soundgrid::Cue::DeathBuilding,
            x: p.x,
            y: p.y,
        });
    }
}

/// `cSmokeHPLimit` (`building.inc/nothing.inc:31`).
pub const SMOKE_HP_LIMIT: f32 = 0.85;
/// `cProgressSmokeIncrease` — новая точка зажигается не чаще, чем раз в семь
/// тиков состояния (`nothing.inc:15`, `:58`).
pub const SMOKE_TICKS: u64 = 7;
/// `gc_BuildingSlowDeathHP` (`dmscript.global:129`) — порог «медленной смерти»
/// (горящее здание), он же нижняя граница `smokeHPMaxIntense` у таких зданий.
pub const SLOW_DEATH_HP: i64 = 1999;

/// `smokeHPMaxIntense` (`nothing.inc:33-37`): четверть максимума hp, а у здания
/// с `bslowdeath` — не меньше [`SLOW_DEATH_HP`].
pub fn smoke_intense_hp(maxhp: i64, slow_death: bool) -> i64 {
    let q = maxhp / 4;
    if slow_death {
        q.max(SLOW_DEATH_HP)
    } else {
        q
    }
}

/// Ветка дыма вообще исполняется (`nothing.inc:38`): либо точки уже горят, либо
/// hp просел ниже 85 % «интенсивного» окна.
pub fn smoke_active(hp: i64, maxhp: i64, lit: i32, slow_death: bool) -> bool {
    let s = smoke_intense_hp(maxhp, slow_death);
    lit > 0 || ((hp - s) as f32) < ((maxhp - s) as f32 * SMOKE_HP_LIMIT)
}

/// `maxind` — индекс САМОЙ ВЕРХНЕЙ горящей точки (`nothing.inc:43-45`):
///
/// ```pascal
/// maxind := floor((1-((hp-smokeHPMaxIntense)/cSmokeHPLimit)/(maxhp-smokeHPMaxIntense))*smokeCount);
/// if (maxind<0) then maxind := -1;
/// ```
///
/// Целевое ЧИСЛО горящих точек — `maxind + 1` (у оригинала `lastind =
/// smokecount-1` сравнивается именно с ним, `:54-55`). Деление на 0.85 стоит у
/// ЧИСЛИТЕЛЯ, а не у окна, — так в скрипте, повторяем буквально.
///
/// ВЕРХНИЙ КЛИП — НАШ, в скрипте его нет: там `maxind` при `hp < 0` (добивание
/// сильным ударом) спокойно выходит за `smokeCount`, и обращение
/// `smokePoints[i]` за краем массива остаётся на совести движка. Мы зажимаем в
/// `smokeCount − 1`, потому что индекс идёт прямо в наш срез точек.
pub fn smoke_max_index(hp: i64, maxhp: i64, smoke_count: usize, slow_death: bool) -> i32 {
    if smoke_count == 0 {
        return -1;
    }
    let s = smoke_intense_hp(maxhp, slow_death);
    let window = (maxhp - s) as f32;
    if window <= 0.0 {
        return -1;
    }
    let k = 1.0 - ((hp - s) as f32 / SMOKE_HP_LIMIT) / window;
    let ind = (k * smoke_count as f32).floor();
    if !ind.is_finite() || ind < 0.0 {
        return -1;
    }
    (ind as i32).min(smoke_count as i32 - 1)
}

/// `freq` розжига очередной точки (`nothing.inc:61`): точка зажигается, когда
/// `random > freq`, то есть с вероятностью `1 − freq`. Чем больше отставание
/// (`diff`), тем меньше `freq` и тем охотнее вспыхивает новая точка.
pub fn smoke_add_freq(diff: i32, smoke_count: usize) -> f32 {
    if smoke_count == 0 {
        return 0.8;
    }
    ((1.0 - 0.5 * diff as f32 / smoke_count as f32) * 0.8).min(0.8)
}

/// Шаг счётчика горящих точек за один «тик состояния» (`nothing.inc:54-115`).
///
/// * `lit` — сколько точек горит сейчас (`arg_obj.smokecount`);
/// * `maxind` — цель ([`smoke_max_index`]);
/// * `roll` — бросок [0, 1) (`random` оригинала);
/// * `tick_gate` — выполнено ли `progresstick mod 7 = 0` (`:58`).
///
/// Растёт по ОДНОЙ точке за розжиг (в скрипте цикл `for i:=smokecount to
/// maxind` немедленно прерывается `break`, `:79`) и гаснет по одной с
/// вероятностью 0.5 при лечении (`:85`).
pub fn smoke_step(lit: i32, maxind: i32, smoke_count: usize, roll: f32, tick_gate: bool) -> i32 {
    let last = lit - 1;
    if maxind == last {
        return lit;
    }
    if maxind > last {
        if !tick_gate {
            return lit;
        }
        let diff = maxind - lit + 1;
        if roll > smoke_add_freq(diff, smoke_count) {
            return (lit + 1).min(smoke_count as i32);
        }
        return lit;
    }
    if roll > 0.5 {
        return (lit - 1).max(0);
    }
    lit
}

/// Точка привязки дыма из `data/game/var/objcustom.cfg` (секция `SmokePoints`).
///
/// Оси — МИРОВЫЕ оси движка, а не модельные: скрипт складывает точку с
/// абсолютной позицией здания и НЕ вращает её (`nothing.inc:74-76`). Та же
/// секция файла даёт `ExitPoints`, которые ядро складывает с позицией здания
/// напрямую (`sim::production::exit_point`), — отсюда и соответствие осей:
/// движковые `x, z` — это наши `x, y` сима, движковый `y` — высота.
///
/// НЕ ПРОВЕРЕНО КАДРОМ: меш здания у нас доворачивается на лишние 180°
/// (`crate::buildings::MESH_YAW_OFFSET`, выведено по силуэту дома), а точка
/// дыма к мешу не привязана вовсе — она складывается с позицией. Если на кадре
/// дым окажется с противоположной стены, лечится он здесь: зеркалом `x`/`y`
/// точки, а не разворотом меша.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SmokePoint {
    /// Смещение по x, тайлы сима.
    pub x: f32,
    /// Высота над основанием здания, тайлы.
    pub height: f32,
    /// Смещение по y сима (движковый z), тайлы.
    pub y: f32,
    /// Нормаль в том же порядке осей [x, высота, y], что и сама точка.
    pub normal: [f32; 3],
}

/// Точки дыма здания `sid` из текста `objcustom.cfg` (чистая функция; парность
/// с [`importer::decal::decal_params`], который читает из того же файла блок
/// `Decal`).
///
/// Нормаль задаёт ориентацию эмиттера (`nothing.inc:76`).
pub fn smoke_points(raw: &str, sid: &str) -> Vec<SmokePoint> {
    let mut out = Vec::new();
    let mut cur: Option<&str> = None;
    let mut inside = false;
    let (mut px, mut py, mut pz) = (0.0f32, 0.0f32, 0.0f32);
    let mut have = 0u8;
    let mut normal = [0.; 3];
    for line in raw.lines() {
        let line = line.trim();
        if let Some(v) = line.strip_prefix("sid = ") {
            if inside {
                break; // запись кончилась — дальше чужие точки
            }
            cur = Some(v.trim());
            continue;
        }
        if line == "SmokePoints : struct.begin" {
            inside = cur == Some(sid);
            continue;
        }
        if !inside {
            continue;
        }
        if line == "struct.end" {
            if have == 0b111 {
                out.push(SmokePoint {
                    x: px,
                    height: py,
                    y: pz,
                    normal,
                });
                if out.len() == 80 {
                    break;
                }
            }
            normal = [0.; 3];
            have = 0;
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let Ok(v) = value.trim().parse::<f32>() else {
            continue;
        };
        match key.trim() {
            "px" => {
                px = v;
                have |= 0b001;
            }
            "py" => {
                py = v;
                have |= 0b010;
            }
            "pz" => {
                pz = v;
                have |= 0b100;
            }
            "nx" => normal[0] = v,
            "ny" => normal[1] = v,
            "nz" => normal[2] = v,
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// §3.3 и `ontagstates.inc:309-311`: недострой меньше 50 % рассыпается без
    /// обломков, готовое взрывается всегда.
    #[test]
    fn explosion_needs_half_built_foundation() {
        assert!(!explosion_stage_ok(false, 0.0));
        assert!(
            !explosion_stage_ok(false, 0.4999),
            "стадия 1 — не взрывается"
        );
        assert!(explosion_stage_ok(false, 0.5), "стадия 2 — уже взрывается");
        assert!(explosion_stage_ok(false, 0.75), "стадия 3");
        assert!(explosion_stage_ok(true, 1.0));
        assert!(
            explosion_stage_ok(true, 0.0),
            "готовое здание взрывается при любом прогрессе: гейт по СТАРОМУ essential"
        );
    }

    /// Два разных гейта ворот: взрыв гасится только у каменной стены
    /// (`unit.script:11429`), а звук — у всех зданий кадра
    /// (`ontagstates.inc:84`). Частокол (`weakwall`) молчит и не взрывается
    /// никогда (`unit.script:11427`).
    #[test]
    fn gate_finished_silences_walls_but_not_every_explosion() {
        const HOUSE: i64 = 0;
        // Обычное здание.
        assert!(explodes(true, 1.0, HOUSE, false));
        assert!(
            explodes(true, 1.0, HOUSE, true),
            "кадр достройки ворот обычному зданию взрыв не гасит"
        );
        assert!(death_sound(HOUSE, false));
        assert!(!death_sound(HOUSE, true), "звук гаснет всему кадру");
        // Каменная стена: её съел апгрейд ворот.
        assert!(explodes(true, 1.0, USAGE_HARDWALL, false));
        assert!(!explodes(true, 1.0, USAGE_HARDWALL, true));
        assert!(!death_sound(USAGE_HARDWALL, true));
        // Частокол — никогда.
        assert!(!explodes(true, 1.0, USAGE_WEAKWALL, false));
        assert!(!death_sound(USAGE_WEAKWALL, false));
    }

    /// Кирпич N-C55: кадровая пометка считается по МОНОТОННОМУ счётчику, и
    /// потому переживает пропуск тиков каналом мира. Между двумя сравниваемыми
    /// копиями мира могло пройти сколько угодно тиков: важно только, менялся ли
    /// счётчик, а не на сколько.
    #[test]
    fn gate_frame_reads_the_counter_not_a_single_tick() {
        assert!(!gate_frame(7, 7), "ворот между копиями не было");
        assert!(gate_frame(7, 8), "один тик достройки");
        assert!(gate_frame(7, 9), "две достройки за пропущенные тики");
        // Кадр, обогнавший себя после реджойна (счётчик приехал снапшотом),
        // тоже молчит: сравнение — на неравенство, а не на «больше».
        assert!(gate_frame(9, 0));
    }

    /// `aabbheight` = `maxy − min(miny, 0)` (`unit.script:11436-11438`): у
    /// барака Австрии (`ausbar.prop:65-70`, Min.Y 0.05 / Max.Y 2.45) это ровно
    /// 2.45 тайла, а не габарит меша.
    #[test]
    fn aabb_height_is_the_authored_box_not_the_mesh() {
        assert!(
            (aabb_height(0.05, 2.45) - 2.45).abs() < 1e-6,
            "барак Австрии"
        );
        assert!(
            (aabb_height(-0.4, 2.0) - 2.4).abs() < 1e-6,
            "утопленный низ считается: miny < 0 не обнуляется"
        );
        assert!(
            (aabb_height(-0.5, 0.5) - 1.0).abs() < 1e-6,
            "куб шаблона ±0.5"
        );
        assert!(
            (aabb_height(3.0, 1.0) - 1.0).abs() < 1e-6,
            "miny>0 обнуляется — буква скрипта: высота считается от земли"
        );
        assert_eq!(
            aabb_height(3.0, -1.0),
            0.0,
            "порченый габарит (верх под землёй) не даёт минуса"
        );
    }

    /// Обломки рождаются в четверть-центрах занятых полуклеток маски, не выше
    /// четырёх попыток на клетку, и высота растёт от AABB.
    #[test]
    fn debris_lands_in_quarter_centres_of_mask_cells() {
        // Одна полуклетка с центром в (10.25, 20.25): её угол — (10.0, 20.0).
        let cells = [(0i16, 0i16)];
        let mut rng = FxRng::new(7);
        let out = debris_spawns(&cells, 10.25, 20.25, 2.0, 64.0, 64.0, &mut rng);
        assert!(out.len() <= DEBRIS_TRIES as usize, "не больше 4 попыток");
        for d in &out {
            let qx = [10.125_f32, 10.375];
            let qy = [20.125_f32, 20.375];
            assert!(qx.contains(&d.x), "x вне четвертей клетки: {}", d.x);
            assert!(qy.contains(&d.y), "y вне четвертей клетки: {}", d.y);
            assert!(
                d.height >= DEBRIS_BASE_HEIGHT,
                "высота не ниже базовой: {}",
                d.height
            );
            assert!(
                d.height <= DEBRIS_BASE_HEIGHT + DEBRIS_AABB_BIAS * 2.0 * 0.5 + 0.4,
                "высота не улетает: {}",
                d.height
            );
        }
        // Сид один — раскладка одна (реджойн видит те же обломки).
        let mut again = FxRng::new(7);
        assert_eq!(
            debris_spawns(&cells, 10.25, 20.25, 2.0, 64.0, 64.0, &mut again),
            out
        );
    }

    /// Доля попыток ≈ 33 % и доля взрывов ≈ 1/3 списка `gDestructListBuilding`.
    #[test]
    fn debris_statistics_match_the_script() {
        let cells: Vec<(i16, i16)> = (0..40).map(|i| (i % 8, i / 8)).collect();
        let mut rng = FxRng::new(1234);
        let out = debris_spawns(&cells, 20.25, 20.25, 3.0, 128.0, 128.0, &mut rng);
        let tries = cells.len() * DEBRIS_TRIES as usize;
        let rate = out.len() as f32 / tries as f32;
        assert!(
            (rate - DEBRIS_CHANCE).abs() < 0.1,
            "доля попыток {rate} далека от 0.33"
        );
        let blasts = out.iter().filter(|d| d.kind == DebrisKind::Blast).count() as f32;
        let share = blasts / out.len() as f32;
        assert!(
            (share - 1.0 / 3.0).abs() < 0.15,
            "взрывов {share}, а в списке их треть"
        );
    }

    /// Обломок за краем карты не рождается (`unit.script:11478`).
    #[test]
    fn debris_outside_the_map_is_skipped() {
        let cells = [(0i16, 0i16)];
        let mut rng = FxRng::new(3);
        assert!(debris_spawns(&cells, -1.0, 10.0, 2.0, 64.0, 64.0, &mut rng).is_empty());
        let mut rng = FxRng::new(3);
        assert!(debris_spawns(&cells, 10.0, 99.0, 2.0, 64.0, 64.0, &mut rng).is_empty());
    }

    /// §3.4: дым начинается, когда hp просел ниже 85 % окна над «интенсивным»
    /// порогом; целое здание не дымит, полуразрушенное горит всеми точками.
    #[test]
    fn smoke_thresholds_of_a_healthy_and_a_broken_building() {
        let maxhp = 2000;
        let count = 6;
        assert!(
            !smoke_active(maxhp, maxhp, 0, false),
            "целое здание не дымит"
        );
        assert_eq!(smoke_max_index(maxhp, maxhp, count, false), -1);
        // Порог: (hp - 500) < (2000 - 500)*0.85 = 1275 → hp < 1775.
        assert!(!smoke_active(1800, maxhp, 0, false));
        assert!(!smoke_active(1775, maxhp, 0, false));
        assert!(smoke_active(1774, maxhp, 0, false));
        assert_eq!(smoke_max_index(1774, maxhp, 8, false), 0);
        assert_eq!(smoke_max_index(1775, maxhp, 8, false), 0);
        assert_eq!(smoke_step(0, 0, 8, 0.9, true), 1);
        assert_eq!(smoke_step(1, 0, 8, 0.6, false), 1);
        assert_eq!(smoke_step(1, -1, 8, 0.6, false), 0);
        assert!(smoke_active(1700, maxhp, 0, false));
        // Уже зажжённая точка держит ветку живой даже у починенного здания.
        assert!(smoke_active(maxhp, maxhp, 1, false));
        // Чем ниже hp, тем больше точек.
        let mid = smoke_max_index(1200, maxhp, count, false);
        let low = smoke_max_index(600, maxhp, count, false);
        assert!(
            mid >= 0 && low > mid,
            "точек должно прибавляться: {mid} → {low}"
        );
        assert_eq!(
            smoke_max_index(0, maxhp, count, false),
            count as i32 - 1,
            "на нуле hp горят все точки"
        );
        // Без точек привязки дыма нет вовсе (у большинства зданий их нет).
        assert_eq!(smoke_max_index(0, maxhp, 0, false), -1);
    }

    /// `bslowdeath`: порог интенсивности не опускается ниже 1999
    /// (`nothing.inc:34-35`, `dmscript.global:129`).
    #[test]
    fn slow_death_building_keeps_the_high_intensity_floor() {
        assert_eq!(smoke_intense_hp(2000, false), 500);
        assert_eq!(smoke_intense_hp(2000, true), SLOW_DEATH_HP);
        assert_eq!(
            smoke_intense_hp(12000, true),
            3000,
            "четверть больше порога"
        );
    }

    /// Розжиг: не чаще раза в семь тиков, по одной точке; лечение гасит по
    /// одной с вероятностью 0.5.
    #[test]
    fn smoke_lights_one_point_at_a_time() {
        let count = 6;
        // Отставание в три точки — freq = (1-0.5*3/6)*0.8 = 0.6.
        assert!((smoke_add_freq(3, count) - 0.6).abs() < 1e-6);
        assert!((smoke_add_freq(0, count) - 0.8).abs() < 1e-6, "клип 0.8");
        assert_eq!(smoke_step(0, 2, count, 0.9, true), 1, "розжиг по одной");
        assert_eq!(smoke_step(0, 2, count, 0.1, true), 0, "бросок не прошёл");
        assert_eq!(
            smoke_step(0, 2, count, 0.9, false),
            0,
            "не в свой тик — ждём"
        );
        // Горят четыре точки (lastind = 3), а цель просела до 2 — лечение.
        assert_eq!(
            smoke_step(4, 2, count, 0.9, false),
            3,
            "лечение гасит точку"
        );
        assert_eq!(smoke_step(4, 2, count, 0.1, false), 4, "гасит вероятностно");
        assert_eq!(
            smoke_step(4, 2, count, 0.9, true),
            3,
            "гашение тика не ждёт"
        );
        assert_eq!(smoke_step(3, 2, count, 0.9, true), 3, "цель достигнута");
        assert_eq!(smoke_step(1, -1, count, 0.9, false), 0, "цель −1 гасит всё");
    }

    /// Смерть здания в ЖИВОМ мире даёт ровно одну заявку `deathbld`, частокол
    /// молчит (`unit.script:11427`), кадр достройки ворот молчит весь
    /// (`b/ontagstates.inc:84`), а следующий кадр той же смерти уже тих.
    #[test]
    fn building_death_cue_fires_once_and_obeys_the_gate() {
        use crate::logic::{soundgrid::Cue, view_buildings};
        use sim::building::{BuildingClass, Footprint};
        use sim::Map;

        let bar = BuildingClass::simple("ausbar", 2000, Footprint::rect(4, 4));
        let mut palisade = BuildingClass::simple("eurswa", 500, Footprint::rect(2, 2));
        palisade.usage = USAGE_WEAKWALL;
        let mut w = sim::World::new(1, Map::open(64, 64), Vec::new())
            .with_building_classes(vec![bar, palisade]);
        let b = w
            .place_building(0, 0, Map::tile_center(10, 10))
            .expect("барак встал");
        let p = w
            .place_building(0, 1, Map::tile_center(20, 20))
            .expect("частокол встал");
        let prev = view_buildings(&w);
        let (bx, by) = (prev[b.index as usize].x, prev[b.index as usize].y);
        w.buildings[b.index as usize].alive = false;
        w.buildings[p.index as usize].alive = false;
        let curr = view_buildings(&w);
        let usages = vec![0, USAGE_WEAKWALL];

        let mut out = Vec::new();
        building_death_cues(&prev, &curr, &usages, false, &mut out);
        assert_eq!(out.len(), 1, "частокол звука смерти не даёт: {out:?}");
        assert_eq!(out[0].cue, Cue::DeathBuilding);
        assert_eq!((out[0].x, out[0].y), (bx, by), "звук — с места здания");

        out.clear();
        building_death_cues(&prev, &curr, &usages, true, &mut out);
        assert!(out.is_empty(), "кадр достройки ворот молчит про все потери");

        out.clear();
        building_death_cues(&curr, &curr, &usages, false, &mut out);
        assert!(out.is_empty(), "мёртвый слот второй раз не звучит");
    }

    /// Разбор `SmokePoints` из текста `objcustom.cfg` (форма файла — как у
    /// австрийского барака, `objcustom.cfg:22-70`).
    #[test]
    fn smoke_points_are_read_per_sid() {
        let raw = "\
section.begin
   [*] : struct.begin
      sid = ausbar
      SmokePoints : struct.begin
         [*] : struct.begin
            px = -0.7413
            py = 1.1215
            pz = 1.2277
            nx = -0.7071
            ny = 0
            nz = 0.7071
         struct.end
         [*] : struct.begin
            px = -1.2237
            py = 1.8398
            pz = 1.0149
         struct.end
      struct.end
   struct.end
   [*] : struct.begin
      sid = auscen
      SmokePoints : struct.begin
         [*] : struct.begin
            px = 1
            py = 2
            pz = 3
         struct.end
      struct.end
   struct.end
struct.end
";
        let pts = smoke_points(raw, "ausbar");
        assert_eq!(pts.len(), 2, "чужие точки в запись не текут: {pts:?}");
        assert!((pts[0].x + 0.7413).abs() < 1e-6);
        assert!((pts[0].height - 1.1215).abs() < 1e-6);
        assert!((pts[0].y - 1.2277).abs() < 1e-6);
        let component = "0.7071".parse::<f32>().unwrap();
        assert_eq!(pts[0].normal, [-component, 0., component]);
        assert_eq!(pts[1].normal, [0.; 3]);
        assert_eq!(smoke_points(raw, "auscen").len(), 1);
        assert!(smoke_points(raw, "engbar").is_empty(), "чужого sid нет");
    }
}
