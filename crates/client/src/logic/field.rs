//! Материал клетки поля пшеницы (`docs/spec/field-growth.md` §3.10).
//!
//! Поле — единственный env-объект, у которого КАРТИНКА меняется по ходу жизни,
//! и меняется у него ровно ОДНА величина: имя материала. Меш остаётся тем же
//! на всех восьми стадиях (`env/env.inc/ontagstates.inc` для еды зовёт только
//! `SetGameObjectMyMaterialName`; смена актёра есть лишь в ветке дерева,
//! `ontagstates.inc:65-66`), масштаб и разворот тоже не трогаются.
//!
//! Поэтому вся «стадийность» поля у клиента — вот эта чистая функция от
//! сим-состояния клетки: фаза [`sim::field::FieldState`], визуальная стадия
//! роста [`sim::field::Field::stage`] (её ядро считает по таймеру,
//! `nothing.inc:46-47`) и запас `ResourceNode::hits` (`nothing.inc:72-76`).
//! В state-hash имя материала не входит — это чистый визуал (§3.9), но
//! случайности в нём нет ни грамма: два клиента на одном снапшоте обязаны
//! показать одну и ту же стадию.
//!
//! Зимний суффикс `w` (`ontagstates.inc:92-94, 121-122, 137-138`) —
//! настройка КАРТЫ (`GetSeasonType`), а не сим-состояние, поэтому он отдельным
//! аргументом [`FieldMat::name`].

use sim::field::{Field, FieldState, STAGE_1_HP, STAGE_2_HP};

/// Восемь материалов клетки поля (`data/materials/env/env.mat`, секции
/// `field`, `field1..field7`; зимние — `fieldw`, `field1w..field7w`,
/// `env.mat:865-1019`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FieldMat {
    /// `field1` — первые 21.875 с роста.
    Grow1,
    /// `field2` — 21.875…43.75 с.
    Grow2,
    /// `field3` — 43.75…65.625 с.
    Grow3,
    /// `field4` — 65.625…87.5 с.
    Grow4,
    /// `field` (без цифры) — созревшее поле, запас ≥ 13000.
    Ripe,
    /// `field5` — объеденное, 5000 ≤ запас < 13000.
    Eaten1,
    /// `field6` — почти выбитое, запас < 5000.
    Eaten2,
    /// `field7` — жнивьё: 21.875 с отдыха после жатвы.
    Stubble,
}

impl FieldMat {
    /// Имя материала игры. `winter` — карта зимняя (`GetSeasonType = 2`),
    /// тогда суффикс `w`.
    pub fn name(self, winter: bool) -> &'static str {
        match (self, winter) {
            (FieldMat::Grow1, false) => "field1",
            (FieldMat::Grow2, false) => "field2",
            (FieldMat::Grow3, false) => "field3",
            (FieldMat::Grow4, false) => "field4",
            (FieldMat::Ripe, false) => "field",
            (FieldMat::Eaten1, false) => "field5",
            (FieldMat::Eaten2, false) => "field6",
            (FieldMat::Stubble, false) => "field7",
            (FieldMat::Grow1, true) => "field1w",
            (FieldMat::Grow2, true) => "field2w",
            (FieldMat::Grow3, true) => "field3w",
            (FieldMat::Grow4, true) => "field4w",
            (FieldMat::Ripe, true) => "fieldw",
            (FieldMat::Eaten1, true) => "field5w",
            (FieldMat::Eaten2, true) => "field6w",
            (FieldMat::Stubble, true) => "field7w",
        }
    }
}

/// Материал клетки по её сим-состоянию — таблица §3.10 буква в букву.
///
/// * `Growing` — стадия из таймера роста: ядро держит её в
///   [`Field::stage`] (`floor(progress·4)`, `nothing.inc:46-47`), а
///   `OnTagStates` переводит `visual_stage_{s}` в материал `<base>{s+1}`
///   (`ontagstates.inc:129-139`) — отсюда сдвиг на единицу;
/// * `Ripe` — по ЗАПАСУ, а не по времени (`nothing.inc:72-76`): пороги 13000
///   и 5000 из 25000;
/// * `Resting` — жнивьё, всю фазу (`ontagstates.inc:90-93`).
///
/// Стадия роста берётся у ядра, а не пересчитывается по таймеру, ровно ради
/// микродетали второго цикла (§3.7): на переходе «отдых → рост» ядро ставит
/// `stage = 0` (материал `field1`), но таймер при этом НЕ сбрасывается, и уже
/// на следующем тике формула даёт `stage = 1`. То есть `field1` во втором
/// цикле виден один тик и практически не заметен — это поведение оригинала, и
/// пересчёт «по секундам» на стороне клиента его бы стёр.
pub fn material(f: &Field, hits: i64) -> FieldMat {
    match f.state {
        FieldState::Growing => match f.stage {
            0 => FieldMat::Grow1,
            1 => FieldMat::Grow2,
            2 => FieldMat::Grow3,
            _ => FieldMat::Grow4,
        },
        FieldState::Ripe => {
            if hits < STAGE_2_HP {
                FieldMat::Eaten2
            } else if hits < STAGE_1_HP {
                FieldMat::Eaten1
            } else {
                FieldMat::Ripe
            }
        }
        FieldState::Resting => FieldMat::Stubble,
    }
}

/// Угол декали под клеткой, ГРАДУСЫ. В оригинале это бросок монеты
/// (`writenewp.inc:25-28`: `random > 0.5` → 45°, иначе 45+180), причём
/// бросок делается ОТДЕЛЬНО на сервере и на сетевом клиенте
/// (`readnewp.inc:41-47`), то есть в оригинале угол заведомо не
/// синхронизирован — чистый визуал. У нас случайность в клиенте запрещена,
/// поэтому монету бросает бит хэша координат клетки (§3.9).
pub fn decal_angle_deg(hash: u64) -> f32 {
    if hash & 1 == 0 {
        45.0
    } else {
        225.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sim::{Fx, Map, World, V2};

    /// Тиков в секунде (тик 50 мс).
    const TPS: u32 = 20;

    fn world_with_field() -> (World, usize) {
        let mut w = World::new(1, Map::open(64, 64), Vec::new());
        let id = w.spawn_field(V2::new(Fx::from_num(20), Fx::from_num(20)));
        (w, id.index as usize)
    }

    fn mat(w: &World, i: usize) -> &'static str {
        let n = &w.nodes[i];
        material(&n.field.expect("клетка поля"), n.hits).name(false)
    }

    fn tick(w: &mut World, n: u32) {
        for _ in 0..n {
            w.step(&[]);
        }
    }

    /// §8.1: материал по фазе — ровно таблица §3.10 на живом ядре.
    #[test]
    fn material_follows_the_life_cycle() {
        let (mut w, i) = world_with_field();
        // Свежая клетка: `initial.inc:98-104` → visual_stage_0 → field1.
        assert_eq!(mat(&w, i), "field1");
        // Границы стадий роста: 21.875 / 43.75 / 65.625 с (§3.4).
        tick(&mut w, 21 * TPS);
        assert_eq!(mat(&w, i), "field1", "21 с — ещё первая стадия");
        tick(&mut w, TPS + TPS / 2); // 22.5 с
        assert_eq!(mat(&w, i), "field2", "22 с — вторая стадия");
        tick(&mut w, 22 * TPS); // 44.5 с
        assert_eq!(mat(&w, i), "field3");
        tick(&mut w, 22 * TPS); // 66.5 с
        assert_eq!(mat(&w, i), "field4");
        // 87.5 с — созревание: материал без цифры и запас 25000.
        tick(&mut w, 22 * TPS); // 88.5 с
        assert_eq!(mat(&w, i), "field", "88 с — созрело");
        assert_eq!(w.nodes[i].hits, sim::field::FIELD_MAX_HP);
        // Жатва: пороги по ЗАПАСУ.
        w.nodes[i].hits = 12_999;
        tick(&mut w, 1);
        assert_eq!(mat(&w, i), "field5", "hp = 12999");
        w.nodes[i].hits = 4_999;
        tick(&mut w, 1);
        assert_eq!(mat(&w, i), "field6", "hp = 4999");
        // Первая смерть (hp < 0) — жнивьё.
        w.nodes[i].hits = -1;
        tick(&mut w, 1);
        assert_eq!(mat(&w, i), "field7", "сразу после первой смерти");
    }

    /// §8.2 и §3.7: во ВТОРОМ цикле `field1` не виден — таймер после жнивья не
    /// сбрасывается, и первый же тик роста даёт сразу `field2`
    /// (`nothing.inc:34, 46-47`). Микродеталь оригинала, которую легко
    /// «починить» и тем самым сломать.
    #[test]
    fn second_cycle_skips_the_first_stage() {
        let (mut w, i) = world_with_field();
        // Доводим до зрелости и убиваем первый раз.
        tick(&mut w, 88 * TPS);
        assert_eq!(mat(&w, i), "field");
        w.nodes[i].hits = -1;
        tick(&mut w, 1);
        assert_eq!(mat(&w, i), "field7");
        // Отдых 21.875 с — всё это время жнивьё.
        tick(&mut w, 21 * TPS);
        assert_eq!(mat(&w, i), "field7", "21 с отдыха — ещё жнивьё");
        // Переход «отдых → рост»: ядро ставит stage = 0, то есть field1, но
        // ровно на один тик.
        while w.nodes[i].field.expect("клетка").state == sim::field::FieldState::Resting {
            tick(&mut w, 1);
        }
        assert_eq!(mat(&w, i), "field1", "тик перехода — field1 мелькнул");
        tick(&mut w, 1);
        assert_eq!(
            mat(&w, i),
            "field2",
            "следующий тик — сразу field2, не field1"
        );
        // И дальше цикл идёт нормально, до зрелости остаётся 87.5 − 21.875 с.
        tick(&mut w, 66 * TPS);
        assert_eq!(
            mat(&w, i),
            "field",
            "второй раз созрело через 87.5 с от смерти"
        );
    }

    /// Зима — тот же набор с суффиксом `w` (`env.mat:865-1019`).
    #[test]
    fn winter_suffix_covers_all_eight() {
        let summer = [
            "field1", "field2", "field3", "field4", "field", "field5", "field6", "field7",
        ];
        let all = [
            FieldMat::Grow1,
            FieldMat::Grow2,
            FieldMat::Grow3,
            FieldMat::Grow4,
            FieldMat::Ripe,
            FieldMat::Eaten1,
            FieldMat::Eaten2,
            FieldMat::Stubble,
        ];
        for (m, s) in all.iter().zip(summer) {
            assert_eq!(m.name(false), s);
            assert_eq!(m.name(true), format!("{s}w"));
        }
    }

    /// Угол декали — два значения и оба встречаются (иначе «случайность»
    /// выродилась бы в константу).
    #[test]
    fn decal_angle_is_a_coin_from_the_hash() {
        assert_eq!(decal_angle_deg(0), 45.0);
        assert_eq!(decal_angle_deg(1), 225.0);
        let n = (0..64u64).filter(|h| decal_angle_deg(*h) == 45.0).count();
        assert_eq!(n, 32, "половина на половину");
    }
}
