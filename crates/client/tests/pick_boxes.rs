//! Планка `data`: коробки клика юнитов — из `.prop` игрока, число в число.
//!
//! Оригинал стреляет по объекту лучом и проверяет пересечение с его AABB
//! (`GetGameObjectRayCastAABBByHandle`, `control.script:184`). Коробка —
//! авторская: эталон шаблона `objects/ref/refunit.prop:83-92`, а класс может
//! задать свою в собственном `.prop`. Здесь запинены и разведка («кто задаёт
//! свою»), и сами числа тех, кто задаёт.

use client::logic::pick::{self, HitBox};
use std::path::{Path, PathBuf};

fn game_dir() -> Option<PathBuf> {
    importer::find_game_dir(None).ok()
}

/// sid всех `data/objects/units/*.prop` копии игрока.
fn unit_sids(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(dir.join("data").join("objects").join("units"))
        .expect("data/objects/units")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("prop"))
        })
        .filter_map(|p| p.file_stem().map(|s| s.to_string_lossy().to_lowercase()))
        .collect();
    out.sort();
    out
}

/// Коробка класса тем же путём, каким её берёт клиент (`game::class_pick_boxes`).
fn box_of(dir: &Path, sid: &str) -> HitBox {
    let s = importer::load_shape(dir, importer::RACE_UNITS, sid).expect("<sid>.prop");
    pick::hit_box_from_aabb(s.aabb_min, s.aabb_max, s.aabb_custom)
}

/// Свою коробку задают РОВНО 14 файлов из 140, и это те самые 14: пять
/// артиллерийских (они в ядре есть) и девять корабельных (кораблей в ядре
/// нет вовсе). Тест на убийство: сместится корпус игры — разойдётся список,
/// а не молча поедут клики.
#[test]
fn exactly_fourteen_unit_props_carry_their_own_box() {
    let Some(dir) = game_dir() else { return };
    let sids = unit_sids(&dir);
    assert_eq!(sids.len(), 140, "файлов data/objects/units/*.prop");

    let custom: Vec<&str> = sids
        .iter()
        .filter(|sid| {
            importer::load_shape(&dir, importer::RACE_UNITS, sid)
                .expect("<sid>.prop")
                .aabb_custom
        })
        .map(|s| s.as_str())
        .collect();
    assert_eq!(
        custom,
        [
            // Артиллерия — она и попадает в ядро.
            "battleship",
            "cannon",
            "chaika",
            "ferry",
            "fishboat",
            "framegun",
            "frigate",
            "galley",
            "howitzer",
            "mortar",
            "multicannon",
            "xebec",
            "yacht",
            "yachttur",
        ],
        "список классов со своим CustomBoundingAABB"
    );
    let ships = [
        "battleship",
        "chaika",
        "ferry",
        "fishboat",
        "frigate",
        "galley",
        "xebec",
        "yacht",
        "yachttur",
    ];
    let land: Vec<&str> = custom.into_iter().filter(|s| !ships.contains(s)).collect();
    assert_eq!(
        land,
        ["cannon", "framegun", "howitzer", "mortar", "multicannon"],
        "наземных со своей коробкой ровно пять"
    );

    // Ловушка `ferry.prop`: над живой коробкой лежит ЗАКОММЕНТИРОВАННАЯ
    // (`ferry.prop:51-56`), и она в файле ПЕРВАЯ, а
    // `importer::text::parse_kv` строки с `//` не выбрасывает. Спасает
    // правило точки в `kv_get` (ключ `//custom…` не оканчивается на
    // `.custom…`), и проверить это надо числом: живая коробка ±4.25, а не
    // ±1 из комментария.
    assert_eq!(
        box_of(&dir, "ferry").max,
        (4.25, 1.0, 4.25),
        "прочитана закомментированная коробка"
    );
}

/// Числа пяти артиллерийских коробок — по строкам файлов, каждая своя.
#[test]
fn five_artillery_boxes_come_from_their_own_prop() {
    let Some(dir) = game_dir() else { return };

    // `objects/units/cannon.prop:49-54`.
    assert_eq!(
        box_of(&dir, "cannon"),
        HitBox {
            min: (-0.35, 0.1, -0.35),
            max: (0.35, 0.6, 0.35),
        }
    );
    // `objects/units/framegun.prop:49-54` — те же числа, что у пушки.
    assert_eq!(
        box_of(&dir, "framegun"),
        HitBox {
            min: (-0.35, 0.1, -0.35),
            max: (0.35, 0.6, 0.35),
        }
    );
    // `objects/units/howitzer.prop:49-54`: низ ровно по земле, верх 0.7.
    assert_eq!(
        box_of(&dir, "howitzer"),
        HitBox {
            min: (-0.35, 0.0, -0.35),
            max: (0.35, 0.7, 0.35),
        }
    );
    // `objects/units/mortar.prop:69-74`: след ЭТАЛОННЫЙ (±0.25), а верх
    // всего 0.5 — у мортиры кирпич меняет только высоту. `DefaultScale`
    // (`:63-65`, 0.38) на коробку не множится: она задана в тайлах.
    assert_eq!(
        box_of(&dir, "mortar"),
        HitBox {
            min: (-0.25, 0.0, -0.25),
            max: (0.25, 0.5, 0.25),
        }
    );
    // `objects/units/multicannon.prop:49-54` — самая широкая, ±0.4.
    assert_eq!(
        box_of(&dir, "multicannon"),
        HitBox {
            min: (-0.4, 0.05, -0.4),
            max: (0.4, 0.75, 0.4),
        }
    );
}

/// Обе стороны отсрочки сходятся разом: по краям лафета стало ПОПАДАТЬ, по
/// верху — перестало. Проверяется на самих числах игры, а не на выдуманных.
#[test]
fn artillery_click_gains_the_sides_and_loses_the_top() {
    let Some(dir) = game_dir() else { return };
    let at = (10.0, 10.0);
    for sid in ["cannon", "framegun", "howitzer", "multicannon"] {
        let b = box_of(&dir, sid);
        // Край лафета в 0.3 тайла от центра: эталонная коробка (±0.25) там
        // уже кончилась, авторская — нет.
        let side = pick::Ray::vertical((at.0 + 0.3, at.1));
        assert!(b.hits(side, at), "{sid}: край лафета обязан кликаться");
        assert!(
            !HitBox::UNIT.hits(side, at),
            "{sid}: эталон там промахивался"
        );
    }
    for sid in ["cannon", "framegun", "howitzer", "mortar", "multicannon"] {
        let b = box_of(&dir, sid);
        // Верх силуэта на 0.8 тайла: у пехоты там ещё корпус (эталон до
        // 0.90), у артиллерии — воздух (самый высокий верх 0.75 у
        // многостволки). Луч ПОЛОГИЙ (глаз на высоте 1.0 в четырёх тайлах
        // перед целью, точка приказа в шестнадцати за ней): над коробкой он
        // идёт в 0.78…0.82 тайла, то есть 0.75 многостволки не задевает.
        let over = pick::Ray::new((at.0, 1.0, at.1 - 4.0), (at.0, at.1 + 16.0));
        assert!(HitBox::UNIT.hits(over, at), "эталон ловит клик на 0.8");
        assert!(
            !b.hits(over, at),
            "{sid}: над стволом на 0.8 тайла — воздух"
        );
        assert!(b.max.1 < HitBox::UNIT.max.1, "{sid}: верх ниже эталонного");
    }
}

/// Коробки НАЗЕМНЫХ классов симметричны по X и Z — поэтому разворот объекта
/// на попадание не влияет и коробку законно держать в мировых осях.
///
/// А вот «все коробки поставки симметричны» — НЕВЕРНО: у шести корабельных из
/// девяти нос и корма разной длины (`battleship` −3.0…3.5 по Z), и мировая
/// коробка для них была бы неправдой. Кораблей в ядре нет, так что упрощение
/// сегодня законно; появятся — коробку придётся вращать вокруг Y. Числа
/// запинены здесь, чтобы этот долг не потерялся.
#[test]
fn land_boxes_are_symmetric_so_yaw_does_not_matter() {
    let Some(dir) = game_dir() else { return };
    let mut skewed: Vec<String> = Vec::new();
    for sid in unit_sids(&dir) {
        let s = importer::load_shape(&dir, importer::RACE_UNITS, &sid).expect("<sid>.prop");
        if !s.aabb_custom {
            continue;
        }
        if s.aabb_min[0] != -s.aabb_max[0] || s.aabb_min[2] != -s.aabb_max[2] {
            skewed.push(sid);
        }
    }
    assert_eq!(
        skewed,
        [
            "battleship",
            "frigate",
            "galley",
            "xebec",
            "yacht",
            "yachttur"
        ],
        "несимметричны только корабли (в ядро они не попадают)"
    );
    for sid in ["cannon", "framegun", "howitzer", "mortar", "multicannon"] {
        let b = box_of(&dir, sid);
        assert_eq!(b.min.0, -b.max.0, "{sid}: X");
        assert_eq!(b.min.2, -b.max.2, "{sid}: Z");
    }
}

/// Остальные 126 классов живут ЭТАЛОННОЙ коробкой юнита — не кубом ±0.5 из
/// `PropShape::default` (тот от шаблона ЗДАНИЙ, `refbuilding.prop:85-94`).
#[test]
fn every_other_class_keeps_the_unit_template_box() {
    let Some(dir) = game_dir() else { return };
    let plain: Vec<String> = unit_sids(&dir)
        .into_iter()
        .filter(|sid| {
            !importer::load_shape(&dir, importer::RACE_UNITS, sid)
                .expect("<sid>.prop")
                .aabb_custom
        })
        .collect();
    assert_eq!(plain.len(), 126, "классов без своей коробки");
    for sid in plain {
        assert_eq!(box_of(&dir, &sid), HitBox::UNIT, "{sid}");
    }
    assert_eq!(HitBox::UNIT.min, (-0.25, -0.1, -0.25), "refunit.prop:83-87");
    assert_eq!(HitBox::UNIT.max, (0.25, 0.90, 0.25), "refunit.prop:88-92");
}

/// Коробка `.prop` — последнее слово для наземных классов: рантайм её не
/// правит.
///
/// Единственный сеттер AABB у юнитов (`SetGameObjectCustomBoundingAABBByHandle`
/// в `SetCustomCollisionInertia`, `units/unit.inc/initial.inc:21-56`) вызывается
/// только из ветки `if (_unit_IsWaterUnit(myHnd))`, и `else` у неё нет
/// (`:239-257`) — все до одного вызова помечены корабельными basename. Будь
/// иначе, наша статическая таблица врала бы уже на спавне.
#[test]
fn runtime_never_widens_the_box_of_a_land_unit() {
    let Some(dir) = game_dir() else { return };
    let path = dir
        .join("data")
        .join("scripts")
        .join("units")
        .join("unit.inc")
        .join("initial.inc");
    // Комментарии скриптов игры лежат в cp1251, поэтому чтение lossy — как в
    // `world_effects.rs`.
    let bytes = std::fs::read(&path).expect("units/unit.inc/initial.inc");
    let text = String::from_utf8_lossy(&bytes).into_owned();
    assert_eq!(
        text.matches("SetGameObjectCustomBoundingAABBByHandle")
            .count(),
        1,
        "сеттер AABB у юнитов ровно один"
    );
    let ships = [
        "battleship",
        "chaika",
        "ferry",
        "fishboat",
        "frigate",
        "galley",
        "xebec",
        "yacht",
        "yachttur",
    ];
    let calls: Vec<&str> = text
        .lines()
        .filter(|l| l.contains("SetCustomCollisionInertia(myHnd"))
        .collect();
    assert!(
        !calls.is_empty(),
        "вызовы обязаны быть — иначе разбор устарел"
    );
    for line in calls {
        // Метка ветки `case basename of` стои́т до самого вызова.
        let label = line.split("SetCustomCollisionInertia").next().unwrap_or("");
        assert!(
            ships.iter().any(|s| label.contains(s)),
            "AABB раздувают не только кораблю: {}",
            line.trim()
        );
    }
    // И сама ветка — про воду.
    assert!(
        text.contains("_unit_IsWaterUnit(myHnd)"),
        "ветка воды на месте (initial.inc:239)"
    );
}

/// Планка `data` для ОКРУЖЕНИЯ (баг владельца 3): коробка клика дерева — это
/// столбик шаблона `objects/ref/refenv.prop:83-92`, а не габарит меша.
///
/// Числа [`HitBox::ENV`], [`HitBox::ENV_STONES`] и [`HitBox::ENV_FIELD`]
/// сверяются с САМИМИ файлами игры, все 354 штуки: `env_box_for` — таблица
/// (вложенную запись `CustomBoundingAABB* : struct.begin` разбирать в чужом
/// крейте нельзя), и без этого теста она бы молча разошлась с игрой.
///
/// Коробка дерева ниже кроны вчетверо: по мешу топор загорался над травой в
/// восьми тайлах от ствола, и приказ уходил на дерево, которого игрок не
/// показывал.
#[test]
fn env_pick_boxes_are_quoted_from_the_props() {
    let Some(dir) = game_dir() else { return };
    let env_dir = dir.join("data").join("objects").join("env");
    let mut files = 0usize;
    let mut custom = Vec::new();
    for entry in std::fs::read_dir(&env_dir).expect("data/objects/env") {
        let path = entry.expect("файл env").path();
        if !path
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("prop"))
        {
            continue;
        }
        files += 1;
        let sid = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_lowercase())
            .expect("имя файла");
        let text = std::fs::read_to_string(&path).expect("<sid>.prop");
        let own = prop_box(&text);
        let want = own.unwrap_or(HitBox::ENV);
        assert_eq!(
            pick::env_box_for(&sid),
            want,
            "{sid}.prop: таблица env_box_for разошлась с файлом игры"
        );
        if own.is_some() {
            custom.push(sid);
        }
    }
    assert_eq!(files, 354, "файлов data/objects/env/*.prop");
    custom.sort();
    assert_eq!(
        custom.len(),
        23,
        "своя коробка ровно у 23 файлов: {custom:?}"
    );
    assert!(custom.contains(&"field".to_string()));
    assert!(custom.iter().filter(|s| s.starts_with("stones")).count() == 22);

    // И сам шаблон: его числа — это HitBox::ENV, а флаг выборки взведён.
    let text = std::fs::read_to_string(dir.join("data/objects/ref/refenv.prop"))
        .expect("data/objects/ref/refenv.prop");
    assert_eq!(
        prop_box(&text),
        Some(HitBox::ENV),
        "refenv.prop разошёлся с константой HitBox::ENV"
    );
    assert!(
        text.contains("UseCustAABBinSP = True"),
        "коробка шаблона объявлена рабочей для выборки под курсором"
    );
}

/// `CustomBoundingAABBMin/Max` из текста `.prop`, ОБЕ записи: вложенная
/// (`: struct.begin` — так пишет окружение) и плоская (`.X = …` — так пишут
/// здания). `None` — секции в файле нет вовсе.
fn prop_box(text: &str) -> Option<HitBox> {
    let axis = |name: &str| -> Option<(f32, f32, f32)> {
        let mut xyz = [None; 3];
        let mut inside = false;
        for line in text.lines() {
            let t = line.trim();
            if t.starts_with(name) {
                if t.contains("struct.begin") {
                    inside = true;
                    continue;
                }
                // Плоская запись: `CustomBoundingAABBMin.X = -1.60`.
                for (i, ax) in ["X", "Y", "Z"].iter().enumerate() {
                    if let Some(rest) = t.strip_prefix(&format!("{name}.{ax}")) {
                        xyz[i] = rest.split('=').nth(1).and_then(|v| v.trim().parse().ok());
                    }
                }
                continue;
            }
            if inside {
                if t.contains("struct.end") {
                    inside = false;
                    continue;
                }
                for (i, ax) in ["X", "Y", "Z"].iter().enumerate() {
                    if let Some(rest) = t.strip_prefix(ax) {
                        if let Some(v) = rest.split('=').nth(1) {
                            xyz[i] = v.trim().parse().ok();
                        }
                    }
                }
            }
        }
        match xyz {
            [Some(x), Some(y), Some(z)] => Some((x, y, z)),
            _ => None,
        }
    };
    let min = axis("CustomBoundingAABBMin")?;
    let max = axis("CustomBoundingAABBMax")?;
    Some(HitBox { min, max })
}

#[test]
fn gate_local_boxes_match_props() {
    let Some(dir) = game_dir() else { return };
    for sid in ["eursga", "russga", "tursga", "ukrwga"] {
        for variation in 14..=17 {
            let prop = importer::load_shape(
                &dir,
                importer::RACE_BUILDINGS,
                &format!("{sid}_{variation}"),
            )
            .unwrap();
            assert!(prop.aabb_custom);
            assert_eq!(
                pick::gate_local_box(sid, variation),
                Some(pick::hit_box_from_aabb(prop.aabb_min, prop.aabb_max, true))
            );
            assert_eq!(
                prop.roll_deg,
                sim::building::wall_variation_roll(variation) as f32
            );
        }
    }
}

#[test]
fn gate_single_click_uses_variant_box_even_with_empty_cached_mask() {
    use client::logic::{select, view_buildings};
    use sim::building::{BuildingClass, Footprint};
    use sim::Map;

    for sid in ["eursga", "russga", "tursga", "ukrwga"] {
        for variation in 14..=17 {
            let mut class = BuildingClass::simple(sid, 100, Footprint::from_mask(&[]));
            class.bgate = true;
            class.bwall = true;
            // Old cache has an empty base mask and no class variant.
            class.gate_variation = 0;
            let mut world =
                sim::World::new(1, Map::open(64, 64), vec![]).with_building_classes(vec![class]);
            let id = world
                .place_building_forced(0, 0, Map::tile_center(20, 20))
                .unwrap();
            world.buildings[id.index as usize].variation = variation;
            let views = view_buildings(&world);
            let b = &views[id.index as usize];
            let (wide, narrow) = if sid == "eursga" {
                (2.0, 0.7)
            } else {
                (1.1, 0.6)
            };
            let diagonal = (wide + narrow) * std::f32::consts::FRAC_1_SQRT_2;
            let (ex, ez) = match variation {
                14 => (wide, narrow),
                15 => (narrow, wide),
                _ => (diagonal, diagonal),
            };
            let gate = b.gate_pick_box.unwrap();
            let bounds = gate.world_bounds();
            assert!((bounds.max.0 - ex).abs() < 1e-5);
            assert!((bounds.max.2 - ez).abs() < 1e-5);
            assert_eq!(bounds.max.1, 2.25);
            let dir = sim::rotate::dir_from_roll(sim::building::wall_variation_roll(variation));
            let sin = dir.x.to_num::<f32>();
            let cos = dir.y.to_num::<f32>();
            let local_point = |x: f32, z: f32| (b.x + cos * x + sin * z, b.y - sin * x + cos * z);
            let ray = pick::Ray::vertical(local_point(wide - 0.05, 0.0));
            assert!(!b.contains((ray.ground.0, ray.ground.2)));
            assert_eq!(
                select::click_target(&[], &views, 0, ray),
                Some(select::ClickTarget::Building(id))
            );
            assert_eq!(
                select::click_select(
                    &[],
                    &views,
                    0,
                    ray,
                    false,
                    false,
                    false,
                    false,
                    &[],
                    &[],
                    |_, _| true
                ),
                select::ClickResult::Buildings(vec![id])
            );
            assert_eq!(
                select::click_pick_building(&views, 0, pick::Ray::vertical((b.x + ex + 0.05, b.y))),
                None
            );
            assert_eq!(
                select::click_pick_building(&views, 0, pick::Ray::vertical((b.x, b.y + ez + 0.05))),
                None
            );
            // A diagonal enclosing AABB includes points outside the oriented sides.
            if variation >= 16 {
                let corner = local_point(0.0, narrow + 0.25);
                let ray = pick::Ray::vertical(corner);
                assert!(bounds.hits(ray, (b.x, b.y)));
                assert_eq!(select::click_pick_building(&views, 0, ray), None);
                assert_eq!(select::click_target(&[], &views, 0, ray), None);
            }
            // Oblique shot through the upper part of the gate, ground point outside the box.
            let ray = pick::Ray::new((b.x, 4.0, b.y - 2.0 * ez), (b.x, b.y + 2.0 * ez));
            assert_eq!(select::click_pick_building(&views, 0, ray), Some(id));
            assert_eq!(select::click_pick_building(&views, 1, ray), None);
            world.buildings[id.index as usize].gate_open = true;
            let open_views = view_buildings(&world);
            assert_eq!(select::click_pick_building(&open_views, 0, ray), Some(id));
            world.building_classes[0].gate_variation = 15;
            assert_eq!(
                view_buildings(&world)[id.index as usize].gate_pick_box,
                pick::GatePickBox::new(sid, variation)
            );
            world.buildings[id.index as usize].variation = 0;
            assert_eq!(
                view_buildings(&world)[id.index as usize].gate_pick_box,
                pick::GatePickBox::new(sid, 15)
            );
        }
    }
}
