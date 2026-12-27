//! Шаги ходьбы (`docs/spec/sounds.md` §3.3) — ОТДЕЛЬНЫЙ путь от сетки заявок.
//!
//! Юнит не кладёт заявку в ячейку: он копится в один из восьми счётчиков по
//! ТИПУ ШАГА (по `usage` класса, `nothing.inc:31-57`). Раз в ~0.09 с
//! интерфейсный проход берёт каждый счётчик и, если в нём есть идущие видимые
//! юниты, раз в третий такт играет ОДИН звук от эмиттера в позиции слушателя.
//! Громкость — по СРЕДНЕЙ дальности учтённых юнитов до центра фрустума:
//! `basevol·(frustumrad − avg_dst)/frustumrad` (`gui.script:2911-2912`). Вариант
//! выбирается не случайно, а по общему счётчику `gint_soundsteptick`
//! (`gui.script:2757-2758`, авторская пометка «test hack»).
//!
//! Здесь — только чистые числа: классификация типа и накопление счётчиков.
//! Проигрывание, загрузка семейств и расчёт фрустума — в `client::sound`.

use crate::logic::UnitView;

/// Тип шага юнита. Порядок счётчиков ОРИГИНАЛА (`gui.script:2851-2860`):
/// именно в нём индексируется банк семейств и общий вариант `gint_soundsteptick`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepType {
    /// 0 — прочая пехота (`walkinfcloth`).
    InfantryCloth,
    /// 1 — латная пехота, `protection[cannister] > 0` (`walkinfmetal`).
    InfantryMetal,
    /// 2 — `cannon`/`mortar`/`mcannon` (`walkartwheels`).
    ArtWheels,
    /// 3 — `supermortar` (`walkartmortar`).
    ArtMortar,
    /// 4 — `fasthorse` (`walkcavfast`).
    CavFast,
    /// 5 — `hardhorse`/`horseshooter` (`walkcavslow`).
    CavSlow,
    /// 6 — крестьянин без камня (`walkpea`).
    Peasant,
    /// 7 — крестьянин с камнем (`walkpeastone`). Требует состояния переноски
    /// (клиенту сейчас недоступно) — [`classify`] его не выдаёт (долг).
    PeasantStone,
}

/// Восемь счётчиков шагов.
pub const STEP_TYPES: usize = 8;

// `gc_obj_usage_*` (dmscript.global) — только те, что различают тип шага.
const USAGE_FASTHORSE: i64 = 8;
const USAGE_MORTAR: i64 = 9;
const USAGE_CANNON: i64 = 10;
const USAGE_SUPERMORTAR: i64 = 18;
const USAGE_HARDHORSE: i64 = 22;
const USAGE_PEASANT: i64 = 23;
const USAGE_HORSESHOOTER: i64 = 24;
const USAGE_MCANNON: i64 = 31;

impl StepType {
    /// Индекс счётчика (0..8) — ключ банка семейств.
    pub fn index(self) -> usize {
        self as usize
    }

    /// Все типы по порядку — для сборки таблицы семейств.
    pub const ALL: [StepType; STEP_TYPES] = [
        StepType::InfantryCloth,
        StepType::InfantryMetal,
        StepType::ArtWheels,
        StepType::ArtMortar,
        StepType::CavFast,
        StepType::CavSlow,
        StepType::Peasant,
        StepType::PeasantStone,
    ];

    /// `basevol` типа (`gui.script:2891-2900`): пехота и конница — 1,
    /// артиллерия — 0.35, крестьянин без камня — 0.1, с камнем — 1.
    pub fn base_vol(self) -> f32 {
        match self {
            StepType::ArtWheels | StepType::ArtMortar => 0.35,
            StepType::Peasant => 0.1,
            _ => 1.0,
        }
    }

    /// Префикс имён файлов семейства в `units.snd` (`sounds.md` §4).
    pub fn prefix(self) -> &'static str {
        match self {
            StepType::InfantryCloth => "walkinfcloth",
            StepType::InfantryMetal => "walkinfmetal",
            StepType::ArtWheels => "walkartwheels",
            StepType::ArtMortar => "walkartmortar",
            StepType::CavFast => "walkcavfast",
            StepType::CavSlow => "walkcavslow",
            StepType::Peasant => "walkpea",
            StepType::PeasantStone => "walkpeastone",
        }
    }

    /// «Крестьянский» тип — по нему звук выделения решает `selectpeasant`.
    pub fn is_peasant(self) -> bool {
        matches!(self, StepType::Peasant | StepType::PeasantStone)
    }
}

/// Тип шага по `usage` класса и его защите от картечи (`nothing.inc:31-57`).
///
/// Крестьянин-с-камнем требует состояния переноски камня, которого у клиента
/// нет, — крестьянин классифицируется как [`StepType::Peasant`] (долг:
/// `walkpeastone`). Водные юниты (`media = water`) клиенту тоже не видны и
/// попадают в пехоту — заявок на `walkboat`/`walkship` оригинал и не делает
/// (`nothing.inc:48`, «to do walk ships»).
pub fn classify(usage: i64, cannister_prot: i32) -> StepType {
    match usage {
        USAGE_PEASANT => StepType::Peasant,
        USAGE_FASTHORSE => StepType::CavFast,
        USAGE_HARDHORSE | USAGE_HORSESHOOTER => StepType::CavSlow,
        USAGE_CANNON | USAGE_MORTAR | USAGE_MCANNON => StepType::ArtWheels,
        USAGE_SUPERMORTAR => StepType::ArtMortar,
        _ if cannister_prot > 0 => StepType::InfantryMetal,
        _ => StepType::InfantryCloth,
    }
}

/// Накопитель счётчиков шага: по каждому типу — `(число идущих, сумма дальностей
/// до центра фрустума)`. Учитываются только ЖИВЫЕ, ИДУЩИЕ, видимые (не в
/// здании) юниты внутри круга фрустума `frustum_rad` от `center`
/// (`AddObjIfInFrustum`, `classes.script:6077-6102`).
pub fn footstep_counters(
    units: &[UnitView],
    step_of: impl Fn(u16) -> Option<StepType>,
    center: (f32, f32),
    frustum_rad: f32,
) -> [(u32, f32); STEP_TYPES] {
    let mut out = [(0u32, 0.0f32); STEP_TYPES];
    if frustum_rad <= 0.0 {
        return out;
    }
    for u in units {
        if !u.alive || !u.walking || u.hidden {
            continue;
        }
        let Some(st) = step_of(u.class) else {
            continue;
        };
        let d = ((u.x - center.0).powi(2) + (u.y - center.1).powi(2)).sqrt();
        if d >= frustum_rad {
            continue;
        }
        let bucket = &mut out[st.index()];
        bucket.0 += 1;
        bucket.1 += d;
    }
    out
}

/// Громкость шага типа: `basevol·(frustumrad − avg_dst)/frustumrad`, зажатая в
/// 0..1 (`gui.script:2911-2912`); `avg_dst = sum_dist/count` — СРЕДНЯЯ дальность.
pub fn footstep_volume(base: f32, sum_dist: f32, count: u32, frustum_rad: f32) -> f32 {
    if count == 0 || frustum_rad <= 0.0 {
        return 0.0;
    }
    let avg = sum_dist / count as f32;
    (base * (frustum_rad - avg) / frustum_rad).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sim::UnitId;

    fn walker(class: u16, x: f32, y: f32) -> UnitView {
        UnitView {
            naval: Default::default(),
            facing: (0.0, -1.0),
            id: UnitId {
                index: 0,
                generation: 0,
            },
            alive: true,
            owner: 0,
            class,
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
            strike_seq: 0,
            attack_state: None,
            clip_ticks: 0,
            clip_after_strike: false,
            prev_weapon_tag: None,
            weapon_ready: false,
            hidden: false,
            birth: false,
            stance: sim::Stance::Normal,
            guarding: false,
            direct_attack: false,
            walking: true,
            carry: sim::Carry::NONE,
            weapon_slot: 0,
            work: crate::logic::WorkKind::None,
            work_beat: 0,
            work_face: None,
            idle: false,
        }
    }

    /// §3.3: классификация типа шага по `usage` и защите от картечи.
    #[test]
    fn classify_by_usage() {
        assert_eq!(classify(23, 0), StepType::Peasant); // крестьянин
        assert_eq!(classify(8, 0), StepType::CavFast); // fasthorse
        assert_eq!(classify(22, 0), StepType::CavSlow); // hardhorse
        assert_eq!(classify(24, 0), StepType::CavSlow); // horseshooter
        assert_eq!(classify(10, 0), StepType::ArtWheels); // cannon
        assert_eq!(classify(9, 0), StepType::ArtWheels); // mortar
        assert_eq!(classify(31, 0), StepType::ArtWheels); // mcannon
        assert_eq!(classify(18, 0), StepType::ArtMortar); // supermortar
        assert_eq!(classify(0, 0), StepType::InfantryCloth); // прочая пехота
        assert_eq!(classify(0, 5), StepType::InfantryMetal); // латная
    }

    /// basevol: артиллерия тише пехоты, крестьянин без камня — совсем тихо.
    #[test]
    fn base_vol_by_type() {
        assert_eq!(StepType::InfantryCloth.base_vol(), 1.0);
        assert_eq!(StepType::CavFast.base_vol(), 1.0);
        assert_eq!(StepType::ArtWheels.base_vol(), 0.35);
        assert_eq!(StepType::Peasant.base_vol(), 0.1);
        assert_eq!(StepType::PeasantStone.base_vol(), 1.0);
    }

    /// Счётчики копят только идущих видимых внутри круга фрустума; стоящие,
    /// спрятанные и далёкие не в счёт, дальности суммируются.
    #[test]
    fn counters_gather_walking_in_frustum() {
        let step = |c: u16| Some(StepType::ALL[c as usize]);
        let mut units = vec![
            walker(0, 3.0, 0.0),  // infcloth, 3 от центра
            walker(0, 5.0, 0.0),  // infcloth, 5 от центра
            walker(4, 0.0, 2.0),  // cavfast, 2 от центра
            walker(0, 40.0, 0.0), // infcloth, за радиусом — не в счёт
        ];
        let mut standing = walker(0, 1.0, 0.0);
        standing.walking = false; // стоит — не в счёт
        units.push(standing);
        let mut hidden = walker(0, 1.0, 0.0);
        hidden.hidden = true; // в здании — не в счёт
        units.push(hidden);

        let c = footstep_counters(&units, step, (0.0, 0.0), 10.0);
        assert_eq!(c[StepType::InfantryCloth.index()], (2, 8.0), "3+5");
        assert_eq!(c[StepType::CavFast.index()], (1, 2.0));
        assert_eq!(c[StepType::ArtWheels.index()], (0, 0.0));
    }

    /// Громкость по средней дальности: в центре — basevol, у края — ноль.
    #[test]
    fn volume_falls_off_to_frustum_edge() {
        // Два юнита на средней дальности 5 из радиуса 10 → половина basevol.
        assert!((footstep_volume(1.0, 10.0, 2, 10.0) - 0.5).abs() < 1e-6);
        assert!((footstep_volume(1.0, 0.0, 3, 10.0) - 1.0).abs() < 1e-6);
        assert_eq!(
            footstep_volume(1.0, 40.0, 2, 10.0),
            0.0,
            "за краем — тишина"
        );
        assert_eq!(footstep_volume(1.0, 0.0, 0, 10.0), 0.0, "пусто — тишина");
    }
}
