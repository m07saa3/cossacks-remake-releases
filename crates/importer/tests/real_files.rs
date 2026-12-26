//! Интеграционные тесты на реальных файлах Steam-копии Cossacks 3.
//! Если папки игры нет (например, GitHub CI) — тесты пропускаются с сообщением.

use std::path::PathBuf;

fn game_dir() -> Option<PathBuf> {
    match importer::find_game_dir(None) {
        Ok(p) => Some(p),
        Err(_) => {
            eprintln!("SKIP: Steam-копия Cossacks 3 не найдена — тест пропущен");
            None
        }
    }
}

/// Заголовок и размеры algcen_death1.osm — эталон разведки формата.
#[test]
fn algcen_death1_osm_header() {
    let Some(game) = game_dir() else { return };
    let path = game.join(r"data\actors\buildings\alg\algcen_death1.osm");
    let bytes = std::fs::read(&path).expect("файл разведки должен существовать");
    let m = importer::osm::parse(&bytes).expect("парсинг algcen_death1.osm");
    let h = &m.header;
    assert_eq!(h.version, 8);
    assert_eq!(h.skin_width, 256);
    assert_eq!(h.skin_height, 256);
    assert_eq!(h.frame_size, 54224);
    assert_eq!(h.num_skins, 1);
    assert_eq!(h.num_vertices, 3388);
    assert_eq!(h.num_st, 3552);
    assert_eq!(h.num_tris, 2354);
    assert_eq!(h.num_glcmds, 0);
    assert_eq!(h.num_frames, 1);
    assert_eq!(h.ofs_skins, 68);
    assert_eq!(h.ofs_st, 132);
    assert_eq!(h.ofs_tris, 28548);
    assert_eq!(h.ofs_frames, 85044);
    assert_eq!(h.ofs_end, 139268);
    assert_eq!(m.frames[0].positions.len(), 3388);
    // bbox здания в разумных единицах, не 1e30
    for p in &m.frames[0].positions {
        for c in p {
            assert!(c.abs() < 100.0, "координата {c} вне разумного bbox");
        }
    }
}

/// Пикинёр: многокадровая скелетная модель .oss, согласованные кадры.
#[test]
fn pikeman_oss_multiframe() {
    let Some(game) = game_dir() else { return };
    let path = game.join(r"data\actors\units\pikeman.oss");
    let bytes = std::fs::read(&path).expect("pikeman.oss должен существовать");
    let m = importer::oss::parse(&bytes).expect("парсинг pikeman.oss");
    assert_eq!(m.num_frames, 312);
    assert_eq!(m.fps, 30);
    assert_eq!(m.num_bones, 20);
    assert_eq!(m.bind_positions.len(), 733);
    assert_eq!(m.tris.len(), 1062);
    assert_eq!(m.uv.len(), 939);
    assert!(m.num_frames > 1, "юнит обязан быть многокадровым");
    // кадр 0 близок к бинд-позе, все кадры — в разумном bbox
    for f in [0, m.num_frames / 2, m.num_frames - 1] {
        let baked = m.bake_frame(f);
        for p in &baked {
            for c in p {
                assert!(c.abs() < 50.0, "кадр {f}: координата {c} вне bbox");
            }
        }
    }
}

/// Все .oss юнитов разбираются без остатка (раскладка подтверждена целиком).
#[test]
fn every_unit_oss_parses() {
    let Some(game) = game_dir() else { return };
    let mut files = Vec::new();
    importer::text::collect_files(&game.join(r"data\actors\units"), "oss", &mut files);
    assert!(files.len() > 100, "ожидались сотни моделей юнитов");
    for f in &files {
        let bytes = std::fs::read(f).unwrap();
        importer::oss::parse(&bytes)
            .unwrap_or_else(|e| panic!("{} не разобрался: {e}", f.display()));
    }
}

/// Полный импорт пикинёра: геометрия + текстура + циклы; кэш ускоряет повтор.
#[test]
fn load_unit_pikeman_with_cache() {
    let Some(game) = game_dir() else { return };
    let model = importer::load_unit(&game, "pikeman").expect("load_unit(pikeman)");
    assert_eq!(model.sid, "pikeman");
    assert_eq!(model.frame_count(), 312);
    assert!(
        model.vertex_count() >= 939,
        "рендер-вершин не меньше uv-точек"
    );
    assert_eq!(model.indices.len(), 1062 * 3);
    assert!(model.frames.iter().all(|f| f.len() == model.vertex_count()));
    let tex = model
        .texture_path
        .as_ref()
        .expect("текстура должна найтись");
    assert!(
        tex.to_string_lossy()
            .to_ascii_lowercase()
            .ends_with("pikeman.dds"),
        "неожиданная текстура: {}",
        tex.display()
    );
    assert!(
        tex.is_file(),
        "текстура должна существовать: {}",
        tex.display()
    );
    assert!(
        model.cycles.iter().any(|c| c.name == "walk"),
        "в циклах нет walk: {:?}",
        model.cycles
    );
    // индексы валидны
    let max = *model.indices.iter().max().unwrap() as usize;
    assert!(max < model.vertex_count());

    // повторная загрузка идёт из кэша и совпадает по содержимому
    let cache_file = importer::cache_dir().join("pikeman.model.bin");
    assert!(
        cache_file.is_file(),
        "кэш не создан: {}",
        cache_file.display()
    );
    let again = importer::load_unit(&game, "pikeman").expect("повторная загрузка");
    assert_eq!(again.frame_count(), model.frame_count());
    assert_eq!(again.indices, model.indices);
    assert_eq!(again.uvs, model.uvs);
}

/// N-C119. Нельзя подменять свойства константами для всех моделей и частей.
#[test]
fn material_properties_reach_unit_parts_and_survive_cache() {
    use importer::text::{BlendingMode, FaceCulling, FaceProperties, Rgba};

    let Some(game) = game_dir() else { return };
    // ref/refunit.mat:17–21,37,53–106. Пикинёр наследует секцию целиком
    // (units/units.mat:1–4). У battleship изменены обе стороны и отсечение
    // (:368–378). Текстура ребёнка xebeca без маски (:434–445).
    let unit = FaceProperties {
        ambient: Rgba::splat(0.25),
        diffuse: Rgba::splat(0.78125),
        emission: Rgba::splat(0.0),
        specular: Rgba::splat(0.5),
        shininess: 32,
    };
    let ship = FaceProperties {
        specular: Rgba::splat(0.0),
        ..unit
    };
    for (sid, expected, culling) in [
        ("pikeman", unit, FaceCulling::Cull),
        ("battleship", ship, FaceCulling::NoCull),
    ] {
        let fresh = importer::load_unit_uncached(&game, sid).unwrap();
        let props = fresh.material.expect(sid);
        assert_eq!(props.front, expected, "{sid}");
        assert_eq!(props.back, expected, "{sid}");
        assert_eq!(props.face_culling, culling);
        assert_eq!(props.blending, BlendingMode::Opaque);
        assert!(!props.ignore_fog && !props.no_lighting);
        assert!(fresh.team_mask);
        importer::load_unit(&game, sid).unwrap();
        // Другие тесты могут одновременно заполнять тот же файл. Строгое
        // доказательство попадания — в изолированном model_material_cache_*.
        let cached = importer::load_unit(&game, sid).expect("повторная загрузка");
        assert_eq!(fresh.material, cached.material);
        assert_eq!(fresh.texture_path, cached.texture_path);
        assert_eq!(fresh.team_mask, cached.team_mask);
    }
    // objects/units/battleship.prop:14,72–81, units.mat:434–445.
    let parts = importer::load_unit_parts(&game, "battleship").unwrap();
    let child = parts
        .iter()
        .skip(1)
        .find(|p| {
            p.model
                .texture_path
                .as_ref()
                .and_then(|path| path.file_stem())
                .is_some_and(|stem| stem.eq_ignore_ascii_case("xebeca"))
        })
        .expect("дочерний материал xebeca");
    assert!(!child.model.team_mask);
    assert_eq!(child.model.material, parts[0].model.material);
}

/// Импорт объектов окружения по видам ресурсов: сосна (лес), landstone
/// (камень), minegold/mineiron/minecoal (залежи). Вариант меша выбирается
/// хэшем координат; проверяем, что все варианты сосны дают разную геометрию,
/// а залежь — один меш с текстурой.
#[test]
fn load_env_trees_stones_deposits() {
    let Some(game) = game_dir() else { return };

    // Сосна: четыре варианта меша (материал — отдельный розыгрыш, см.
    // `env_material_is_drawn_apart_from_mesh`).
    assert_eq!(importer::env_mesh_only_variants(&game, "pine"), 4);
    let mut tri_counts = Vec::new();
    for v in 0..4 {
        let m = importer::load_env(&game, "pine", v).expect("load_env(pine)");
        assert!(!m.frames.is_empty() && !m.indices.is_empty());
        let tex = m.texture_path.as_ref().expect("у сосны есть текстура");
        assert!(
            tex.is_file(),
            "текстура сосны существует: {}",
            tex.display()
        );
        tri_counts.push(m.indices.len());
    }
    assert!(
        tri_counts
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len()
            > 1,
        "варианты сосны должны отличаться геометрией: {tri_counts:?}"
    );

    // Камень: 4 варианта, розыгрыш материала включён, но имя в списке одно
    // (`landstone.prop:31-34`), поэтому сочетаний столько же, сколько мешей.
    assert_eq!(importer::env_mesh_variants(&game, "landstone"), 4);
    let stone = importer::load_env(&game, "landstone", 2).expect("load_env(landstone)");
    assert!(stone.texture_path.as_ref().is_some_and(|t| t.is_file()));

    // Залежи: один меш, вариант по модулю всегда даёт его же.
    for sid in ["minegold", "mineiron", "minecoal"] {
        assert_eq!(
            importer::env_mesh_variants(&game, sid),
            1,
            "залежь {sid} — один меш"
        );
        let m = importer::load_env(&game, sid, 7).expect("load_env(залежь)");
        assert!(!m.frames.is_empty(), "у {sid} есть геометрия");
    }

    // Масштаб приезжает вместе с моделью (`env/pine.prop:106-115`).
    let pine = importer::load_env(&game, "pine", 0).expect("load_env(pine)");
    assert!((pine.scale.uniform() - 0.475).abs() < 1e-6);
    assert!((stone.scale.uniform() - 0.5).abs() < 1e-6);
}

/// Материал env — ВТОРОЙ, независимый розыгрыш (кирпич N-K42).
///
/// Живые файлы игры: у сосны четыре меша (`pine.prop:11-17`) и три материала
/// (`pine.prop:27-32`), связи «меш i → материал i» в данных нет — списки всех
/// четырёх слотов одинаковы (`pine.prop:29-31, 48-50, 66-68, 84-86`).
/// Материала `pine4` в игре нет вовсе (`materials/env/env.mat:242-250`:
/// pine1/pine2/pine3), поэтому прежний выбор «текстура по имени меша» терял
/// каждую четвёртую сосну в `pine1`.
#[test]
fn env_material_is_drawn_apart_from_mesh() {
    let Some(game) = game_dir() else { return };

    // 4 меша × 3 материала = 12 сочетаний.
    assert_eq!(importer::env_mesh_only_variants(&game, "pine"), 4);
    assert_eq!(importer::env_material_variants(&game, "pine"), 3);
    assert_eq!(importer::env_variants(&game, "pine"), 12);

    let stem = |p: &std::path::Path| {
        p.file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase()
    };
    let mut pairs = Vec::new();
    for v in 0..importer::env_variants(&game, "pine") {
        let m = importer::load_env(&game, "pine", v).unwrap_or_else(|e| panic!("сосна {v}: {e:#}"));
        let tex = m
            .texture_path
            .as_ref()
            .unwrap_or_else(|| panic!("сосна {v}: нет текстуры"));
        assert!(tex.is_file(), "сосна {v}: {} не файл", tex.display());
        pairs.push((stem(&m.mesh_path), stem(tex)));
    }
    let meshes: std::collections::BTreeSet<_> = pairs.iter().map(|(m, _)| m.clone()).collect();
    let texes: std::collections::BTreeSet<_> = pairs.iter().map(|(_, t)| t.clone()).collect();
    assert_eq!(
        meshes,
        ["pine1", "pine2", "pine3", "pine4"]
            .map(str::to_string)
            .into_iter()
            .collect()
    );
    assert_eq!(
        texes,
        ["pine1", "pine2", "pine3"]
            .map(str::to_string)
            .into_iter()
            .collect()
    );
    let uniq: std::collections::BTreeSet<_> = pairs.iter().cloned().collect();
    assert_eq!(uniq.len(), 12, "каждое сочетание меша и материала своё");
    // Ни одна сосна не осталась без материала из-за отсутствующего pine4.dds:
    // у четвёртого меша те же три текстуры, что у первых трёх.
    let fourth: std::collections::BTreeSet<_> = pairs
        .iter()
        .filter(|(m, _)| m == "pine4")
        .map(|(_, t)| t.clone())
        .collect();
    assert_eq!(fourth, texes);

    // Берёза — 6 мешей и те же три материала (`burch.prop:11-19, 29-34`).
    assert_eq!(importer::env_variants(&game, "burch"), 18);

    // Пень: три записи в списке, но имя одно (`pinestump.prop:27-31`) —
    // сочетаний ровно четыре, по числу мешей, и текстура у всех общая
    // (`env.mat:438`).
    assert_eq!(importer::env_material_variants(&game, "pinestump"), 1);
    assert_eq!(importer::env_variants(&game, "pinestump"), 4);
    for v in 0..4 {
        let m = importer::load_env(&game, "pinestump", v).expect("пень");
        assert_eq!(
            m.texture_path.as_deref().map(stem).as_deref(),
            Some("pinestump")
        );
    }

    // Поле: `RandomMaterialName = False` (`field.prop:48`) — розыгрыша нет,
    // семь имён в списке не в счёт, материал всегда базовый.
    assert_eq!(importer::env_material_variants(&game, "field"), 1);
    assert_eq!(importer::env_variants(&game, "field"), 3);
    for v in 0..3 {
        let m = importer::load_env(&game, "field", v).expect("клетка поля");
        assert_eq!(
            m.texture_path.as_deref().map(stem).as_deref(),
            Some("field")
        );
    }

    // Одномешевые дубли (`pine4.prop:26-31`) носят тот же список: объект
    // «сосна №4» в оригинале красится pine1..pine3, а не своим именем.
    assert_eq!(importer::env_material_variants(&game, "pine4"), 3);
}

/// Выбор LOD: баварская академия должна взять настоящий меш `bavaca.osm`
/// (15617 треуг.), а не заглушку `bavacab.osm` (76 треуг.). Спека §4.2, §8.5.
#[test]
fn bavaca_picks_real_mesh_not_stub() {
    let Some(game) = game_dir() else { return };
    let model = importer::load_building(&game, "bavaca").expect("load_building(bavaca)");
    let mesh = model.mesh_path.to_string_lossy().to_ascii_lowercase();
    assert!(mesh.ends_with("bavaca.osm"), "взят не тот меш: {mesh}");
    assert!(!mesh.ends_with("bavacab.osm"), "взята заглушка LOD0");
    // Настоящий меш подробнее заглушки минимум в 28.9 раза (спека §4.2).
    let tris = importer::actor::mesh_tri_count(&model.mesh_path).unwrap();
    assert!(tris > 868, "меш подозрительно грубый: {tris} треуг.");
}

/// Ворота: LOD0 — коллизия `DistanceMax=0`, берём меш `eurswa_gate.osm`.
#[test]
fn eurswa_gate_picks_real_mesh() {
    let Some(game) = game_dir() else { return };
    let model = importer::load_building(&game, "eurswa_gate").expect("load_building(eurswa_gate)");
    let mesh = model.mesh_path.to_string_lossy().to_ascii_lowercase();
    assert!(mesh.ends_with("eurswa_gate.osm"), "взят не тот меш: {mesh}");
    assert!(!mesh.contains("collision"), "взята коллизионная заглушка");
}

/// Алжирская академия: своего `LODActorName` у неё нет, тянется по refurl из
/// `turaca.prop` — импорт не должен падать. Спека §4.4, §6 п.6.
#[test]
fn algaca_resolves_via_refurl() {
    let Some(game) = game_dir() else { return };
    let model = importer::load_building(&game, "algaca").expect("algaca тянется по refurl");
    let mesh = model.mesh_path.to_string_lossy().to_ascii_lowercase();
    assert!(mesh.ends_with("turaca.osm"), "неожиданный меш: {mesh}");
}

/// Конница: рейтар = всадник + конь, обе части в одной модельной системе,
/// равное число кадров, материал коня `horseblack`. Спека §9 п.2, п.3.
#[test]
fn reiter_loads_two_parts() {
    let Some(game) = game_dir() else { return };
    let parts = importer::load_unit_parts(&game, "reiter").expect("load_unit_parts(reiter)");
    assert_eq!(parts.len(), 2, "всадник + конь");
    assert!(
        parts.iter().all(|p| p.variant.is_none()),
        "у коня вариантов меша нет"
    );
    let horse = &parts[1].model;
    assert!(
        horse
            .mesh_path
            .to_string_lossy()
            .to_ascii_lowercase()
            .replace('\\', "/")
            .ends_with("attach/reiter_horse.oss"),
        "меш коня: {}",
        horse.mesh_path.display()
    );
    let tex = horse.texture_path.as_ref().expect("текстура коня");
    assert!(
        tex.to_string_lossy()
            .to_ascii_lowercase()
            .ends_with("horseblack.dds"),
        "материал коня не horseblack: {}",
        tex.display()
    );
    // Кадров у обеих частей поровну (общий .aaf) — иначе всадник «плывёт».
    assert_eq!(
        parts[0].model.frame_count(),
        parts[1].model.frame_count(),
        "число кадров всадника и коня расходится"
    );
}

/// Крестьянин: тело + СЕМЬ инструментов отдельными частями, каждая со своим
/// номером варианта (`peaaus.prop:29-38`). Молоток — вариант 3
/// (`gc_actor_peasant_hammer`), и кадров у него столько же, сколько у тела:
/// инструмент анимируется тем же индексом кадра
/// (`docs/spec/construction-visual.md` §4.4).
#[test]
fn peasant_loads_body_and_seven_tools() {
    let Some(game) = game_dir() else { return };
    let parts = importer::load_unit_parts(&game, "peaaus").expect("load_unit_parts(peaaus)");
    assert_eq!(parts.len(), 8, "тело + 7 инструментов");
    assert_eq!(parts[0].variant, None, "тело — не вариант");
    let tools: Vec<(Option<u32>, &str)> = parts[1..]
        .iter()
        .map(|p| (p.variant, p.model.sid.as_str()))
        .collect();
    assert_eq!(
        tools,
        vec![
            (Some(0), "peaaus_axe"),
            (Some(1), "peaaus_bag"),
            (Some(2), "peaaus_cart"),
            (Some(3), "peaaus_hammer"),
            (Some(4), "peaaus_hoe"),
            (Some(5), "peaaus_lumber"),
            (Some(6), "peaaus_pick"),
        ]
    );
    let hammer = &parts[4].model;
    assert!(
        hammer
            .mesh_path
            .to_string_lossy()
            .to_ascii_lowercase()
            .replace('\\', "/")
            .ends_with("attach/peaaus_hammer.oss"),
        "меш молотка: {}",
        hammer.mesh_path.display()
    );
    assert_eq!(
        hammer.frame_count(),
        parts[0].model.frame_count(),
        "инструмент обязан идти кадр в кадр с хозяином"
    );
    assert!(
        !hammer.team_mask,
        "материал peaaustools — tfDefault, инструмент не красится в цвет игрока"
    );
    // Цикл `construct` объявлен в общем `peaaus.aaf` — им и машут.
    let construct = parts[0]
        .model
        .cycles
        .iter()
        .find(|c| c.name.eq_ignore_ascii_case("construct"))
        .expect("цикл construct в peaaus.aaf");
    assert_eq!((construct.start, construct.end), (186, 198));
}

/// Миномёт: лафет + 4 колеса (два меша на два колеса). Спека §9 п.1.
#[test]
fn mortar_loads_body_and_four_wheels() {
    let Some(game) = game_dir() else { return };
    let parts = importer::load_unit_parts(&game, "mortar").expect("load_unit_parts(mortar)");
    assert_eq!(parts.len(), 5, "лафет + 4 колеса");
    // Колёса берут свой меш из общего актёра `mortar`, не корпус.
    let wheel = &parts[1].model;
    assert!(
        wheel
            .mesh_path
            .to_string_lossy()
            .to_ascii_lowercase()
            .contains("wheel"),
        "часть 1 не колесо: {}",
        wheel.mesh_path.display()
    );
}

/// Пехотинец не композит — `load_unit_parts` даёт ровно одну часть.
#[test]
fn pikeman_is_single_part() {
    let Some(game) = game_dir() else { return };
    let parts = importer::load_unit_parts(&game, "pikeman").expect("load_unit_parts(pikeman)");
    assert_eq!(parts.len(), 1);
}

/// **Планка data, допуск ноль** (`docs/spec/model-scale.md` §4.1-4.3, §7):
/// `scaleproperty.DefaultScale` реперных объектов читается из `.prop` игры
/// точь-в-точь — с наследованием по `refurl` (у 218 из 225 юнитов своей секции
/// нет) и обеими формами записи. Числа сверены с файлами построчно, поэтому
/// сравнение точное, а не «в пределах эпсилон».
#[test]
fn default_scale_matches_prop_files() {
    let Some(game) = game_dir() else { return };
    let unit = |sid: &str| importer::default_scale(&game, importer::RACE_UNITS, sid);
    let bld = |sid: &str| importer::default_scale(&game, importer::RACE_BUILDINGS, sid);

    // Пехота/артиллерия/корабли: секции нет — 0.5 из ref/refunit.prop:237-239.
    for sid in ["pikeman", "musketeer", "peaaus", "cannon", "frigate"] {
        assert_eq!(unit(sid).xyz, [0.5_f32; 3], "{sid}");
        assert!(!unit(sid).random, "{sid}: RandomScale = False");
    }
    // Конница — по ФАЙЛОВОМУ refurl на ref/refunithorse.prop:4-6.
    assert_eq!(unit("cuirassier").xyz, [0.5375_f32; 3]);
    assert_eq!(unit("hussar").xyz, [0.5375_f32; 3]);
    // Единственное переопределение у наземных юнитов (mortar.prop:62-66)
    // — вместе с колёсами (mortar_wheel_left.prop:45-49).
    assert_eq!(unit("mortar").xyz, [0.38_f32; 3]);
    assert_eq!(unit("mortar_wheel_left").xyz, [0.38_f32; 3]);
    // Паром — единственный анизотропный юнит (ferry.prop:113-115), причём его
    // scaleproperty ссылается на refbuilding.prop при файловой базе refunit.
    assert_eq!(unit("ferry").xyz, [0.63_f32, 0.575, 0.69]);

    // Здания: значение в каждом файле своё.
    // aushou.prop:109-111, denhou.prop:110, eurmil.prop:107, auscen.prop:113.
    assert_eq!(bld("aushou").xyz, [0.5044_f32; 3]);
    assert_eq!(bld("denhou").xyz, [0.442_f32; 3]);
    assert_eq!(bld("eurmil").xyz, [0.43_f32; 3]);
    assert_eq!(bld("auscen").xyz, [0.359_f32; 3]);
    // Стены и ворота всех наций — ровно 0.33333 (eurswa_01.prop:48).
    for sid in ["eurswa_01", "eurswa_gate", "eurswa_tower"] {
        assert_eq!(bld(sid).xyz, [0.33333_f32; 3], "{sid}");
    }
    // Алжирская ветка тянет масштаб по файловому refurl на турецкую
    // (algbar.prop:1 → turbar.prop:113 = 0.435), а не шаблонные 0.375.
    assert_eq!(bld("algbar").xyz, [0.435_f32; 3]);
    // Привязка здания (леса стройки) своей секции не имеет — 0.5 шаблона
    // ref/refbuildingattach.prop:131-133, а не 0.375 самих зданий.
    assert_eq!(bld("ausbara").xyz, [0.5_f32; 3]);

    // Окружение: структурная форма записи + RandomScale с вилкой
    // (pine1.prop:107-115). Сосна берётся по общему объекту `pine`.
    let pine = importer::default_scale(&game, importer::RACE_ENV, "pine");
    assert_eq!(pine.xyz, [0.475_f32; 3]);
    assert!(pine.random);
    assert_eq!((pine.min_factor, pine.max_factor), (0.95_f32, 1.15_f32));
    // Флажок точки сбора: 0.0525 (rallypoint.prop:19-21) — не «доля от 0.5».
    assert_eq!(
        importer::default_scale(&game, importer::RACE_MISC, "rallypoint").xyz,
        [0.0525_f32; 3]
    );
    // Стрелка приказа своей секции не имеет — 0.5 шаблона refmisc.prop:211-213.
    assert_eq!(
        importer::default_scale(&game, importer::RACE_MISC, "movearrow").xyz,
        [0.5_f32; 3]
    );
}

/// Контрольные габариты «меш × DefaultScale = мир» (`model-scale.md` §4.5,
/// §7 п.1-2): сегмент стены обязан встать РОВНО в тайл (шаг раскладки стены —
/// 1 тайл), дом Австрии — 2.807×2.804×2.296 тайла.
#[test]
fn world_size_of_wall_and_house() {
    let Some(game) = game_dir() else { return };
    // Габарит кадра 0 в модельных осях (x, y, z=вверх), умноженный на масштаб.
    let span = |m: &importer::UnitModel| {
        let f = &m.frames[0];
        let mut lo = [f32::MAX; 3];
        let mut hi = [f32::MIN; 3];
        for p in f {
            for c in 0..3 {
                lo[c] = lo[c].min(p[c]);
                hi[c] = hi[c].max(p[c]);
            }
        }
        [
            (hi[0] - lo[0]) * m.scale.xyz[0],
            (hi[1] - lo[1]) * m.scale.xyz[1],
            (hi[2] - lo[2]) * m.scale.xyz[2],
        ]
    };

    let wall = importer::load_building(&game, "eurswa_01").expect("eurswa_01");
    assert!(
        wall.mesh_path
            .to_string_lossy()
            .to_ascii_lowercase()
            .ends_with("eurswa_v1.osm"),
        "меш стены: {}",
        wall.mesh_path.display()
    );
    let w = span(&wall);
    assert!(
        (w[0] - 1.002).abs() < 0.02,
        "сегмент стены должен быть шириной в тайл, а не {:.3}",
        w[0]
    );
    assert!((w[2] - 1.671).abs() < 0.02, "высота стены {:.3}", w[2]);

    let house = importer::load_building(&game, "aushou").expect("aushou");
    let h = span(&house);
    for (got, want) in h.iter().zip([2.807_f32, 2.804, 2.296]) {
        assert!(
            (got - want).abs() < want * 0.01,
            "габарит aushou {h:?} против {:?}",
            [2.807, 2.804, 2.296]
        );
    }
}

/// Дети композита пекутся масштабом РОДИТЕЛЯ (`model-scale.md` §3.5): конь по
/// своему `.prop` живёт на 0.5, всадник — на 0.5375.
#[test]
fn child_parts_inherit_parent_scale() {
    let Some(game) = game_dir() else { return };
    // Собственный масштаб коня в файле — 0.5 (refunitattach.prop:133-135).
    assert_eq!(
        importer::default_scale(&game, importer::RACE_UNITS, "cuirassier_horse").xyz,
        [0.5_f32; 3]
    );
    let parts = importer::load_unit_parts(&game, "cuirassier").expect("cuirassier");
    assert_eq!(parts.len(), 2, "всадник + конь");
    assert_eq!(parts[0].model.scale.xyz, [0.5375_f32; 3]);
    assert_eq!(
        parts[1].model.scale.xyz, parts[0].model.scale.xyz,
        "конь печётся масштабом всадника"
    );
    // Конница ровно в 1.075 раза крупнее пехоты (§7 п.3).
    let foot = importer::default_scale(&game, importer::RACE_UNITS, "pikeman").uniform();
    assert!((parts[0].model.scale.uniform() / foot - 1.075).abs() < 1e-6);
}

/// Вариант окружения по имени: `burch2.mesh` даёт `burch2.osm`, а не первый
/// `burch1.osm` (спека §4.4: 187 env-объектов брали чужой вариант). Спека §8.6.
#[test]
fn env_variant_picks_own_mesh() {
    let Some(game) = game_dir() else { return };
    let actor = game.join(r"data\actors\env\burch.actor");
    let flat = importer::actor::flatten(&std::fs::read_to_string(&actor).unwrap());
    let mesh = importer::actor::select_mesh(&game, &flat, Some("burch2.mesh")).unwrap();
    let mesh = mesh.to_string_lossy().to_ascii_lowercase();
    assert!(mesh.ends_with("burch2.osm"), "взят чужой вариант: {mesh}");
}

/// Квантование дефекта: у ВСЕХ актёров с двумя+ LOD внутри варианта выбор
/// берёт самый подробный меш (не заглушку `*b.osm`/коллайдер). Это 104 актёра
/// оригинала (91 здание DLC + 8 ворот + мосты + паром); спека §4.2, §8.5.
/// Печатает счётчик — сколько многоуровневых вариантов починено.
#[test]
fn all_multilod_variants_pick_detailed_mesh() {
    let Some(game) = game_dir() else { return };
    let mut actors = Vec::new();
    importer::text::collect_files(&game.join("data").join("actors"), "actor", &mut actors);
    let mut multilod = 0usize;
    let mut wrong = 0usize;
    for path in &actors {
        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };
        let flat = importer::actor::flatten(&text);
        for item in importer::actor::actor_items(&flat) {
            if item.lods.len() < 2 {
                continue;
            }
            // Число треугольников каждого LOD; вариант без читаемого меша пропускаем.
            let tris: Vec<i64> = item
                .lods
                .iter()
                .map(|l| {
                    importer::actor::mesh_tri_count(&importer::text::resolve_game_path(
                        &game,
                        &l.mesh_rel,
                    ))
                    .unwrap_or(-1)
                })
                .collect();
            if tris.iter().all(|&t| t < 0) {
                continue;
            }
            multilod += 1;
            let chosen = importer::actor::best_lod(&game, &item).unwrap();
            let chosen_tris = importer::actor::mesh_tri_count(&importer::text::resolve_game_path(
                &game,
                &chosen.mesh_rel,
            ))
            .unwrap_or(-1);
            let max_tris = *tris.iter().max().unwrap();
            if chosen_tris != max_tris {
                wrong += 1;
                eprintln!(
                    "{}: вариант {} взял {} треуг. вместо {}",
                    path.display(),
                    item.name,
                    chosen_tris,
                    max_tris
                );
            }
        }
    }
    eprintln!("многоуровневых вариантов проверено: {multilod}, промахов: {wrong}");
    assert!(
        multilod >= 100,
        "ожидалось ~104 многоуровневых актёра, нашли {multilod}"
    );
    assert_eq!(wrong, 0, "часть вариантов всё ещё берёт заглушку");
}

/// Маска покраски в цвет игрока приходит из `textureformat` материала
/// (`docs/spec/player-color.md` §5.4, планка data): у юнитов и зданий она
/// поднята умолчанием шаблона (`refunit.mat:37`, `refbuilding.mat:36`), а у
/// лесов, обломков, сетей, инструмента крестьянина и отладочного бокса
/// опущена вручную (`tfDefault`). `bui` и `balloon` — наоборот: их шаблон
/// `refbase.mat` даёт `tfDefault`, а материал поднимает `tfRGBA` руками.
#[test]
fn material_team_mask_matches_texture_format() {
    let Some(game) = game_dir() else { return };
    let mask = |name: &str| {
        importer::text::find_material(&game, name)
            .unwrap_or_else(|| panic!("материал {name} не найден"))
            .team_mask
    };
    // Красятся (tfRGBA — явно или по шаблону).
    for name in [
        "pikeman",
        "musketeeraus",
        "hussar",
        "peaaus",
        "frigate",
        "aushou",
        "auscen",
        "ausbar",
        "eurswa",
        "bui",
        "balloon",
    ] {
        assert!(mask(name), "{name}: ожидался tfRGBA (маска масти есть)");
    }
    // Не красятся (tfDefault): 4 материала юнитов + леса/обломки/сети зданий.
    for name in [
        "unitbox",
        "peaaustools",
        "xebeca",
        "frigate_noalpha",
        "scaffold",
        "scaffoldw",
        "debris",
        "debrisw",
        "fishnet",
        "fishnetw",
        "misblg",
        "mistent",
    ] {
        assert!(!mask(name), "{name}: ожидался tfDefault (масти нет)");
    }
    // Ровно 24 материала игры помечены tfDefault вручную (§8).
    let mut mats = Vec::new();
    importer::text::collect_files(&game.join("data").join("materials"), "mat", &mut mats);
    let mut tf_default = 0usize;
    for p in &mats {
        let Ok(text) = std::fs::read_to_string(p) else {
            continue;
        };
        tf_default += text
            .lines()
            .map(str::trim)
            .filter(|l| !l.starts_with("//"))
            .filter(|l| {
                l.to_ascii_lowercase()
                    .starts_with("material.texture.textureformat")
                    && l.to_ascii_lowercase().ends_with("tfdefault")
            })
            .count();
    }
    assert_eq!(tf_default, 24, "20 материалов зданий + 4 юнитов");
}

/// Маска доезжает до СОСТАВНОЙ модели по частям: у крестьянина Австрии
/// туловище красится (`peaaus`, tfRGBA), а его инструмент — нет
/// (`peaaustools`, `units.mat:20`, `player-color.md` §5.4). Так же у оригинала:
/// перекраска рекурсивна, но `a` каждая часть решает по СВОЕМУ материалу
/// (`misc.script:5072-5081`).
#[test]
fn peasant_tools_are_not_painted_while_body_is() {
    let Some(game) = game_dir() else { return };
    let parts = importer::load_unit_parts(&game, "peaaus").expect("load_unit_parts(peaaus)");
    assert!(parts[0].model.team_mask, "туловище крестьянина красится");
    let tools = parts
        .iter()
        .find(|p| {
            p.model
                .texture_path
                .as_ref()
                .is_some_and(|t| t.to_string_lossy().to_ascii_lowercase().contains("tools"))
        })
        .expect("часть-инструмент");
    assert!(!tools.model.team_mask, "инструмент крестьянина не красится");
    // units.mat:12–21. Изменяется формат текстуры, освещение наследуется.
    assert!(parts[0].model.material.is_some());
    assert_eq!(parts[0].model.material, tools.model.material);
}

// ---- анимации: массовый импорт .aaf (N-K16a) --------------------------------

/// Весь каталог библиотек циклов переваривается без единого отказа:
/// `data/animations/aaf/**/*.aaf`. На Steam-копии 2026-08 это 246 файлов —
/// 194 в корне (машинный реестр `port-inventory` видит только их) плюс 52 в
/// `aaf/pfx`, суммарно 1434 цикла. Числа сверены со спекой
/// `docs/spec/acl-lod.md` §5.1 (там 194 файла и 1382 клипа — счёт БЕЗ
/// подпапки `pfx`, см. `docs/design/nk16-anim-import.md`).
#[test]
fn every_aaf_parses() {
    let Some(game) = game_dir() else { return };
    let libs = importer::load_all_anim_cycles(&game);
    for (path, why) in &libs.failed {
        eprintln!("ОТКАЗ {}: {why}", path.display());
    }
    assert!(libs.failed.is_empty(), "часть .aaf не разобралась");
    assert_eq!(libs.libs.len(), 246, "неожиданное число библиотек циклов");
    let clips: usize = libs.libs.values().map(Vec::len).sum();
    assert_eq!(clips, 1434, "неожиданное число циклов во всём каталоге");

    let root = game.join("data").join("animations").join("aaf");
    let top = std::fs::read_dir(&root)
        .unwrap()
        .flatten()
        .filter(|e| {
            e.path()
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("aaf"))
        })
        .count();
    assert_eq!(top, 194, "в корне aaf/ ожидались 194 файла (спека §5.1)");
}

/// Числовые инварианты формата по всему корпусу (`FORMAT.md`, §3.9 спеки):
/// тип клипа всегда `morph`, диапазон не перевёрнут, нумерация кадров
/// начинается с 1 (кадр 0 — бинд-поза, ни один клип его не берёт),
/// имена внутри файла уникальны, а вот ДИАПАЗОНЫ повторяются — это алиасы.
#[test]
fn aaf_numeric_invariants() {
    let Some(game) = game_dir() else { return };
    let libs = importer::load_all_anim_cycles(&game);
    let mut aliases = 0usize;
    let mut min_start = u32::MAX;
    let mut max_end = 0u32;
    for (name, cycles) in &libs.libs {
        assert!(!cycles.is_empty(), "{name}.aaf без единого цикла");
        let mut seen = std::collections::BTreeSet::new();
        let mut ranges = std::collections::BTreeSet::new();
        for c in cycles {
            assert_eq!(
                c.kind, "morph",
                "{name}.aaf: цикл {} типа {}",
                c.name, c.kind
            );
            assert!(c.start <= c.end, "{name}.aaf: {} перевёрнут", c.name);
            assert!(c.start >= 1, "{name}.aaf: {} стартует с кадра 0", c.name);
            assert!(
                seen.insert(c.name.to_ascii_lowercase()),
                "{name}.aaf: имя {} встречается дважды",
                c.name
            );
            if !ranges.insert((c.start, c.end)) {
                aliases += 1;
            }
            min_start = min_start.min(c.start);
            max_end = max_end.max(c.end);
        }
    }
    assert_eq!(min_start, 1, "минимальный первый кадр по всему корпусу");
    assert_eq!(max_end, 754, "максимальный последний кадр по всему корпусу");
    assert!(aliases > 0, "алиасы диапазонов должны существовать (§3.9)");
}

/// Закомментированные клипы не становятся циклами: у шести гренадёров
/// объявлено 30 циклов, строка `//"attack2",630,679` выключена автором.
///
/// Уточнение спеки (`acl-lod.md` §3.9 говорит «оставлены только половинки»):
/// живой `attack2` в файле ЕСТЬ — но это заглушка 153…154, два кадра из
/// начала `idle`. То есть выключен не сам клип, а его настоящий диапазон;
/// бросок гранаты играется половинками `attack2before`/`attack2after`
/// (`grenadier.aaf:23,31-33`).
#[test]
fn grenadier_aaf_drops_commented_clip() {
    let Some(game) = game_dir() else { return };
    let libs = importer::load_all_anim_cycles(&game);
    for nation in ["", "bav", "den", "hun", "pru", "sax"] {
        let name = format!("grenadier{nation}");
        let cycles = libs.libs.get(&name).unwrap_or_else(|| panic!("{name}.aaf"));
        assert_eq!(cycles.len(), 30, "{name}.aaf: число циклов");
        assert!(
            cycles.iter().all(|c| (c.start, c.end) != (630, 679)),
            "{name}.aaf: закомментированный цельный attack2 просочился в циклы"
        );
        let stub = cycles.iter().find(|c| c.name == "attack2").unwrap();
        let idle = cycles.iter().find(|c| c.name == "idle").unwrap();
        assert_eq!((stub.start, stub.end), (153, 154), "{name}.aaf: attack2");
        assert_eq!(stub.start, idle.start, "{name}.aaf: заглушка взята из idle");
        let before = cycles.iter().find(|c| c.name == "attack2before").unwrap();
        let after = cycles.iter().find(|c| c.name == "attack2after").unwrap();
        assert_eq!((before.start, before.end), (630, 663));
        assert_eq!((after.start, after.end), (664, 679));
    }
}

/// N-R3-e: опечатка оригинала на живом файле. `swordsmansco.aaf:5` объявляет
/// `"walk_",143,166` — такого имени резолвер не знает, а настоящий `walk`
/// лежит строкой 10 (`1,24`). Обе строки доезжают до продукта как есть:
/// импортёр данные не чинит, а поиск по ТОЧНОМУ имени берёт правильный цикл,
/// так что шотландский мечник ходит, а не подменяет ход фолбэком.
#[test]
fn swordsmansco_keeps_walk_typo_and_real_walk() {
    let Some(game) = game_dir() else { return };
    let libs = importer::load_all_anim_cycles(&game);
    let cycles = libs.libs.get("swordsmansco").expect("swordsmansco.aaf");
    assert_eq!(cycles.len(), 10, "заголовок swordsmansco.aaf:2 обещает 10");
    let typo = cycles
        .iter()
        .find(|c| c.name == "walk_")
        .expect("walk_ (:5) — опечатка оригинала на месте");
    assert_eq!((typo.start, typo.end), (143, 166));
    let walk = cycles
        .iter()
        .find(|c| c.name == "walk")
        .expect("walk (:10) не затенён опечаткой");
    assert_eq!((walk.start, walk.end), (1, 24));
}

/// Ни одна библиотека не «висит»: каждый `.aaf` каталога назван хотя бы одним
/// актёром (`Animations.LoadFromFile`), и наоборот — каждая ссылка актёра
/// разрешается в существующий файл. Пустая ссылка (`= `) — «анимации нет».
#[test]
fn every_aaf_is_referenced_by_some_actor() {
    let Some(game) = game_dir() else { return };
    let libs = importer::load_all_anim_cycles(&game);
    let mut actors = Vec::new();
    importer::text::collect_files(&game.join("data").join("actors"), "actor", &mut actors);
    let mut referenced = std::collections::BTreeSet::new();
    let mut empty_refs = 0usize;
    for path in &actors {
        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };
        let flat = importer::actor::flatten(&text);
        let Some(rel) = importer::actor::get(&flat, "Animations.LoadFromFile") else {
            continue;
        };
        if rel.trim().is_empty() {
            empty_refs += 1;
            continue;
        }
        let file = importer::text::resolve_game_path(&game, rel);
        assert!(
            file.is_file(),
            "{}: ссылка на несуществующий {}",
            path.display(),
            file.display()
        );
        referenced.insert(
            file.file_stem()
                .unwrap()
                .to_string_lossy()
                .to_ascii_lowercase(),
        );
    }
    let orphans: Vec<&String> = libs
        .libs
        .keys()
        .filter(|k| !referenced.contains(*k))
        .collect();
    assert!(orphans.is_empty(), "библиотеки без актёра: {orphans:?}");
    eprintln!(
        "библиотек, названных актёрами: {}, пустых ссылок: {empty_refs}",
        referenced.len()
    );
}

/// Клип не выходит за кадры своего источника: для каждого актёра со ссылкой на
/// `.aaf` последний кадр самого длинного цикла меньше числа кадров. Это и
/// проверка нумерации (кадры с нуля, клипы стартуют с 1: кадр 0 — бинд-поза),
/// и защита от «взяли не тот меш»: у заглушки `*b.osm` кадр один.
///
/// Источников кадров ДВА, и это находка N-K16a, которой нет ни в `FORMAT.md`,
/// ни в спеке: обычный актёр анимирован кадрами меша, а 19 актёров кораблей,
/// парома, рыбацкой лодки и буя порта — списком жёстких трансформаций
/// `TransformationFrameList.LoadFromFile = <...>.tlf` (`Reference =
/// aarTransform`). У их корпусов в `.osm` РОВНО ОДИН кадр, а `.aaf` адресует
/// 1…280 — это кадры `.tlf` (281 кадр качки, все 10 файлов побайтово равны).
#[test]
fn aaf_ranges_fit_mesh_frames() {
    let Some(game) = game_dir() else { return };
    let mut actors = Vec::new();
    importer::text::collect_files(&game.join("data").join("actors"), "actor", &mut actors);
    let mut checked = 0usize;
    let mut by_tlf = 0usize;
    let mut bad = Vec::new();
    for path in &actors {
        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };
        let flat = importer::actor::flatten(&text);
        let Some(rel) = importer::actor::get(&flat, "Animations.LoadFromFile") else {
            continue;
        };
        if rel.trim().is_empty() {
            continue;
        }
        let aaf = importer::text::resolve_game_path(&game, rel);
        let Ok(raw) = std::fs::read_to_string(&aaf) else {
            continue;
        };
        let cycles = importer::text::parse_aaf(&raw)
            .unwrap_or_else(|e| panic!("{} не разобран: {e:#}", aaf.display()));
        // Источник кадров: список трансформаций, если он у актёра есть.
        let tlf = importer::actor::get(&flat, "TransformationFrameList.LoadFromFile")
            .filter(|r| !r.trim().is_empty())
            .map(|r| importer::text::resolve_game_path(&game, r));
        let (source, frames) = match &tlf {
            Some(p) => {
                by_tlf += 1;
                (p.clone(), importer::actor::tlf_frame_count(p))
            }
            None => {
                let Some(mesh) = importer::actor::select_mesh(&game, &flat, None) else {
                    continue;
                };
                let n = importer::actor::mesh_frame_count(&mesh);
                (mesh, n)
            }
        };
        let Some(frames) = frames else { continue };
        checked += 1;
        let last = cycles.iter().map(|c| c.end).max().unwrap_or(0);
        if last >= frames {
            bad.push(format!(
                "{}: клип до кадра {last}, а в {} кадров {frames}",
                path.display(),
                source.display()
            ));
        }
    }
    for b in &bad {
        eprintln!("ВЫХОД ЗА КАДРЫ {b}");
    }
    eprintln!("актёров проверено: {checked}, из них по .tlf: {by_tlf}");
    assert!(
        checked > 200,
        "ожидались сотни актёров с .aaf, а не {checked}"
    );
    assert_eq!(
        by_tlf, 19,
        "актёров с кадрами из .tlf (корабли, паром, буй)"
    );
    assert!(
        bad.is_empty(),
        "клипы вылезают за кадры источника: {}",
        bad.len()
    );
}

/// bui.actor:5–7, bui.tlf:1–562. Проверяем все пары, в том числе нулевую
/// и обе границы диапазона idle 1…280 (bui.aaf:3).
#[test]
fn buoy_tlf_preserves_all_transform_pairs() {
    let Some(game) = game_dir() else { return };
    let frames = importer::load_transforms(&game, "misc", "bui").unwrap();
    let source = std::fs::read_to_string(game.join("data/actors/misc/bui.tlf")).unwrap();
    let rows: Vec<_> = source.lines().filter(|s| !s.trim().is_empty()).collect();
    assert_eq!(frames.len(), 281);
    assert_eq!(rows.len(), 2 * frames.len());
    for (frame, pair) in frames.iter().zip(rows.chunks_exact(2)) {
        let values = |s: &str| {
            s.split_whitespace()
                .map(|v| v.parse::<f32>().unwrap())
                .collect::<Vec<_>>()
        };
        assert_eq!(frame.translation, [0.0; 3]);
        assert_eq!(values(pair[0]), frame.translation);
        assert_eq!(values(pair[1]), frame.rotation);
    }
}

/// Все `.tlf` игры — один и тот же список из 281 кадра качки: 10 файлов,
/// одинаковый размер и одинаковое число кадров, и последний кадр клипов
/// кораблей (280) — ровно последний кадр списка. Числовая опора находки
/// N-K16a о втором источнике кадров.
#[test]
fn tlf_frame_lists_are_one_and_the_same() {
    let Some(game) = game_dir() else { return };
    let mut files = Vec::new();
    importer::text::collect_files(&game.join("data").join("actors"), "tlf", &mut files);
    assert_eq!(files.len(), 10, "ожидались 10 списков трансформаций");
    let first = std::fs::read(&files[0]).unwrap();
    for f in &files {
        assert_eq!(
            importer::actor::tlf_frame_count(f),
            Some(281),
            "{}: не 281 кадр",
            f.display()
        );
        assert_eq!(
            std::fs::read(f).unwrap(),
            first,
            "{}: содержимое разошлось с {}",
            f.display(),
            files[0].display()
        );
    }
}

// ---- привязка состояний к клипам: .acl (N-K16b) ------------------------------

/// Весь корпус контроллеров переваривается: 30 файлов `.acl` (28 в
/// `animations/acl/`, 2 в `animations/ref/`) и библиотека имён `acl.lib` из
/// 125 записей при 124 уникальных именах (`pikeman` объявлен дважды, обе
/// записи ведут в `infantry.acl`; спека `docs/spec/acl-lod.md` §3.1, §5.1).
///
/// Собственных записей-переходов — 524 (521 в `acl/` плюс три шаблона
/// `refunit.acl`, из которых один безымянный `default`): ровно «523 + 1»
/// спеки §5.1. `refspeed.acl` в счёт не идёт — там не переходы, а 32 пресета
/// скорости, и как «записи» они вырождаются (у всех пустой ключ).
#[test]
fn acl_corpus_parses() {
    let Some(game) = game_dir() else { return };
    let db = importer::acl::load(&game);
    for (path, why) in &db.failed {
        eprintln!("ОТКАЗ {}: {why}", path.display());
    }
    assert!(db.failed.is_empty(), "часть .acl не прочиталась");
    assert_eq!(db.files.len(), 30, "файлов .acl");
    assert_eq!(db.lib_entries.len(), 125, "записей acl.lib");
    assert_eq!(db.lib_file.len(), 124, "уникальных имён acl.lib");
    let pikeman: Vec<&(String, String)> = db
        .lib_entries
        .iter()
        .filter(|(n, _)| n == "pikeman")
        .collect();
    assert_eq!(pikeman.len(), 2, "Name = pikeman объявлен дважды");
    assert!(
        pikeman.iter().all(|(_, f)| f == "infantry.acl"),
        "обе записи pikeman ведут в infantry.acl"
    );
    assert_eq!(
        db.lib_file.get("movearrow").map(String::as_str),
        Some(""),
        "movearrow объявлен с пустым FileName — объект без контроллера"
    );
    assert!(
        !db.lib_file.contains_key("framegun_death"),
        "framegun_death в acl.lib отсутствует — дефект данных оригинала, §6 п.2"
    );

    let own: usize = db
        .files
        .values()
        .filter(|f| f.name != "refspeed.acl")
        .map(|f| f.own)
        .sum();
    assert_eq!(
        own, 524,
        "собственных записей-переходов (спека §5.1: 523 + 1)"
    );
    assert_eq!(db.files["refspeed.acl"].own, 32, "пресетов refspeed.acl");
    for (file, count) in [
        ("peasant.acl", 79),
        ("infantry.acl", 74),
        ("infantryofficer.acl", 74),
        ("infantryswordsmansco.acl", 74),
        ("hardhorse.acl", 69),
        ("fasthorse.acl", 69),
        ("cannon.acl", 5),
        ("framegun.acl", 5),
        ("galley.acl", 5),
        ("yachttur.acl", 5),
        ("shippaddle.acl", 3),
        ("bui.acl", 1),
        ("pfx.acl", 1),
    ] {
        assert_eq!(
            db.files[file].entries.len(),
            count,
            "{file}: число переходов (спека §5.1)"
        );
    }
}

/// Файловое наследование `section.begin {refurl=…}` — три накладки на всю
/// игру (спека §3.3, §8 п.2). Каждая объявляет по 3 записи, а после слияния
/// у татарина 69 переходов (как у `hardhorse.acl`), у лучника 74 (как у
/// `infantry.acl`), у гренадёра 76 — потому что два его ключа НОВЫЕ
/// (`walk0→walk2`, `walk2→walk0`), а третий перекрывает родительский.
#[test]
fn acl_overlay_files_merge_by_key() {
    let Some(game) = game_dir() else { return };
    let db = importer::acl::load(&game);
    for (file, base, own, all) in [
        ("hardhorsetatar.acl", "hardhorse.acl", 3, 69),
        ("infantryarcher.acl", "infantry.acl", 3, 74),
        ("infantrygrenadier.acl", "infantry.acl", 3, 76),
    ] {
        let f = &db.files[file];
        assert_eq!(f.base.as_deref(), Some(base), "{file}: база");
        assert_eq!(f.own, own, "{file}: своих записей");
        assert_eq!(f.entries.len(), all, "{file}: после слияния");
    }
    // Схема B: клип атаки расщеплён, событие — между половинками.
    use importer::acl::AclAction;
    let tatar = db.files["hardhorsetatar.acl"]
        .entry("attack0", "attack0")
        .expect("attack0→attack0 у татарина");
    assert_eq!(
        tatar.items,
        vec![
            AclAction::Animation {
                clip: "attack0before".into(),
                cycles: 1
            },
            AclAction::ExecuteState {
                state: "OnAclAnimationReachedAttack".into()
            },
            AclAction::Animation {
                clip: "attack0after".into(),
                cycles: 1
            },
            AclAction::ExecuteState {
                state: "OnAclAnimationReachedAttackEnd".into()
            },
        ]
    );
    // Новые ключи гренадёра — переход на третье оружие и обратно.
    let g = &db.files["infantrygrenadier.acl"];
    assert_eq!(
        g.entry("walk0", "walk2").map(|e| e.clips()),
        Some(vec![("trans02", 1)])
    );
    assert_eq!(
        g.entry("walk2", "walk0").map(|e| e.clips()),
        Some(vec![("trans20", 1)])
    );
    // Унаследованное от базы никуда не делось.
    assert!(
        g.entry("idle", "idle").is_some(),
        "idle пришёл из infantry.acl"
    );
}

/// Цепочка `refkey` глубиной 3 на живом файле (спека §8 п.3): `walkfood`
/// крестьянина ссылается на `refunit.acl:.walk` → `.idle` → `.default`, а его
/// `global` отдельно — на пресет `refspeed.acl:.peasantwalk`. После снятия
/// наследования у записи обязаны сойтись ВСЕ четыре источника.
#[test]
fn peasant_states_resolve_whole_chain() {
    let Some(game) = game_dir() else { return };
    use importer::acl::AclAction;
    let db = importer::acl::load(&game);
    let f = &db.files["peasant.acl"];
    let walkfood = f.state("walkfood").expect("walkfood");
    assert_eq!(walkfood.clips(), vec![("walkfood", 1)]);
    assert!(
        walkfood.options.smooth,
        "acoSmoothAnimation из refunit.acl:14"
    );
    assert_eq!(
        walkfood.global,
        Some(AclAction::TrackPoint {
            move_step: "0.0375".into(), // refspeed.acl:15
            turn_step: "11.125".into(),
            idle_name: "idle".into(), // refunit.acl:45
            mode: "mmDoTrackOnce".into(),
        })
    );
    // Точечные переопределения `items[N].Ключ` ложатся на шаблон `.default`:
    // вид действия (actAnimation) приходит оттуда, второй элемент — свой.
    let workfood = f.state("workfood").expect("workfood");
    assert_eq!(workfood.clips(), vec![("workfood", 1)]);
    assert_eq!(workfood.event(), Some("OnAclAnimationReachedWork")); // peasant.acl:2147
    assert_eq!(
        f.state("construct").and_then(|e| e.event()),
        Some("OnAclAnimationReachedConstruct") // peasant.acl:2252
    );
    assert_eq!(
        f.state("workstone").map(|e| e.clips()),
        Some(vec![("workstone", 1)])
    );
    // Все состояния крестьянина, включая три ресурсных тройки.
    let states = f.states();
    for s in [
        "idlefood",
        "idlewood",
        "idlestone",
        "walkfood",
        "walkwood",
        "walkstone",
        "workfood",
        "workwood",
        "workstone",
        "construct",
    ] {
        assert!(states.iter().any(|x| x == s), "нет состояния {s}");
    }
}

/// Петля покоя конницы (спека §8 п.4): `idle→idle` у `hardhorse.acl` — это
/// `idle` ×10 и `idle_rest` ×1 при `acoRandomFrame = acoRandomCycle = True`,
/// то есть табун не дышит в такт. Число повторов `NumberCycle = 10`
/// (`hardhorse.acl:210`) обязано доехать до клипа: иначе конь «отдыхает»
/// каждый второй цикл.
#[test]
fn horse_idle_loop_keeps_number_of_cycles() {
    let Some(game) = game_dir() else { return };
    let db = importer::acl::load(&game);
    for file in ["hardhorse.acl", "fasthorse.acl"] {
        let e = db.files[file].entry("idle", "idle").expect("idle→idle");
        assert_eq!(e.clips(), vec![("idle", 10), ("idle_rest", 1)], "{file}");
        assert!(e.options.random_frame && e.options.random_cycle, "{file}");
    }
    let binder = importer::acl::AnimBinder::load(&game);
    let horse = binder.object("cuirassier").expect("кирасир");
    let play = horse.play("idle").expect("состояние покоя");
    assert_eq!(play.steps.len(), 2);
    assert_eq!(play.steps[0].cycles, 10);
    assert_eq!(
        play.frames(),
        play.steps[0].frames() + play.steps[1].frames()
    );
}

/// Привязка объектов ПОПАРНО: `.prop` → `acl.lib` → `.acl` и `.prop` →
/// `.actor` → `.aaf`. На Steam-копии 2026-08 контроллер называют 149 `.prop`
/// (146 объектов игры плюс три шаблона `refunit`/`refunithorse`/`unitbox`,
/// спека §5.1). Разрешаются все, кроме четырёх, и все четыре — известные:
/// шаблоны просят библиотеку `unit`, которой в `acl.lib` нет, а
/// `framegun_death` — свою одноимённую (дефект данных оригинала, §6 п.2).
/// У каждого разрешившегося объекта есть и `.aaf`.
#[test]
fn object_animation_binding_is_pairwise() {
    let Some(game) = game_dir() else { return };
    let binder = importer::acl::AnimBinder::load(&game);
    let mut with_lib = 0usize;
    let mut unresolved = Vec::new();
    let mut without_clips = Vec::new();
    let mut by_file: std::collections::BTreeMap<String, usize> = Default::default();
    for sid in binder.sids() {
        let Some(o) = binder.object(sid) else {
            continue;
        };
        let Some(lib) = o.acl_lib.clone() else {
            continue;
        };
        with_lib += 1;
        match &o.acl_file {
            None => unresolved.push(format!("{sid}:{lib}")),
            Some(f) => {
                *by_file.entry(f.clone()).or_default() += 1;
                if o.aaf_lib.is_none() || o.cycles.is_empty() {
                    without_clips.push(sid.to_string());
                }
            }
        }
    }
    assert_eq!(with_lib, 149, "объектов с FrameAnimationCyclesLibName");
    assert_eq!(
        unresolved,
        vec![
            "framegun_death:framegun_death",
            "refunit:unit",
            "refunithorse:unit",
            "unitbox:unit",
        ],
        "неразрешённые библиотеки — только известные"
    );
    assert!(
        without_clips.is_empty(),
        "объекты с контроллером, но без клипов: {without_clips:?}"
    );
    // Самые нагруженные контроллеры (спека §5.1 считает записи `acl.lib`,
    // здесь — сами объекты, поэтому у пехоты и конницы чисел на пару больше:
    // один `.acl` называют и объекты-дипломаты, и `*_death`).
    assert_eq!(by_file["infantry.acl"], 48);
    assert_eq!(by_file["hardhorse.acl"], 23);
    assert_eq!(by_file["fasthorse.acl"], 10);
    assert_eq!(by_file["peasant.acl"], 8);
    assert_eq!(by_file["infantrygrenadier.acl"], 8);
    // Пикинёр: библиотека из `.prop` ведёт в infantry.acl, клипы — свои.
    let pikeman = binder.object("pikeman").expect("pikeman");
    assert_eq!(pikeman.acl_lib.as_deref(), Some("pikeman"));
    assert_eq!(pikeman.acl_file.as_deref(), Some("infantry.acl"));
    assert_eq!(pikeman.aaf_lib.as_deref(), Some("pikeman"));
    assert_eq!(pikeman.interval_ms, 33, "refobj.actor:82");
    // Парус живёт своим контроллером и своим темпом кадра (§5.3).
    let sail = binder.object("ferry_sail").expect("ferry_sail");
    assert_eq!(sail.acl_file.as_deref(), Some("shipsail.acl"));
    assert_eq!(sail.interval_ms, 30, "units/attach/*_sail.actor:4");
    let bui = binder.object("bui").expect("bui");
    assert_eq!(bui.interval_ms, 11, "misc/bui.actor:4");
    // Распределение темпа кадра по ВСЕМ объектам с контроллером, а не по трём
    // образцам: 33 мс — умолчание `refobj.actor:82`, 30 мс — девять парусов и
    // шар, 11 мс — буй порта (спека §5.3).
    let mut intervals: std::collections::BTreeMap<u32, usize> = Default::default();
    for sid in binder.sids() {
        let Some(o) = binder.object(sid) else {
            continue;
        };
        if o.acl_file.is_none() {
            continue;
        }
        *intervals.entry(o.interval_ms).or_default() += 1;
    }
    assert_eq!(
        intervals.into_iter().collect::<Vec<_>>(),
        vec![(11, 1), (30, 10), (33, 134)],
        "темп кадра по объектам с ACL"
    );
}

/// Каждое состояние каждого контроллера ЛИБО находит клип у объектов, которые
/// этим контроллером анимированы, ЛИБО честно попадает в дыру.
///
/// Дыра здесь — пара (файл `.acl`, имя клипа), которой нет НИ У ОДНОГО
/// объекта этого файла. Таких пар 143 на 23 имени, и все 23 — про недоступные
/// оружейные слоты и смерти (спека §6 п.1: `infantry.acl` объявляет состояния
/// трёх оружий, а `pikeman.aaf` знает клипы одного). Единственное имя,
/// которого нет ни в одном `.aaf` игры вообще, — `walk1`: оно встречается в 9
/// контроллерах и в 9 же оказывается дырой.
#[test]
fn every_acl_state_finds_clip_or_known_hole() {
    let Some(game) = game_dir() else { return };
    let binder = importer::acl::AnimBinder::load(&game);
    let mut by_file: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    for sid in binder.sids() {
        let Some(o) = binder.object(sid) else {
            continue;
        };
        if let Some(f) = o.acl_file.clone() {
            by_file.entry(f).or_default().push(sid.to_string());
        }
    }
    assert_eq!(by_file.len(), 27, "контроллеров с объектами");
    const KNOWN: &[&str] = &[
        "attack1",
        "attack2",
        "attack2after",
        "attack2before",
        "death",
        "death0",
        "death1",
        "death2",
        "idle1",
        "idle2",
        "prepare1",
        "prepare2",
        "trans01",
        "trans02",
        "trans10",
        "trans12",
        "trans20",
        "trans21",
        "unprepare1",
        "unprepare2",
        "walk0",
        "walk1",
        "walk2",
    ];
    let mut holes: std::collections::BTreeMap<String, usize> = Default::default();
    let mut pairs = 0usize;
    let mut walk1_named = 0usize;
    for (file, sids) in &by_file {
        let objs: Vec<_> = sids.iter().filter_map(|s| binder.object(s)).collect();
        let acl = &binder.acl.files[file];
        let mut names: Vec<String> = Vec::new();
        for e in &acl.entries {
            for (c, _) in e.clips() {
                let c = c.to_ascii_lowercase();
                assert!(
                    !c.is_empty(),
                    "{file}: пустой AnimationName у живого контроллера"
                );
                if !names.contains(&c) {
                    names.push(c);
                }
            }
        }
        if names.iter().any(|n| n == "walk1") {
            walk1_named += 1;
        }
        for name in names {
            if objs.iter().any(|o| o.clip(&name).is_some()) {
                continue;
            }
            assert!(
                KNOWN.contains(&name.as_str()),
                "{file}: состояние называет клип {name}, которого нет ни у одного его объекта"
            );
            *holes.entry(name).or_default() += 1;
            pairs += 1;
        }
    }
    assert_eq!(pairs, 143, "дыр (файл, имя клипа)");
    assert_eq!(holes.len(), 23, "различных имён-дыр");
    assert_eq!(walk1_named, 9, "контроллеров, называющих walk1");
    assert_eq!(
        holes.get("walk1").copied(),
        Some(9),
        "walk1 не существует ни в одном .aaf игры (N-K16a §4)"
    );
    // Пустое имя клипа — ровно одно на весь корпус, и только в шаблоне
    // `refunit.acl:.default`, которым напрямую не анимирован никто.
    let mut empties = 0usize;
    for f in binder.acl.files.values() {
        for e in &f.entries {
            if e.clips().iter().any(|(c, _)| c.is_empty()) {
                assert_eq!(f.name, "refunit.acl", "пустое имя клипа вне шаблона");
                empties += 1;
            }
        }
    }
    assert_eq!(empties, 1, "пустых AnimationName на весь корпус");
}

/// Гренадёрская ловушка (`docs/design/nk16-anim-import.md` §3 п.2): у шести
/// гренадёров, дипломата-гренадёра и датского мушкетёра XVIII века в `.aaf`
/// ЖИВЁТ клип `attack2` — но это заглушка 153…154, два кадра из начала
/// `idle`. Настоящий бросок гранаты лежит в половинках
/// `attack2before`/`attack2after` (630…663 / 664…679), и именно их называет
/// `infantrygrenadier.acl`.
///
/// Тест закрепляет разницу: наивный «клип по имени состояния» даёт стойку
/// длиной два кадра, а привязка через контроллер — бросок на 50 кадров с
/// ударом на границе половинок.
#[test]
fn grenadier_attack2_plays_the_throw_not_the_stub() {
    let Some(game) = game_dir() else { return };
    use importer::acl::HitScheme;
    let binder = importer::acl::AnimBinder::load(&game);
    let mut checked = 0usize;
    for sid in [
        "grenadier",
        "grenadierbav",
        "grenadierden",
        "grenadierdip",
        "grenadierhun",
        "grenadierpru",
        "grenadiersax",
        "musketeer18den",
    ] {
        let o = binder.object(sid).unwrap_or_else(|| panic!("{sid}.prop"));
        assert_eq!(
            o.acl_file.as_deref(),
            Some("infantrygrenadier.acl"),
            "{sid}"
        );
        // Наивный поиск: заглушка из двух кадров стойки.
        let stub = o
            .clip("attack2")
            .unwrap_or_else(|| panic!("{sid}: attack2"));
        assert_eq!((stub.start, stub.end), (153, 154), "{sid}: заглушка");
        // Привязка через контроллер: две половинки броска.
        let play = o
            .play("attack2")
            .unwrap_or_else(|| panic!("{sid}: состояние"));
        let clips: Vec<(&str, Option<(u32, u32)>)> = play
            .steps
            .iter()
            .map(|s| (s.clip.as_str(), s.range))
            .collect();
        assert_eq!(
            clips,
            vec![
                ("attack2before", Some((630, 663))),
                ("attack2after", Some((664, 679))),
            ],
            "{sid}: бросок играется половинками"
        );
        assert_eq!(play.frames(), 50, "{sid}: кадров броска");
        assert_eq!(play.duration_ms(), 50 * 33, "{sid}: длительность броска");
        let hit = play.hit.clone().unwrap_or_else(|| panic!("{sid}: момент"));
        assert_eq!(hit.scheme, HitScheme::Split, "{sid}");
        assert_eq!(hit.frame, Some(664), "{sid}: граница половинок");
        assert_eq!(hit.state, "OnAclAnimationReachedAttack", "{sid}");
        checked += 1;
    }
    assert_eq!(checked, 8, "объектов на infantrygrenadier.acl");
}

/// Момент удара по четырём схемам: три из спеки §3.6 (табличный тест §8 п.9)
/// плюс схема D, которой в спеке нет.
///
/// Схема B (сплит) даёт точный кадр внутри замаха, схема A — нулевой кадр
/// клипа атаки, схема C — тот же нулевой кадр, но с «доигровкой» после, а
/// схема D (`anim`, затем `exec`, и клипов дальше нет) — ПОСЛЕДНИЙ кадр
/// клипа: так работают все четыре состояния крестьянина
/// (`workfood`/`workwood`/`workstone`/`construct`) и два состояния шара.
///
/// Кадр схемы D — не догадка: период удара молотком в оригинале равен длине
/// цикла `construct` (13 кадров 186…198 × 33 мс = 0.429 с), это уже измерено
/// и зашито в ядре — `crates/sim/src/construction.rs:50-75`
/// (живой замер 0.4290 ± 0.0008 с).
#[test]
fn hit_moments_match_the_four_schemes() {
    let Some(game) = game_dir() else { return };
    use importer::acl::HitScheme;
    let binder = importer::acl::AnimBinder::load(&game);
    // (объект, состояние, схема, кадр удара, кадры проигрывания целиком)
    let table = [
        ("tatar", "attack0", HitScheme::Split, 654, (642, 670)),
        ("archer", "attack0", HitScheme::Split, 148, (130, 157)),
        ("grenadier", "attack2", HitScheme::Split, 664, (630, 679)),
        ("pikeman", "attack0", HitScheme::BeforeClip, 32, (32, 46)),
        (
            "officer",
            "attack0",
            HitScheme::BeforeClipWithTail,
            29,
            (29, 182),
        ),
        // Крестьянин: удар по КОНЦУ цикла (construction.rs:50-75).
        ("peaeng", "construct", HitScheme::AfterClip, 198, (186, 198)),
        ("peaeng", "workfood", HitScheme::AfterClip, 299, (278, 299)),
    ];
    for (sid, state, scheme, frame, whole) in table {
        let o = binder.object(sid).unwrap_or_else(|| panic!("{sid}.prop"));
        let play = o.play(state).unwrap_or_else(|| panic!("{sid}/{state}"));
        let hit = play
            .hit
            .clone()
            .unwrap_or_else(|| panic!("{sid}: нет удара"));
        assert_eq!(hit.scheme, scheme, "{sid}/{state}: схема");
        assert_eq!(hit.frame, Some(frame), "{sid}/{state}: кадр удара");
        let first = play.steps.first().expect("хоть один клип");
        let last = play.steps.last().expect("хоть один клип");
        assert_eq!(
            (
                first.range.expect("кадры первого клипа").0,
                last.range.expect("кадры последнего клипа").1
            ),
            whole,
            "{sid}/{state}: границы проигрывания"
        );
    }
    // Распределение схем по всем парам «объект / состояние с событием».
    // Сплитов ровно 26 — только там, где в `.acl` действительно лежат
    // половинки: татарин (3 оружия), пять лучников (по 3) и восемь объектов
    // на гренадёрском контроллере (по одному, `attack2`). Схема D — 34:
    // четыре состояния восьми крестьян и два состояния шара.
    let mut a = 0usize;
    let mut b = 0usize;
    let mut c = 0usize;
    let mut d = 0usize;
    for sid in binder.sids() {
        let Some(o) = binder.object(sid) else {
            continue;
        };
        if o.acl_file.is_none() {
            continue;
        }
        for state in o.states() {
            let Some(play) = o.play(&state) else { continue };
            match play.hit.map(|h| h.scheme) {
                Some(HitScheme::BeforeClip) => a += 1,
                Some(HitScheme::Split) => b += 1,
                Some(HitScheme::BeforeClipWithTail) => c += 1,
                Some(HitScheme::AfterClip) => d += 1,
                None => {}
            }
        }
    }
    assert_eq!(
        (a, b, c, d),
        (316, 26, 4, 34),
        "схемы A/B/C/D по парам объект-состояние"
    );
}

/// Единственное место, где привязка расходится ВНУТРИ состояния: схема C
/// офицера требует «доигровку» `attackpause0`, но такой клип есть только у
/// `officer`; у `officer18`, `officerrus` и `officertur` его в `.aaf` нет.
/// Это данные оригинала, а не наша поломка, — но раз это единственный такой
/// случай на всю игру, он закреплён тестом: появится второй — тест упадёт и
/// заставит разобраться.
#[test]
fn only_officer_tail_clip_is_half_bound() {
    let Some(game) = game_dir() else { return };
    let binder = importer::acl::AnimBinder::load(&game);
    let mut half = Vec::new();
    for sid in binder.sids() {
        let Some(o) = binder.object(sid) else {
            continue;
        };
        if o.acl_file.is_none() {
            continue;
        }
        for state in o.states() {
            let Some(play) = o.play(&state) else { continue };
            let miss = play.missing().len();
            if miss > 0 && miss < play.steps.len() {
                half.push(format!("{sid}/{state}/{}", play.missing().join(",")));
            }
        }
    }
    assert_eq!(
        half,
        vec![
            "officer18/attack0/attackpause0",
            "officerrus/attack0/attackpause0",
            "officertur/attack0/attackpause0",
        ],
        "полупривязанных состояний должно быть ровно три"
    );
    let officer = binder.object("officer").expect("officer");
    let play = officer.play("attack0").expect("attack0");
    assert!(play.missing().is_empty(), "у officer доигровка есть");
    assert_eq!(
        play.steps
            .iter()
            .map(|s| s.clip.as_str())
            .collect::<Vec<_>>(),
        vec!["attack0", "attackpause0"]
    );
}

/// Кирпич N-K30: ЗАМАХ перед первым ударом — переход `idle → attackN`.
///
/// Запись `Name = attack0, From = idle` (`animations/acl/infantry.acl:408-441`)
/// состоит из `actTrackPoint`, одного `actAnimation prepare0` и снова
/// `actTrackPoint` — ни одного `actExecuteState`, то есть удара в ней нет.
/// Числа-якоря: `animations/aaf/pikeman.aaf:7` = `"prepare0",135,144`
/// (10 кадров), `officer.aaf:7` = `104,113` (10), `musketeer.aaf:13` =
/// `"prepare1",353,379` (27), `archer.aaf:10` = `28,29` (2), `reiter.aaf:5` =
/// `504,505` (2).
#[test]
fn attack_windup_of_real_units() {
    let Some(game) = game_dir() else { return };
    let binder = importer::acl::AnimBinder::load(&game);
    let windup = |sid: &str, slot: u32| {
        binder
            .object(sid)
            .unwrap_or_else(|| panic!("{sid}: объект"))
            .attack_windup(slot)
    };
    for (sid, slot, frames) in [
        ("pikeman", 0, 10),
        ("officer", 0, 10),
        ("musketeer", 1, 27),
        ("archer", 0, 2),
        ("reiter", 0, 2),
    ] {
        let w = windup(sid, slot).unwrap_or_else(|| panic!("{sid}: переход в attack{slot}"));
        assert_eq!(w.frames, frames, "{sid}: кадров замаха");
        assert_eq!(w.interval_ms, 33, "{sid}: такт актёра");
        assert!(!w.hits, "{sid}: в переходе нет actExecuteState");
        assert_eq!(w.from, "idle", "{sid}: запись перехода из idle");
    }
    // У орудий такого перехода нет вовсе — замах не из чего выводить.
    assert_eq!(windup("cannon", 0), None);
}

/// Кирпич N-K90: ЦЕНА СМЕНЫ СТВОЛА — клип `trans{M}{N}` перехода
/// `<состояние со стволом M>` → `attack{N}`.
///
/// Якоря записей: `animations/acl/infantry.acl:848-881` (`Name = attack0`,
/// `From = idle1`, `AnimationName = trans10`), `:1078-1111` (то же из
/// `attack1`), `:1240` (0→1), `:1324` (0→2), `:1478` (2→1), `:1570` (2→0),
/// `:882` (1→2). Числа кадров — прямо из `.aaf`:
/// `musketeer18.aaf:16` = `"trans01",408,420` (13 кадров), `:17` =
/// `"trans10",420,431` (12); `grenadier.aaf:26-29` = `trans02` 329..351 (23),
/// `trans12` 380..405 (26), `trans20` 307..328 (22), `trans21` 353..378 (26);
/// `archer.aaf:14-15` = 77..78 (2), `tatar.aaf:17-18` = 504..505 (2).
#[test]
fn weapon_swap_of_real_units() {
    let Some(game) = game_dir() else { return };
    let binder = importer::acl::AnimBinder::load(&game);
    let obj = |sid: &str| {
        binder
            .object(sid)
            .unwrap_or_else(|| panic!("{sid}: объект"))
    };
    for (sid, from, to, clip, frames) in [
        ("musketeer18", 1, 0, "trans10", 12),
        ("musketeer18", 0, 1, "trans01", 13),
        ("grenadier", 0, 1, "trans01", 13),
        ("grenadier", 1, 0, "trans10", 12),
        ("grenadier", 0, 2, "trans02", 23),
        ("grenadier", 1, 2, "trans12", 26),
        ("grenadier", 2, 0, "trans20", 22),
        ("grenadier", 2, 1, "trans21", 26),
        ("archer", 0, 1, "trans01", 2),
        ("archer", 1, 0, "trans10", 2),
        ("tatar", 0, 1, "trans01", 2),
        ("tatar", 1, 0, "trans10", 2),
    ] {
        let s = obj(sid)
            .weapon_swap(from, to)
            .unwrap_or_else(|| panic!("{sid}: переход {from} -> attack{to}"));
        assert_eq!(s.clip, clip, "{sid}: клип перехода {from} -> {to}");
        assert_eq!(s.frames, frames, "{sid}: кадров перехода {from} -> {to}");
        assert_eq!(s.interval_ms, 33, "{sid}: такт актёра");
        assert!(!s.hits, "{sid}: в записи перехода нет actExecuteState");
        assert_eq!(s.from, format!("idle{from}"), "{sid}: запись из idle{from}");
        assert_eq!(s.state, format!("attack{to}"));
    }
    // Пара с ОДНИМ И ТЕМ ЖЕ стволом записи не имеет — инвариант N-K31
    // (вход прямо в петлю, замаха нет). Ломать его N-K90 не имеет права.
    for slot in 0..3 {
        assert_eq!(
            obj("musketeer18").weapon_swap(slot, slot),
            None,
            "attack{slot} From idle{slot}: записи в .acl нет"
        );
    }
    // Записи `attack{M} → attack{N}` (`infantry.acl:1078-1111`) существуют и
    // играют ТОТ ЖЕ клип: цена не зависит от того, через какое состояние
    // прошёл юнит (спека `weapon-swap.md` §7 п.2).
    let via_attack = obj("musketeer18")
        .play_from("attack1", "attack0")
        .expect("infantry.acl:1078 — attack0 From attack1");
    assert_eq!(via_attack.frames(), 12);
    assert_eq!(via_attack.steps[0].clip, "trans10");
    assert!(via_attack.hit.is_none());
    // У орудий и кораблей смена ствола БЕСПЛАТНА, и это факт данных: ни в
    // `cannon.acl`/`galley.acl`, ни в их `.aaf` нет ни одного `trans*`
    // (спека §5 п.10). Стволов при этом два.
    for sid in ["cannon", "galley"] {
        assert_eq!(obj(sid).weapon_swap(0, 1), None, "{sid}: перехода нет");
        assert_eq!(obj(sid).weapon_swap(1, 0), None, "{sid}: перехода нет");
        assert!(
            !obj(sid).cycles.iter().any(|c| c.name.starts_with("trans")),
            "{sid}: клипов trans* нет и в .aaf"
        );
    }
    // Мушкетёр XVII века держит СВОЙ ЕДИНСТВЕННЫЙ ствол в слоте 1
    // (`var weapInd : Integer = 1`, `lib/unit.script:773-774`), поэтому клипы
    // `trans01`/`trans10` в его `.aaf` (`musketeer.aaf:15-16`) есть, но
    // недостижимы: слота 0 у него нет вовсе. Импортёр их всё равно видит —
    // отсев мёртвых пар делает ядро, у которого есть список стволов.
    assert_eq!(
        obj("musketeer").weapon_swap(1, 0).map(|s| s.frames),
        Some(11),
        "musketeer.aaf:16 = trans10 420..430"
    );
}

/// Кирпич N-K26: длина цикла атаки — данные для темпа ударов при `pause = 0`.
///
/// Числа-якоря прямо из файлов игры:
/// `animations/aaf/pikeman.aaf:4` = `"attack0",32,46` (15 кадров),
/// `priest.aaf:7` = `"attack0",143,173` (31), `reiter.aaf:9` =
/// `"attack0",640,653` (14), `archer.aaf:16-17` = половинки 130..147 и
/// 148..157 (28 вместе, схема B), офицер — `officer.aaf:6` (29..42) плюс
/// «доигровка» `officer.aaf:10` (166..182) = 31 (схема C,
/// `animations/acl/infantryofficer.acl:1750-1769`).
/// Такт актёра у всех — `Interval = 33` мс (`actors/ref/refobj.actor:82`).
#[test]
fn attack_cycle_lengths_of_real_units() {
    let Some(game) = game_dir() else { return };
    let binder = importer::acl::AnimBinder::load(&game);
    let cycle = |sid: &str, slot: u32| {
        binder
            .object(sid)
            .unwrap_or_else(|| panic!("{sid}: объект"))
            .attack_cycle(slot)
    };
    for (sid, frames) in [
        ("pikeman", 15),
        ("priest", 31),
        ("reiter", 14),
        ("officer", 31),
        ("archer", 28),
        ("swordsmansco", 13),
        ("peaaus", 18),
    ] {
        let c = cycle(sid, 0).unwrap_or_else(|| panic!("{sid}: цикл attack0"));
        assert_eq!(c.frames, frames, "{sid}: кадров в attack0");
        assert_eq!(c.interval_ms, 33, "{sid}: такт актёра");
        assert_eq!(c.state, "attack0");
    }
    // Схемы момента удара различают, где именно внутри цикла событие.
    assert_eq!(
        cycle("archer", 0).unwrap().scheme,
        Some(importer::acl::HitScheme::Split)
    );
    assert_eq!(
        cycle("officer", 0).unwrap().scheme,
        Some(importer::acl::HitScheme::BeforeClipWithTail)
    );
    assert_eq!(
        cycle("pikeman", 0).unwrap().scheme,
        Some(importer::acl::HitScheme::BeforeClip)
    );
    // У офицеров XVIII века, русского и турецкого «доигровки» в `.aaf` нет —
    // цикл короче ровно на неё: остаётся один клип `attack0`
    // (`officerrus.aaf:6` = 29..42, 14 кадров; `officer18.aaf:6` и
    // `officertur.aaf:6` = 29..46, 18) вместо 31 у базового офицера.
    assert_eq!(cycle("officerrus", 0).map(|c| c.frames), Some(14));
    for sid in ["officer18", "officertur"] {
        assert_eq!(cycle(sid, 0).map(|c| c.frames), Some(18), "{sid}");
    }
    // Слот без клипа в библиотеке объекта цикла не даёт: у пикинёра `attack1`
    // и `attack2` в `.aaf` нет вовсе.
    assert_eq!(cycle("pikeman", 1), None);
    assert_eq!(cycle("pikeman", 2), None);
    // Номер слота вне 0..2 движок логирует как ошибку — цикла нет.
    assert_eq!(cycle("pikeman", 3), None);
    // Мушкетёр: милишного клипа нет, стрельба — слот 1 (`musketeer.aaf:7` =
    // `"attack1",99,124`, 26 кадров). Темп ему всё равно задаёт `pause = 150`
    // кадров из скрипта, но данные цикла на месте.
    assert_eq!(cycle("musketeer", 0), None);
    assert_eq!(cycle("musketeer", 1).map(|c| c.frames), Some(26));
}

/// Свойства освещения и смешивания из `.mat` (планка data, кирпич N-C17a-1,
/// `docs/spec/shaders-plan.md` §4.1): два синтаксиса файла, наследование
/// `refurl` и опечатка оригинала.
///
/// Числа сверены чтением файлов игры, ссылки в комментариях — `файл:строка`
/// относительно `data\materials`.
#[test]
fn material_light_properties_come_from_mat_files() {
    let Some(game) = game_dir() else { return };
    let mat = |name: &str| {
        importer::text::find_material(&game, name)
            .unwrap_or_else(|| panic!("материал {name} не найден"))
    };
    use importer::text::{BlendingMode, FaceCulling};

    // Юнит: `units/units.mat:1-4` наследует шаблон `ref/refunit.mat`
    // целиком — своих строк, кроме имени и картинки, у него нет.
    let pikeman = mat("pikeman");
    assert_eq!(pikeman.blending, BlendingMode::Opaque); // refunit.mat:17
    assert_eq!(pikeman.face_culling, FaceCulling::Cull); // refunit.mat:18
    assert!(!pikeman.ignore_fog, "refunit.mat:20 moIgnoreFog = False");
    assert!(!pikeman.no_lighting, "refunit.mat:21 moNoLighting = False");
    assert_eq!(pikeman.front.ambient.r, 0.25); // refunit.mat:82-86
    assert_eq!(pikeman.front.diffuse.r, 0.78125); // refunit.mat:88-92
    assert_eq!(pikeman.front.emission.r, 0.0); // refunit.mat:94-98
    assert_eq!(pikeman.front.specular.r, 0.5); // refunit.mat:100-104
    assert_eq!(pikeman.front.shininess, 32); // refunit.mat:106
    assert_eq!(pikeman.front.ambient.a, 1.0); // refunit.mat:86
                                              // Задняя сторона у шаблона юнита та же (`ref/refunit.mat:53-80`).
    assert_eq!(pikeman.back, pikeman.front);

    // Здание: `buildings/buildings.mat:37-40` → `ref/refbuilding.mat`.
    let aushou = mat("aushou");
    assert_eq!(aushou.blending, BlendingMode::Opaque); // refbuilding.mat:17
    assert_eq!(aushou.front.ambient.r, 0.15686); // refbuilding.mat:81-85
    assert_eq!(aushou.front.diffuse.r, 0.64314); // refbuilding.mat:87-91
    assert_eq!(aushou.front.specular.r, 0.0); // refbuilding.mat:99-103
    assert_eq!(aushou.front.shininess, 16); // refbuilding.mat:105

    // Окружение: плоские строки поверх `ref/refbase.mat`. Ambient свой
    // (`env/env.mat:4-9` = 0.125), остальное — шаблонное.
    let fir1 = mat("fir1");
    assert_eq!(fir1.front.ambient.r, 0.125); // env.mat:7-9
    assert_eq!(fir1.back.ambient.r, 0.125); // env.mat:4-6
    assert_eq!(fir1.front.diffuse.r, 0.78125); // refbase.mat:87-91
    assert_eq!(fir1.front.shininess, 16); // refbase.mat:105
    assert_eq!(fir1.blending, BlendingMode::AlphaTest50); // refbase.mat:17
    assert_eq!(fir1.face_culling, FaceCulling::NoCull); // refbase.mat:18
    assert!(!fir1.team_mask, "refbase.mat:36 textureformat = tfDefault");

    // Значения env РАЗНЫЕ по материалам, а не одно на всю папку: у травы
    // леса своя пара (`env/env.mat:577-588`).
    let grassforest = mat("grassforest");
    assert_eq!(grassforest.front.ambient.r, 0.3765); // env.mat:583-585
    assert_eq!(grassforest.front.diffuse.r, 0.5); // env.mat:586-588
    assert_eq!(grassforest.back.diffuse.r, 0.5); // env.mat:580-582

    // Двухзвенная цепочка шаблонов: `pfx/pfx.mat:1-4` → `ref/refpfx.mat:1`
    // → `ref/refbase.mat`. Ближний шаблон перебивает дальний: отсечение
    // `fcCull` (refpfx.mat:4) вместо `fcNoCull` (refbase.mat:18).
    let buildfire1 = mat("buildfire1");
    assert_eq!(buildfire1.blending, BlendingMode::Additive); // refpfx.mat:3
    assert_eq!(buildfire1.face_culling, FaceCulling::Cull); // refpfx.mat:4
    assert_eq!(buildfire1.front.shininess, 16); // refbase.mat:105, через два звена

    // Своя строка перебивает шаблон в обе стороны: `movearrow` поднимает
    // прозрачность, `balloon` — наоборот, гасит альфа-тест шаблона.
    assert_eq!(mat("movearrow").blending, BlendingMode::Transparency); // misc.mat:35
    assert_eq!(mat("balloon").blending, BlendingMode::Opaque); // misc.mat:47
    assert!(mat("balloon").team_mask, "misc.mat:46 tfRGBA");
    assert_eq!(
        mat("plantswateratlastransparency").blending,
        BlendingMode::Transparency // env.mat:572
    );

    // Опечатка оригинала: у зимней сети между `=` и значением стоит `w`
    // (`buildings/buildings.mat:1561`). Разбор её переживает и берёт тот же
    // режим, что у летней сети (`:543`) — картинка у них одна и та же
    // (`:544`, `:1562` — обе `commoneur\fishnet.dds`).
    assert_eq!(mat("fishnet").blending, BlendingMode::AlphaTest50);
    assert_eq!(mat("fishnetw").blending, BlendingMode::AlphaTest50);

    // Материал без свойств ни у себя, ни в шаблоне: карта нормалей
    // (`ref/refnormalmap.mat:1-4` → `ref/refnormal.mat`, где `*Properties`
    // нет вовсе) — остаются умолчания OpenGL.
    let normalmap = mat("normalmapnull");
    assert_eq!(normalmap.front.ambient.r, 0.2);
    assert_eq!(normalmap.front.diffuse.r, 0.8);
    assert_eq!(normalmap.front.shininess, 0);
    assert_eq!(normalmap.face_culling, FaceCulling::Cull); // refnormal.mat:17
}

/// Все 15 `.mat` игры разбираются, и каждая секция с картинкой получает
/// свойства из своего шаблона.
///
/// Проверка «наследование сработало везде» опирается на `Shininess`: этого
/// ключа НЕТ ни в одной боевой секции (пересчёт по всем `.mat`: 0 строк
/// `Material.*.Shininess`), значит ненулевое значение материал мог взять
/// только из шаблона. 122 материала `units.mat` дают 32 (`refunit.mat:106`),
/// 725 материалов зданий, окружения, партиклов и misc — 16
/// (`refbuilding.mat:105`, `refbase.mat:105`), и ровно 5 карт нормалей
/// остаются с нулём (`refnormalmap.mat` → `refnormal.mat` без свойств).
#[test]
fn every_mat_section_inherits_its_template() {
    let Some(game) = game_dir() else { return };
    use importer::text::{BlendingMode, FaceCulling};

    let mut files = Vec::new();
    importer::text::collect_files(&game.join("data").join("materials"), "mat", &mut files);
    assert_eq!(files.len(), 15, "в игре 15 файлов .mat");
    let sections: usize = files
        .iter()
        .map(|f| {
            let parsed = importer::text::parse_mat_file(&game, f);
            assert!(!parsed.is_empty(), "{} не дал ни одной секции", f.display());
            parsed
                .iter()
                .filter(|(name, info)| !name.is_empty() && info.texture.is_some())
                .count()
        })
        .sum();
    assert_eq!(sections, 864, "именованных секций с картинкой");

    let index = importer::text::material_index(&game);
    assert_eq!(index.len(), 852, "уникальных имён материалов (12 повторов)");

    let count =
        |f: &dyn Fn(&importer::text::MaterialInfo) -> bool| index.values().filter(|m| f(m)).count();
    assert_eq!(count(&|m| m.front.shininess == 32), 122, "юниты");
    assert_eq!(count(&|m| m.front.shininess == 16), 725, "прочие");
    assert_eq!(count(&|m| m.front.shininess == 0), 5, "карты нормалей");
    assert_eq!(count(&|m| m.blending == BlendingMode::Opaque), 601);
    assert_eq!(count(&|m| m.blending == BlendingMode::AlphaTest50), 187);
    assert_eq!(count(&|m| m.blending == BlendingMode::Additive), 61);
    assert_eq!(count(&|m| m.blending == BlendingMode::Transparency), 3);
    assert_eq!(count(&|m| m.face_culling == FaceCulling::Cull), 649);
    assert_eq!(count(&|m| m.face_culling == FaceCulling::NoCull), 203);
    // `moNoLighting`/`moIgnoreFog` в поставке подняты у нуля материалов:
    // ключ есть только в девяти шаблонах и везде `False`
    // (`ref/refbase.mat:20-21`).
    assert_eq!(count(&|m| m.no_lighting), 0);
    assert_eq!(count(&|m| m.ignore_fog), 0);
    // Каждая сторона задана: у всех материалов игры front и back совпадают —
    // авторы правят обе (`env/env.mat:4-9`), а шаблоны пишут одинаково
    // (`ref/refunit.mat:53-80` и `:81-108`).
    assert_eq!(count(&|m| m.front == m.back), index.len());
}
/// `RandomMeshName = False` — меш ЗАКРЕПЛЁН за `DefaultMeshName` (кирпич
/// N-K129).
///
/// Движок ставит индекс варианта тремя шагами: 0 → поиск по имени
/// `DefaultMeshName` → и лишь при поднятом `RandomMeshName` случайный индекс
/// среди `UseableMeshes` (`asset-cache/re/pseudo/cossacks.c:485554`,
/// `FUN_007c5368`). Значит у `pine4.prop:10-11` (`DefaultMeshName =
/// pine4.mesh`, `RandomMeshName = False`) меш всегда один, хотя актёр `pine`
/// несёт четыре варианта.
#[test]
fn env_mesh_is_drawn_only_when_the_flag_is_up() {
    let Some(game) = game_dir() else { return };
    let stem = |p: &std::path::Path| {
        p.file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase()
    };

    // Сосна №4: один и тот же меш при ЛЮБОМ номере сочетания.
    assert_eq!(importer::env_mesh_only_variants(&game, "pine4"), 1);
    for v in [0usize, 1, 2, 3, 7, 11, 4097] {
        let m = importer::load_env(&game, "pine4", v).expect("pine4");
        assert_eq!(stem(&m.mesh_path), "pine4", "вариант {v} увёл меш");
    }
    // Розыгрыш материала при этом жив: 1 меш × 3 материала.
    assert_eq!(importer::env_material_variants(&game, "pine4"), 3);
    assert_eq!(importer::env_variants(&game, "pine4"), 3);
    let texes: std::collections::BTreeSet<_> = (0..3)
        .map(|v| {
            stem(
                importer::load_env(&game, "pine4", v)
                    .unwrap()
                    .texture_path
                    .as_ref()
                    .unwrap(),
            )
        })
        .collect();
    assert_eq!(
        texes,
        ["pine1", "pine2", "pine3"]
            .map(str::to_string)
            .into_iter()
            .collect()
    );
    // Соседи по актёру `pine` разошлись по своим мешам, а не слиплись в один.
    for (sid, want) in [("pine1", "pine1"), ("pine2", "pine2"), ("pine3", "pine3")] {
        let m = importer::load_env(&game, sid, 0).expect(sid);
        assert_eq!(stem(&m.mesh_path), want, "{sid} взял чужой меш");
    }
    // А у самой сосны (`pine.prop:11` — True) розыгрыш на месте.
    assert_eq!(importer::env_mesh_only_variants(&game, "pine"), 4);

    // Породы штампов из задачи кирпича: меш закреплён.
    for (sid, want) in [
        ("burch1", "burch1"),
        ("fir1", "fir1"),
        ("firsmall4", "firsmall4"),
    ] {
        assert_eq!(importer::env_mesh_only_variants(&game, sid), 1, "{sid}");
        for v in [0usize, 5, 4097] {
            let m = importer::load_env(&game, sid, v).unwrap_or_else(|e| panic!("{sid}: {e:#}"));
            assert_eq!(stem(&m.mesh_path), want, "{sid}/{v}");
        }
    }

    // Шесть морских камней на одном актёре `rocksea` (6 вариантов): каждый
    // объект берёт СВОЙ меш, а материал — из слота своего меша
    // (`rocksea1.prop:32, 58, 82` → rocksea1/1/2/2/3/3 на шесть мешей).
    let want_tex = [
        "rocksea1", "rocksea1", "rocksea2", "rocksea2", "rocksea3", "rocksea3",
    ];
    for i in 1..=6usize {
        let sid = format!("rocksea{i}");
        assert_eq!(importer::env_variants(&game, &sid), 1, "{sid}");
        let m = importer::load_env(&game, &sid, 0).unwrap_or_else(|e| panic!("{sid}: {e:#}"));
        assert_eq!(stem(&m.mesh_path), sid, "{sid} взял чужой меш");
        assert_eq!(
            stem(m.texture_path.as_ref().unwrap()),
            want_tex[i - 1],
            "{sid} взял чужой материал"
        );
    }

    // Промах данных оригинала: `chamomile2.prop:14` просит `chamomile3.mesh`,
    // а у актёра `chamomile` вариантов два. Движок оставляет индекс 0
    // (`FUN_00568c20` меняет его только при попадании), и мы тоже.
    assert_eq!(importer::env_mesh_only_variants(&game, "chamomile2"), 1);
    let ch = importer::load_env(&game, "chamomile2", 0).expect("chamomile2");
    assert_eq!(stem(&ch.mesh_path), "chamomile1");
}

/// Проход по всем `env/*.prop` игры: перепись флага и проверка, что снятый
/// флаг схлопывает число вариантов меша в единицу (кирпич N-K129).
///
/// Числа — собственный счёт по файлам игры: 354 объекта, флаг поднят у 58,
/// снят у 296 (явным `False` у 282, умолчанием шаблона у 14 — `minecoal*`,
/// `minegold*`, `mineiron*` через `ref/refenv.prop:128` и восемь
/// `terrainmesh*` через `ref/refmountain.prop:105`). Из 296 у 241 актёр несёт
/// больше одного варианта — именно они разыгрывались зря.
#[test]
fn env_random_mesh_flag_census() {
    let Some(game) = game_dir() else { return };
    let dir = game.join("data").join("objects").join("env");
    let mut sids: Vec<String> = std::fs::read_dir(&dir)
        .expect("data/objects/env")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .and_then(|x| x.to_str())
                .is_some_and(|x| x.eq_ignore_ascii_case("prop"))
        })
        .filter_map(|p| p.file_stem().and_then(|s| s.to_str()).map(str::to_string))
        .collect();
    sids.sort();
    assert_eq!(sids.len(), 354, "в игре 354 объекта окружения");

    let (mut random, mut fixed, mut fixed_multi) = (0usize, 0usize, 0usize);
    for sid in &sids {
        // Число вариантов актёра — без оглядки на флаг.
        let prop = dir.join(format!("{sid}.prop"));
        let flat = importer::actor::flatten_prop_with_refurl(&game, &prop);
        let actor_name = importer::actor::get(&flat, "LODActorName")
            .unwrap_or(sid)
            .to_string();
        let actors_root = game.join("data").join("actors");
        let actor_path = importer::text::find_file(&actors_root, &actor_name, "actor")
            .unwrap_or_else(|| panic!("{sid}: нет актёра {actor_name}"));
        let text = std::fs::read_to_string(&actor_path).expect("актёр читается");
        let items = importer::actor::actor_items(&importer::actor::flatten(&text));
        let in_actor = items.len().max(1);

        // Флаг читается ТОЧНЫМ путём: `RandomMeshName` носят и дети
        // `autochildrenproperty` (`christmastree.prop`), суффиксный поиск
        // поймал бы чужой.
        let flag = flat
            .iter()
            .find(|(k, _)| k == "actorproperty.randommeshname")
            .is_some_and(|(_, v)| v.trim().eq_ignore_ascii_case("True"));

        let ours = importer::env_mesh_only_variants(&game, sid);
        if flag {
            assert_eq!(ours, in_actor, "{sid}: розыгрыш включён — все варианты");
            assert!(in_actor > 1, "{sid}: розыгрыш по одному варианту");
            random += 1;
        } else {
            assert_eq!(ours, 1, "{sid}: розыгрыш выключен, а вариантов {ours}");
            fixed += 1;
            if in_actor > 1 {
                fixed_multi += 1;
                // Меш не зависит от номера сочетания — разброса нет.
                let a = importer::load_env(&game, sid, 0)
                    .unwrap_or_else(|e| panic!("{sid}: {e:#}"))
                    .mesh_path;
                for v in [1usize, 3, 4097] {
                    let b = importer::load_env(&game, sid, v).unwrap().mesh_path;
                    assert_eq!(a, b, "{sid}: вариант {v} увёл меш");
                }
            }
        }
    }
    assert_eq!(random, 58, "объектов с RandomMeshName = True");
    assert_eq!(fixed, 296, "объектов с закреплённым мешем");
    assert_eq!(fixed_multi, 241, "из них делят актёра с соседями");
}
