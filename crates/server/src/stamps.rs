//! Каталог штампов лесов и камней и рулетка выбора паттерна из группы.
//!
//! Оригинал ставит лес не деревом, а **куском карты**: художник расставил
//! объекты внутри паттерна, генератор втыкает паттерн целиком
//! (`docs/spec/match-map.md` §3.3-3.4, `docs/spec/wood-stone-gathering.md`
//! §3.11). Отсюда узнаваемая картина леса: шаг между соседними деревьями
//! 1.1…1.5 тайла при минимуме 0.4, лес — пятно 7×6…24×31 тайла, в россыпи
//! камней всегда несколько деревьев.
//!
//! Каталог готовит встроенный хост или `spec-extractor --patterns`.
//! Если прочитать его не удалось, берётся
//! [`synthetic`] — каталог, СЛЕПЛЕННЫЙ ПО ЗАМЕРАМ разведки, а не прочитанный
//! из игры (`wood-stone-gathering.md` §3.11 п. 1). Он даёт ту же статистику
//! (шаг, габарит, состав), но не ту же раскладку; хост говорит вслух, каким
//! каталогом воспользовался.

use data::patterns::{
    GroupEntry, PatternDb, Stamp, StampGroup, StampObject, CACHE_VERSION, MILLI_TILE, STAMP_STONE,
    STAMP_WOOD,
};
use sim::rng::Rng;

/// Единица частоты рулетки — миллионная, как в кэше v6.
/// При затухании `Freq*0.2` частота не упирается в ноль:
/// нижний порог оригинала — 0.0001 (`_misc_PatternIncreaseFreq`,
/// misc.script:3588-3630), это ровно 100 наших единиц.
const FREQ_UNIT: i64 = 1_000_000;
/// `Freq := Max(Freq*0.2, 0.0001)` — нижний порог в единицах [`FREQ_UNIT`].
const FREQ_FLOOR: i64 = 100;

/// Каталог штампов: настоящий из кэша либо синтетический. Второе значение —
/// человекочитаемое «откуда взято» для журнала хоста.
pub fn load() -> (PatternDb, String) {
    load_from(&data::patterns::cache_path())
}

fn load_from(path: &std::path::Path) -> (PatternDb, String) {
    let reason = match PatternDb::load(path) {
        Ok(db) if !db.stamps.is_empty() => {
            let trees: usize = db.stamps.iter().map(|s| s.trees()).sum();
            let stones: usize = db.stamps.iter().map(|s| s.stones()).sum();
            let decor: usize = db.stamps.iter().map(|s| s.decor()).sum();
            let source = format!(
                "{} ({} штампов, {trees} деревьев, {stones} камней, {decor} декора)",
                path.display(),
                db.stamps.len()
            );
            return (db, source);
        }
        Ok(_) => format!("пустой каталог {}", path.display()),
        Err(e) => format!("{e:#}"),
    };
    (
        synthetic(),
        format!("СИНТЕТИКА по замерам разведки ({reason} — запустите spec-extractor --patterns)"),
    )
}

/// Состояние частот на всю генерацию: у оригинала `Freq` живёт в загруженном
/// `generator.cfg` и **гаснет с каждым успешным использованием**
/// (`_misc_PatternIncreaseFreq`: `Freq := Max(Freq*0.2, 0.0001)`), причём
/// пересевы `SetRandomKey` его не сбрасывают (`match-map.md` §3.4). То есть
/// один и тот же лес второй раз выпадает в пять раз реже, третий — в
/// двадцать пять.
pub struct Roulette {
    /// Частоты по группам, параллельно `db.groups[i].entries`.
    freq: Vec<Vec<i64>>,
}

impl Roulette {
    pub fn new(db: &PatternDb) -> Self {
        Roulette {
            freq: db
                .groups
                .iter()
                .map(|g| {
                    g.entries
                        .iter()
                        .map(|e| e.freq_micro * (FREQ_UNIT / data::patterns::FREQ_MICRO))
                        .collect()
                })
                .collect(),
        }
    }

    /// `_misc_GetPatternNameByParser` (misc.script:3634-3653): один бросок
    /// `RandomExt*FreqSum` и линейный поиск. Паттерн с `Freq = 0` не
    /// выбирается никогда (в поставке такие есть — `mng4`, `mni4`, `mnc4`).
    ///
    /// Возвращает `(индекс группы, номер записи, индекс штампа)`.
    pub fn pick(&mut self, db: &PatternDb, group: &str, rng: &mut Rng) -> Option<(usize, usize)> {
        let gi = db.groups.iter().position(|g| g.name == group)?;
        let freq = &self.freq[gi];
        let sum: i64 = freq.iter().sum();
        if sum <= 0 {
            return None;
        }
        let mut r = rng.range(sum as u64) as i64;
        for (i, f) in freq.iter().enumerate() {
            r -= *f;
            if r < 0 {
                return Some((gi, i));
            }
        }
        Some((gi, freq.len() - 1))
    }

    /// Штамп группы по результату [`Roulette::pick`].
    pub fn stamp<'a>(&self, db: &'a PatternDb, at: (usize, usize)) -> Option<&'a Stamp> {
        db.stamp(db.groups[at.0].entries[at.1].stamp)
    }

    /// Успешная постановка гасит частоту.
    pub fn used(&mut self, at: (usize, usize)) {
        let f = &mut self.freq[at.0][at.1];
        if *f > 0 {
            *f = (*f / 5).max(FREQ_FLOOR);
        }
    }
}

// ---- Синтетический каталог ---------------------------------------------

/// Замер разведки, `wood-stone-gathering.md` §3.11 п. 1 и `match-map.md` §3.7:
/// `(группа, штампов, деревьев мин..макс, камней мин..макс, габарит облака в
/// десятых тайла (bbox), шаг между узлами в сотых тайла)`.
///
/// Шаг взят по медиане расстояния до ближайшего соседа: дерево 1.1…1.5 тайла,
/// камень 1.4…1.6 (минимум по всем замерам — 0.4 тайла).
struct SynthGroup {
    name: &'static str,
    stamps: u32,
    trees: (u32, u32),
    stones: (u32, u32),
    /// Габарит облака объектов, тайлы: `(w_min..w_max, h_min..h_max)`.
    bbox: (u32, u32),
    step_centi: u32,
}

/// Таблица замеров: числа те же, что в таблицах спек, с точностью до
/// округления средних.
const SYNTH: [SynthGroup; 17] = [
    SynthGroup {
        name: "forests_pinefir_big",
        stamps: 6,
        trees: (83, 235),
        stones: (0, 0),
        bbox: (23, 35),
        step_centi: 118,
    },
    SynthGroup {
        name: "forests_spruce_big",
        stamps: 4,
        trees: (77, 94),
        stones: (0, 0),
        bbox: (18, 18),
        step_centi: 115,
    },
    SynthGroup {
        name: "forests_pine_big",
        stamps: 8,
        trees: (44, 58),
        stones: (0, 0),
        bbox: (12, 11),
        step_centi: 114,
    },
    SynthGroup {
        name: "forests_pine_big_2",
        stamps: 3,
        trees: (44, 50),
        stones: (0, 0),
        bbox: (13, 12),
        step_centi: 114,
    },
    SynthGroup {
        name: "forests_spruce_medium",
        stamps: 4,
        trees: (59, 88),
        stones: (0, 0),
        bbox: (16, 16),
        step_centi: 120,
    },
    SynthGroup {
        name: "forests_pinefir_medium",
        stamps: 6,
        trees: (36, 66),
        stones: (0, 0),
        bbox: (14, 13),
        step_centi: 125,
    },
    SynthGroup {
        name: "forests_pine_medium",
        stamps: 10,
        trees: (7, 21),
        stones: (0, 0),
        bbox: (8, 6),
        step_centi: 126,
    },
    SynthGroup {
        name: "forests_pinefir_small",
        stamps: 6,
        trees: (24, 34),
        stones: (0, 0),
        bbox: (10, 9),
        step_centi: 120,
    },
    SynthGroup {
        name: "forests_pine_small",
        stamps: 6,
        trees: (1, 10),
        stones: (0, 0),
        bbox: (6, 5),
        step_centi: 130,
    },
    SynthGroup {
        name: "stones",
        stamps: 7,
        trees: (0, 5),
        stones: (9, 18),
        bbox: (8, 6),
        step_centi: 145,
    },
    SynthGroup {
        name: "stoneforests",
        stamps: 8,
        trees: (16, 31),
        stones: (7, 13),
        bbox: (13, 9),
        step_centi: 140,
    },
    SynthGroup {
        name: "plain_big",
        stamps: 11,
        trees: (7, 31),
        stones: (0, 7),
        bbox: (20, 16),
        step_centi: 150,
    },
    SynthGroup {
        name: "plain_medium",
        stamps: 24,
        trees: (0, 4),
        stones: (0, 0),
        bbox: (14, 12),
        step_centi: 150,
    },
    SynthGroup {
        name: "plain_small",
        stamps: 19,
        trees: (0, 6),
        stones: (0, 0),
        bbox: (6, 5),
        step_centi: 150,
    },
    // Болота разведка не мерила (в таблице `match-map.md` §3.7 их нет): числа
    // сняты нашим же экстрактором с `pattern.lib`. `swamp_big` — 41…132 дерева
    // на штамп, и болота в сумме дают заметную долю леса карты.
    SynthGroup {
        name: "swamp_big",
        stamps: 2,
        trees: (41, 132),
        stones: (0, 0),
        bbox: (18, 16),
        step_centi: 130,
    },
    SynthGroup {
        name: "swamp_medium",
        stamps: 20,
        trees: (0, 33),
        stones: (0, 0),
        bbox: (12, 10),
        step_centi: 130,
    },
    SynthGroup {
        name: "swamp_small",
        stamps: 11,
        trees: (0, 5),
        stones: (0, 0),
        bbox: (5, 4),
        step_centi: 130,
    },
];

/// Каталог, слепленный по замерам, — замена на машине без копии игры.
///
/// **Это ДОЛГ, а не перенос.** Раскладка внутри штампа здесь своя: узлы
/// садятся по спирали Фибоначчи с шагом из замера, тогда как в оригинале её
/// рисовал художник. Совпадают статистики (число узлов, габарит облака,
/// медианный шаг), не совпадают конкретные позиции.
///
/// Генератор детерминирован: собственный [`Rng`] от фиксированного сида, ни
/// времени, ни внешней случайности.
pub fn synthetic() -> PatternDb {
    let mut rng = Rng::new(0x5354_414D_5053_0001);
    let mut stamps: Vec<Stamp> = Vec::new();
    let mut groups: Vec<StampGroup> = Vec::new();
    for g in &SYNTH {
        let mut entries = Vec::new();
        for k in 0..g.stamps {
            // Число узлов раскладывается ровно по вилке замера: первый штамп
            // группы — минимум, последний — максимум.
            let lerp = |lo: u32, hi: u32| -> u32 {
                if g.stamps <= 1 {
                    return lo;
                }
                lo + (hi - lo) * k / (g.stamps - 1)
            };
            let trees = lerp(g.trees.0, g.trees.1);
            let stones = lerp(g.stones.0, g.stones.1);
            let index = stamps.len() as u32;
            stamps.push(synth_stamp(
                &format!("synth_{}_{k}", g.name),
                trees,
                stones,
                g.bbox,
                g.step_centi,
                &mut rng,
            ));
            entries.push(GroupEntry {
                stamp: index,
                freq_micro: data::patterns::FREQ_MICRO,
            });
        }
        groups.push(StampGroup {
            name: g.name.to_string(),
            entries,
        });
    }
    PatternDb {
        version: CACHE_VERSION,
        groups,
        stamps,
    }
}

/// Один синтетический штамп: узлы по спирали Фибоначчи внутри эллипса
/// `bbox/2`, чтобы медианный шаг до ближайшего соседа лёг в замер.
fn synth_stamp(
    name: &str,
    trees: u32,
    stones: u32,
    bbox: (u32, u32),
    step_centi: u32,
    rng: &mut Rng,
) -> Stamp {
    let total = trees + stones;
    let mut objects: Vec<StampObject> = Vec::new();
    // Полуоси облака — ровно из замера bbox: он и держит габарит леса.
    // Медианный шаг при этом получается сам собой (у подсолнечной раскладки
    // `nn ≈ 1.075/sqrt(плотность)`) и проверяется тестом.
    let (rx, rz) = (bbox.0 as f64 / 2.0, bbox.1 as f64 / 2.0);
    // Замеренный шаг здесь не ВХОД, а ПРОВЕРКА: он вытекает из числа узлов и
    // габарита облака, и его сходимость с замером держит тест
    // `mapgen::tests::spacing_inside_forests_and_stone_patches_matches_the_measurement`.
    let _ = step_centi;
    // Золотой угол — раскладка, у которой соседи равноудалены (подсолнух).
    const GOLDEN: f64 = 2.399_963_229_728_653;
    for i in 0..total {
        let t = (i as f64 + 0.5) / total.max(1) as f64;
        let r = t.sqrt();
        let a = GOLDEN * i as f64;
        // Дрожание ±0.2 тайла: без него спираль слишком регулярна и все шаги
        // выходят одинаковыми.
        let jx = (rng.range(401) as f64 - 200.0) / 1000.0;
        let jz = (rng.range(401) as f64 - 200.0) / 1000.0;
        let x = (r * a.cos() * rx + jx) * MILLI_TILE as f64;
        let z = (r * a.sin() * rz + jz) * MILLI_TILE as f64;
        let wood = i < trees;
        objects.push(StampObject {
            matrix: None,
            kind: if wood { STAMP_WOOD } else { STAMP_STONE },
            // Порода синтетики — самые частые объекты живой библиотеки:
            // сосна `pine1` (963 вхождения) и россыпь `stones` (14).
            art: data::patterns::art_index(if wood { "pine1" } else { "stones" }),
            x: x.round() as i32,
            z: z.round() as i32,
        });
    }
    // Габарит штампа — облако плюс поле в 2 тайла с каждой стороны: у
    // оригинала маска заметно шире облака объектов (`match-map.md` §3.3).
    // `width`/`height` — ВЕРШИНЫ, клеток маски на единицу меньше по каждой оси
    // (`data::patterns::Stamp::mask`).
    let width = bbox.0 + 4;
    let height = bbox.1 + 4;
    let (tw, th) = (width - 1, height - 1);
    // Маска: участвует (байт 0) эллипс по размеру облака, поля заняты (байт 1).
    let mut mask = vec![1u8; (tw * th) as usize];
    let (cx, cz) = ((tw - 1) as f64 / 2.0, (th - 1) as f64 / 2.0);
    for z in 0..th {
        for x in 0..tw {
            let dx = (x as f64 - cx) / (bbox.0 as f64 / 2.0).max(1.0);
            let dz = (z as f64 - cz) / (bbox.1 as f64 / 2.0).max(1.0);
            if dx * dx + dz * dz <= 1.0 {
                mask[(z * tw + x) as usize] = 0;
            }
        }
    }
    // Поля высот и печёной коллизии у синтетики нет: обе снимаются только с
    // `.pattern`, а придуманный рельеф был бы не «похоже», а неправдой.
    Stamp {
        name: name.to_string(),
        width,
        height,
        mask,
        objects,
        waters: Vec::new(),
        height_field: None,
        collision_stand: false,
        collision: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_reports_the_cache_version() {
        let path = std::env::temp_dir().join(format!("m4-s5-server-{}.bin", std::process::id()));
        std::fs::File::create_new(&path).unwrap();
        let mut old = synthetic();
        old.version = CACHE_VERSION - 1;
        old.save(&path).unwrap();
        let (db, source) = load_from(&path);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(db, synthetic());
        assert!(source.contains(&format!(
            "версии {}, ожидалась {CACHE_VERSION}",
            old.version
        )));
    }

    /// Синтетика воспроизводима и покрывает все группы, которые спрашивает
    /// генератор.
    #[test]
    fn synthetic_is_deterministic_and_complete() {
        let a = synthetic();
        let b = synthetic();
        assert_eq!(a, b, "два вызова синтетики — один каталог");
        for g in data::patterns::RESOURCE_GROUPS {
            let grp = a.group(g).unwrap_or_else(|| panic!("нет группы {g}"));
            assert!(!grp.entries.is_empty(), "группа {g} пуста");
        }
    }

    /// Затухание частоты: после успеха тот же штамп в пять раз реже, и
    /// частота не проваливается ниже порога `0.0001`.
    #[test]
    fn frequency_decays_by_five_and_stops_at_the_floor() {
        let db = synthetic();
        let mut r = Roulette::new(&db);
        let gi = db.groups.iter().position(|g| g.name == "stones").unwrap();
        assert_eq!(r.freq[gi][0], FREQ_UNIT);
        r.used((gi, 0));
        assert_eq!(r.freq[gi][0], FREQ_UNIT / 5);
        for _ in 0..20 {
            r.used((gi, 0));
        }
        assert_eq!(
            r.freq[gi][0], FREQ_FLOOR,
            "порог 0.0001 из misc.script:3620"
        );
    }

    /// `Freq = 0` не выбирается никогда — на этом стоят `mng4`/`mni4`/`mnc4`.
    #[test]
    fn zero_frequency_is_never_picked() {
        let db = PatternDb {
            version: CACHE_VERSION,
            groups: vec![StampGroup {
                name: "g".into(),
                entries: vec![
                    GroupEntry {
                        stamp: 0,
                        freq_micro: 0,
                    },
                    GroupEntry {
                        stamp: 1,
                        freq_micro: data::patterns::FREQ_MICRO,
                    },
                ],
            }],
            stamps: vec![Stamp::default(), Stamp::default()],
        };
        let mut r = Roulette::new(&db);
        let mut rng = Rng::new(1);
        for _ in 0..200 {
            assert_eq!(r.pick(&db, "g", &mut rng), Some((0, 1)));
        }
    }
}
