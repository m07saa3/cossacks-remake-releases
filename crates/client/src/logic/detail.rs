//! Дочерние анимированные части здания — `<actor>anim` и `<actor>anim2`:
//! лопасти мельницы, флаг дипцентра, подвижная часть кузницы, подъёмник шахты,
//! флюгер башни (`docs/spec/construction-visual.md` §11).
//!
//! Здесь — ЕДИНСТВЕННОЕ решающее правило: существует ли такой ребёнок в сцене,
//! виден ли он и крутится ли. Всё остальное (какая модель, где втулка, куда
//! смотрит диск) зашито в геометрию `.oss` и приезжает из импортёра.
//!
//! # Почему это правило вообще есть
//!
//! В оригинале `anim`-детей НЕ СУЩЕСТВУЕТ у недостроя: их создаёт скрипт
//! вызовом `GameObjectAddNewChild` ровно в кадр завершения стройки
//! (`building.inc/ontagstates.inc:129-132`), а ветка стадий недостроя
//! (`:240-262`) трогает только ребёнка №0 — леса. В `.prop` здания лопастей
//! нет вовсе (`eurmil.prop:64-104` объявляет одного авточайлда `eurmila` с
//! материалом `scaffold`).
//!
//! Наш промах («у строящейся мельницы лопасти висят в воздухе») был в ссылке
//! на `building.inc/initial.inc:130-135`: те строки лежат внутри ветки
//! `GetPlayerRaceTagByHandle(...) = gc_racetag_misc` (открыта на `:98`), то
//! есть работают только для декораций редактора, а не для зданий игрока
//! (спека §11.13). Втулка лопастей `eurmil` стоит на 2.420 тайла, а конёк
//! стадии 0 — на 0.861: отсюда и «в воздухе».
//!
//! Смерть здания: поведение `TXProgressChildrenBehaviour` уничтожается ПЕРВЫМ
//! (`ontagstates.inc:277-279`), затем дети с индексами ≥1 получают
//! `SetGameObjectVisibleByHandle(child, False)` (`:299-303`) — то есть
//! прячутся, а не уничтожаются, и НЕ доигрывают цикл.

/// Состояние анимированного ребёнка здания.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DetailState {
    /// Объекта нет в сцене вовсе: недострой (и убитый недострой — прятать
    /// нечего, `construction-visual.md` §11.10 п. 8).
    Absent,
    /// Есть, виден и крутится: готовое здание.
    Running,
    /// Есть, но скрыт и замер: здание разрушено (§11.6).
    Frozen,
}

impl DetailState {
    /// Ребёнок должен существовать как сущность.
    pub fn exists(self) -> bool {
        !matches!(self, DetailState::Absent)
    }

    /// Ребёнок виден.
    pub fn visible(self) -> bool {
        matches!(self, DetailState::Running)
    }

    /// Кадр анимации ребёнка продолжает меняться.
    pub fn animates(self) -> bool {
        matches!(self, DetailState::Running)
    }
}

/// Решающая функция: состояние анимированного ребёнка по состоянию ЗДАНИЯ.
///
/// `built` — `bbuilt` оригинала (`BuildingView::built`), `alive` — жив ли слот.
/// Класс здания в решение НЕ входит: правило общее для всех десяти семейств с
/// `anim`-детьми (§11.7), разница между ними только в том, сколько моделей
/// нашлось на диске ([`anim_child_count`]).
pub fn detail_state(alive: bool, built: bool) -> DetailState {
    match (alive, built) {
        // Недострой: `GameObjectAddNewChild` ещё не звался (§11.5).
        (_, false) => DetailState::Absent,
        (true, true) => DetailState::Running,
        // Разрушено готовое: спрятать и заморозить (§11.6).
        (false, true) => DetailState::Frozen,
    }
}

/// Сколько слотов анимированных детей вообще бывает: `anim` и `anim2`.
/// `anim2` есть ровно у одного здания игры — угольной шахты `eurcoa`
/// (`eurcoaanim2.prop`, §11.7).
pub const MAX_ANIM_CHILDREN: u8 = 2;
/// Сколько анимированных детей должно жить в сцене: у недостроя ноль, у
/// готового и у разрушенного — столько, сколько моделей есть у класса
/// (`available`; у `turmil`/`turtow` это 0, у `eurcoa` — 2, у остальных 1).
pub fn anim_child_count(state: DetailState, available: u8) -> u8 {
    match state {
        DetailState::Absent => 0,
        DetailState::Running | DetailState::Frozen => available,
    }
}

/// Период кадра анимации актёра, наносекунды: `Interval = 33` мс
/// (`data/actors/ref/refobj.actor:82`). `anim`-детям множитель интервала
/// скрипты не ставят (в отличие от дверей ворот, где стоит фактор 4), поэтому
/// число одно на все детали.
const FRAME_NS: u64 = 33_000_000;

/// Личные часы привеска (`fasoNone`, eurmilanim.prop:30).
#[derive(Default, Debug, PartialEq, Eq)]
pub struct LoopClock {
    frame: usize,
    pending_ns: u64,
}

impl LoopClock {
    /// Для acsaDefault оставляем принятую фазу от слота (§7 п.4 building-anim).
    pub fn new(slot: usize, index: u8, frames: usize) -> Self {
        let step = (slot * 7 + index as usize * 3) % 16;
        let offset = frames as u64 * FRAME_NS * step as u64 / 16;
        Self {
            frame: (offset / FRAME_NS) as usize,
            pending_ns: offset % FRAME_NS,
        }
    }

    /// 0x00552522–53: при ровно одном периоде накопитель не сбрасывается.
    /// При превышении забираем все целые шаги, в том числе отложенный.
    pub fn advance(&mut self, delta_ns: u64, frames: usize) -> usize {
        if frames <= 1 {
            return 0;
        }
        self.pending_ns += delta_ns;
        if self.pending_ns > FRAME_NS {
            let steps = self.pending_ns / FRAME_NS;
            self.pending_ns %= FRAME_NS;
            self.frame = (self.frame + steps as usize) % frames;
        }
        self.frame
    }
}

/// Отдельный объект misc у зданий с usage = gc_obj_usage_port
/// (building.inc/initial.inc:233–244).
pub const BUOY: &str = "bui";

/// building.inc/initial.inc:307–365. Даже по диагонали используется обычная
/// модель без суффикса 45. Номер за диапазоном не означает вариант 14.
pub fn gate_door(sid: &str, variation: u8) -> Option<(&'static str, i32)> {
    let roll = match variation {
        14 => 90,
        15 => 0,
        16 => 45,
        17 => 135,
        _ => return None,
    };
    Some(match sid.get(..3)? {
        "eur" => ("eurdoor", roll - 45),
        "ukr" => ("ukrdoor", roll - 45),
        "rus" => ("rusdoor", roll),
        "tur" => ("turdoor", roll),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// §11.5, §11.12 п. 1: пока здание строится, анимированного ребёнка нет
    /// вовсе — ни на одной стадии, ни при `progress = 0.99`. Появляется он в
    /// тот же кадр, когда здание стало готовым.
    #[test]
    fn no_anim_child_until_the_building_is_finished() {
        for stage in 0..4 {
            // `floor(progress*4)` = стадия; ребёнка нет ни на одной из них.
            let progress = stage as f32 / 4.0 + 0.1;
            let built = progress >= 1.0;
            let s = detail_state(true, built);
            assert_eq!(s, DetailState::Absent, "стадия {stage}");
            assert!(!s.exists() && !s.visible() && !s.animates());
            assert_eq!(anim_child_count(s, MAX_ANIM_CHILDREN), 0);
        }
        let done = detail_state(true, true);
        assert_eq!(done, DetailState::Running);
        assert!(done.exists() && done.visible() && done.animates());
    }

    /// §11.6: разрушенное ГОТОВОЕ здание своих детей не уничтожает — прячет, и
    /// анимация замирает (`TXProgressChildrenBehaviour` снят первым шагом).
    /// Убитый НЕДОСТРОЙ прятать нечего (§11.10 п. 8).
    #[test]
    fn death_hides_and_freezes_but_keeps_the_child() {
        let dead = detail_state(false, true);
        assert_eq!(dead, DetailState::Frozen);
        assert!(dead.exists(), "объект остаётся — его прячут, а не сносят");
        assert!(!dead.visible(), "и он невидим");
        assert!(!dead.animates(), "и кадр больше не меняется");
        assert_eq!(anim_child_count(dead, 1), 1);

        assert_eq!(
            detail_state(false, false),
            DetailState::Absent,
            "убитый недострой: детей не было, прятать нечего"
        );
    }

    /// §11.7: правило общее для ВСЕХ семейств с `anim`-детьми, а не только для
    /// мельницы. Разница между семействами — лишь число найденных моделей:
    /// у `eurcoa` их две (`anim` + `anim2`), у `turmil`/`turtow` ноль.
    #[test]
    fn rule_is_the_same_for_every_family() {
        // (семейство, сколько моделей `anim*` есть у класса) — §11.7.
        let families = [
            ("ausbla", 1), // кузница, 18 наций
            ("audip", 1),  // дипцентр (флаг), 19 наций
            ("ausbar", 1), // казарма aus/pol/pru
            ("prusta", 1), // конюшня pru
            ("eurmil", 1), // мельница — лопасти
            ("rusmil", 1), // мельница rus/ukr
            ("eurtow", 1), // башня — флюгер
            ("rustow", 1), // башня rus
            ("eurgol", 1), // золотая шахта — подъёмник
            ("euriro", 1), // железная шахта (тот же eurgolanim)
            ("eurcoa", 2), // угольная — единственная с anim2
            ("turmil", 0), // турецкая мельница детей не имеет
            ("turtow", 0), // и турецкая башня тоже
        ];
        for (sid, available) in families {
            let under = detail_state(true, false);
            assert_eq!(
                anim_child_count(under, available),
                0,
                "{sid}: у недостроя анимированных детей быть не может"
            );
            let done = detail_state(true, true);
            assert_eq!(
                anim_child_count(done, available),
                available,
                "{sid}: у готового появляются все его детали"
            );
            let dead = detail_state(false, true);
            assert_eq!(
                anim_child_count(dead, available),
                available,
                "{sid}: смерть прячет детей, но не уничтожает"
            );
        }
    }

    /// §11.9: цикл лопастей — 249 кадров по 33 мс = 8.217 с; полный оборот
    /// (250 кадров) — 8.25 с, шаг 1.44° = 360/250 за кадр. За секунду диск
    /// проворачивается на 43.6° ± 1°.
    #[test]
    fn windmill_cycle_matches_the_original() {
        let frames = 249; // кадры 1..249 цикла `idle`, `eurmilanim.aaf:3`
        let cycle = frames as u64 * FRAME_NS;
        assert_eq!(cycle, 8_217_000_000);
        assert_eq!(250 * FRAME_NS, 8_250_000_000);
        // Угол за секунду: доля цикла × 358.56° (250-й шаг цикл теряет).
        let per_sec = 360.0 / (250 * FRAME_NS) as f32 * 1e9;
        assert!((per_sec - 43.64).abs() < 1.0, "{per_sec}");
        // Шаг кадра — 1.44°.
        assert!((360.0 / 250.0 - 1.44_f32).abs() < 1e-4);
        let mut clock = LoopClock::default();
        assert_eq!(clock.advance(0, frames), 0);
        assert_eq!(clock.advance(cycle / 2, frames), frames / 2);
        assert_eq!(clock.advance(cycle / 2, frames), 0, "цикл замкнут");
        assert_eq!(clock.advance(cycle * 13 / 4, frames), frames / 4);
        assert!(clock.advance(1_000_000_000_000_000, frames) < frames);
        assert_eq!(clock.advance(0, 0), 0, "пустой цикл не паникует");
        assert_eq!(clock.advance(FRAME_NS * 2, 1), 0);
    }

    #[test]
    fn idle_loop_carries_fraction_and_delayed_step() {
        let mut clock = LoopClock::default();
        for _ in 0..20 {
            clock.advance(50_000_000, 249);
        }
        assert_eq!(clock.frame, 30);
        assert_eq!(clock.advance(23_000_000, 249), 30);
        assert_eq!(clock.advance(1, 249), 31);
        assert_eq!(clock.advance(8_217_000_000 - 1_023_000_002, 249), 248);
        assert_eq!(clock.advance(1, 249), 248);
        assert_eq!(clock.advance(1, 249), 0);
    }

    /// Фаза — детерминированная функция слота: две мельницы рядом машут
    /// вразнобой, но одинаково от запуска к запуску (реплей обязан совпасть).
    #[test]
    fn phase_is_deterministic_and_spread() {
        let frames = 249;
        for slot in 0..64 {
            let p = LoopClock::new(slot, 0, frames);
            assert!(p.frame < frames && p.pending_ns < FRAME_NS);
            assert_eq!(
                p,
                LoopClock::new(slot, 0, frames),
                "фаза обязана быть стабильной"
            );
        }
        assert_ne!(
            LoopClock::new(0, 0, frames),
            LoopClock::new(1, 0, frames),
            "соседние здания не синхронны (fasoNone)"
        );
        assert_ne!(
            LoopClock::new(0, 0, frames),
            LoopClock::new(0, 1, frames),
            "anim и anim2 одного здания — тоже"
        );
    }
}
