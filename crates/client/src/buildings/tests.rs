//! Тесты рендера зданий: разворот призрака и корпуса, меш по классу кнопки,
//! декаль, ворота анимированных детей, стадии стройки и вердикт призрака.

use super::*;
use sim::building::{BuildingClass, Footprint};
use sim::map::Map;

mod ruins;

#[test]
fn preview_on_snapped_draw_point_moves_children_only_once() {
    let mut map = Map::open(16, 16);
    map.set_height(5, 4, sim::Fx::from_num(4));
    let hf = std::sync::Arc::new(crate::render::water::HeightField::from_map(&map));
    let terrain = crate::camera::Terrain::new(hf.clone(), hf.range());
    let child = Vec3::new(0., 1., 0.);
    for (x, h) in [(4.75, 3.), (5., 4.), (6., 0.), (4.75, 3.)] {
        let p = V2::new(sim::Fx::from_num(x), sim::Fx::from_num(4));
        let anchor = preview_anchor(p, &terrain);
        assert_eq!(anchor, Vec3::new(x, h, 4.));
        assert_eq!(
            Transform::from_translation(anchor).transform_point(child).y,
            h + 1.
        );
    }
}

/// Текст модуля для сторожей ниже: после дробления N-T2 он лежит в
/// подмодулях, поэтому здесь их СКЛЕЙКА. `parts.rs` идёт последним нарочно —
/// сторож тела `spawn_decal` режет текст до следующей `fn`, а эта функция в
/// своём модуле последняя.
const SRC: &str = concat!(
    include_str!("mod.rs"),
    "\n",
    include_str!("sync.rs"),
    "\n",
    include_str!("lifecycle.rs"),
    "\n",
    include_str!("mesh.rs"),
    "\n",
    include_str!("ghost.rs"),
    "\n",
    include_str!("wall.rs"),
    "\n",
    include_str!("parts.rs"),
);

/// Мир с одним классом здания и заданным `DefaultRollAngle`.
fn world_with_roll(roll: i32) -> sim::World {
    let mut cls = BuildingClass::simple("auscen", 1000, Footprint::rect(3, 3));
    cls.roll_deg = roll;
    sim::World::new(1, Map::open(64, 64), Vec::new()).with_building_classes(vec![cls])
}

/// Р1 спеки и чек-лист §12 п. 1: призрак разворачивается ТЕМ ЖЕ углом, что
/// построенное здание, потому что у оригинала это буквально один и тот же
/// объект (`player.script:202-207`; угол — `DefaultRollAngle` его `.prop`,
/// путь призрака его нигде не переписывает).
#[test]
fn ghost_takes_the_same_roll_as_the_placed_building() {
    let w = world_with_roll(45); // auscen
    let placed = building_rotation(&w, 0, 0);
    assert!(
        placed.angle_between(Quat::IDENTITY) > 0.1,
        "ратуша с DefaultRollAngle 45 обязана быть развёрнута"
    );
    assert_ne!(
        placed,
        building_rotation(&world_with_roll(0), 0, 0),
        "разворот обязан зависеть от DefaultRollAngle класса"
    );
    // …и призрак берёт именно его, а не Quat::IDENTITY (баг владельца
    // «другой угол» был ровно здесь).
    let src = SRC;
    assert!(
        src.contains("let rot = building_rotation(world, plan.ghost_class, 0);"),
        "призрак обязан считать разворот тем же building_rotation"
    );
}

/// Круг 2 N-C21 (находка судьи): МОДЕЛЬ призрака берётся классом КНОПКИ, а
/// не тем классом, который заложит клик. У оригинала объект призрака
/// создан один раз по `sid` кнопки (`eventunitcontrol.inc:472, 490`), а
/// ветка шахты (`miscext2.script:1098-1133`) его только двигает и красит —
/// подмена `sid := gc_basename_mineiron` живёт исключительно в
/// `onmousedown.inc:229-231`, уже после нажатия мыши. Меши шахт разные
/// (`eurgol.osm` 82 092 Б, `euriro.osm` 104 596 Б, `eurcoa.osm` 122 652 Б),
/// поэтому расхождение было бы видно на экране.
///
/// Само правило «команде — подменённый класс, призраку — кнопочный»
/// проверяется в [`client::logic::buildplace`]; здесь — что рисующая
/// сторона кормит `model`/`building_rotation`/пул именно `ghost_class`.
#[test]
fn ghost_mesh_is_taken_by_the_button_class() {
    // Текст нормализуем: в репозитории `core.autocrlf = true` и нет
    // `.gitattributes`, поэтому после `git checkout`/`git revert`/свежего
    // клона этот файл ляжет с CRLF — и многострочные образцы ниже
    // перестали бы находиться, а негативная проверка молча стала бы
    // пустой (сторож перестал бы сторожить ровно в момент отката).
    let src = SRC.replace("\r\n", "\n");
    for call in [
        "        plan.ghost_class,\n        0,\n        world,", // model(...)
        "let rot = building_rotation(world, plan.ghost_class, 0);",
        "if class != plan.ghost_class {",
        "res.preview.ghost = Some((plan.ghost_class, e));",
    ] {
        assert!(
            src.contains(call),
            "призрак обязан рисоваться ghost_class: {call}"
        );
    }
    assert!(
        !src.contains("        plan.class,\n        0,\n        world,"),
        "модель призрака по классу команды — это и есть найденный судьёй баг"
    );
}

/// Находка судьи N-C5 (`build-ghost.md` §Р5): у призрака постановки
/// ДОЛЖНА быть та же наземная декаль, что у поставленного здания —
/// `Initial` объекта заводит её и для расы `misc`, которой принадлежит
/// призрак (`b/initial.inc:118-126`). И берётся она ТЕМ ЖЕ путём, что у
/// здания ([`decal_assets`]): материал общий, полупрозрачность призрака на
/// брусчатку не переносится (эффект `blink` до декали не доходит — она не
/// дочерний объект, а отдельная сущность движка, `unit.script:7068`).
#[test]
fn ghost_carries_the_same_ground_decal_as_the_building() {
    // `.replace("\r\n", "\n")` — по той же причине, что у соседа выше:
    // `core.autocrlf = true` и `.gitattributes` в репозитории нет, поэтому
    // после `git revert` или свежего клона файл ляжет с CRLF, образец
    // `"\n/// "` не найдётся, `split` вернёт ВЕСЬ файл одним куском — и
    // сторож молча перестанет сторожить (проверки ниже станут
    // тавтологией: искомые строки в полном файле есть всегда).
    let src = SRC.replace("\r\n", "\n");
    let ghost = src
        .split("fn spawn_ghost_attachments(")
        .nth(1)
        .expect("довески призрака на месте")
        .split("\n/// ")
        .next()
        .expect("тело функции");
    assert!(
        ghost.contains("decal_assets(res, class, world, game_dir, meshes, std_materials, images)"),
        "призрак обязан брать декаль тем же путём, что и здание (§Р5)"
    );
    assert!(
        ghost.contains("BuildingDecalEnt"),
        "декаль призрака — та же сущность декали здания"
    );
    // …и материал у неё общий с построенным зданием, а не призрачный.
    let decal = ghost
        .split("BuildingDecalEnt")
        .nth(1)
        .expect("спаун декали");
    let head: String = decal.lines().take(8).collect::<Vec<_>>().join("\n");
    assert!(
        head.contains("MeshMaterial3d(d.material.clone())"),
        "материал декали — из `decal_assets`, а не `ghost_material`"
    );
}

/// Промах владельца «у строящейся мельницы лопасти висят в воздухе»
/// (`construction-visual.md` §11.13): анимированные дети рождаются ТОЛЬКО
/// через [`reconcile_anim_details`], который спрашивает решение у чистой
/// [`client::logic::detail::detail_state`]. В пути создания здания
/// (`spawn_decal`, бывший `spawn_attachments`) спауна `AnimDetail` быть не
/// должно — там он и стоял.
#[test]
fn anim_children_are_born_only_through_the_gate() {
    // Нормализация переводов строки — та же ловушка CRLF, что у соседей
    // выше: без неё образец разбора не найдётся на свежем клоне
    // (`core.autocrlf = true`, `.gitattributes` в репозитории нет),
    // `split` вернёт весь файл, и тест упадёт на ровном месте.
    let src = SRC.replace("\r\n", "\n");
    let decal = src
        .split("fn spawn_decal(")
        .nth(1)
        .expect("функция декали на месте")
        .split("\nfn ")
        .next()
        .expect("тело функции");
    assert!(
        !decal.contains("AnimDetail"),
        "декаль живёт с рождения объекта, лопасти — нет (§11.2)"
    );
    assert!(
        src.contains("let anim_state = detail::detail_state(true, b.built);"),
        "состояние детей обязано считаться по `bbuilt` живого здания"
    );
    assert!(
        src.contains("detail::detail_state(false, slot.built)"),
        "смерть обязана проходить через то же правило (§11.6)"
    );
    // …и решение о числе детей берётся у ядра правила, а не пишется числом.
    assert!(
        src.contains("for index in 0..detail::anim_child_count(state, detail::MAX_ANIM_CHILDREN)"),
        "спаун детей обязан быть заперт `anim_child_count`"
    );
}

#[test]
fn anim_child_keeps_exact_frame_until_next_delta() {
    use std::time::Duration;
    let mut app = App::new();
    app.insert_resource(Time::<()>::default())
        .add_systems(Update, animate_building_details);
    let mut meshes = Assets::<Mesh>::default();
    let frames: Vec<_> = (0..3).map(|_| meshes.add(Cuboid::default())).collect();
    let child = app
        .world_mut()
        .spawn((
            AnimDetail {
                frames: frames.clone(),
                clock: default(),
            },
            Mesh3d(frames[0].clone()),
        ))
        .id();
    // building-anim §3.3: ровно 33 мс оставляют единицу в накопителе.
    // Первые 100 мс предшествуют появлению детали.
    for (ms, frame) in [(100, 0), (33, 0), (0, 0), (33, 2), (34, 0), (33, 1)] {
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(ms));
        app.update();
        assert_eq!(
            app.world().get::<Mesh3d>(child).unwrap().0,
            frames[frame],
            "{ms} ms"
        );
    }
    app.world_mut().entity_mut(child).remove::<AnimDetail>();
    app.update();
    assert_eq!(app.world().get::<Mesh3d>(child).unwrap().0, frames[1]);
}

#[test]
fn anim_child_scales_with_match_rate_and_freezes_on_solo_pause() {
    use std::time::Duration;
    for (rate, expected, resumed) in [(14, 2, 4), (20, 3, 6), (28, 4, 8)] {
        let mut app = App::new();
        let mut net = NetRes::for_test_world(sim::World::new(1, Map::open(8, 8), vec![]));
        net.test_set_tick_rate(rate);
        app.insert_resource(net)
            .init_resource::<Time>()
            .add_systems(Update, animate_building_details);
        crate::hostctl::tests::install(&mut app, crate::hostctl::HostMode::Solo);
        let mut meshes = Assets::<Mesh>::default();
        let frames: Vec<_> = (0..10).map(|_| meshes.add(Cuboid::default())).collect();
        let child = app
            .world_mut()
            .spawn((
                AnimDetail {
                    frames: frames.clone(),
                    clock: default(),
                },
                Mesh3d(frames[0].clone()),
            ))
            .id();
        app.update();
        for (paused, ms, frame) in [
            (false, 100, expected),
            (true, 1000, expected),
            (false, 100, resumed),
        ] {
            app.world()
                .resource::<crate::hostctl::HostGuard>()
                .0
                .set_paused(paused);
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(Duration::from_millis(ms));
            app.update();
            assert_eq!(
                app.world().get::<Mesh3d>(child).unwrap().0,
                frames[frame],
                "{rate} Hz, paused={paused}"
            );
        }
    }
}

/// Стадия недостроя выбирается ТОЛЬКО чистым правилом
/// ([`client::logic::construct::body_stage`]).
///
/// Ловушка, ради которой этот тест написан: у импортёра есть похожая
/// функция `BuildStage::stage(progress, wall)`, но она возвращает
/// СКРИПТОВЫЙ номер меша (у стены `1 + s/3`, то есть 1 или 2), а
/// `BuildStage::Under` хранит ИНДЕКС (суффикс = индекс + 1). Подставить её
/// результат в `Under` — значит попросить у стены несуществующие
/// `<actor>2`/`<actor>3` (`world-effects.md` §8 п. 2).
#[test]
fn stage_choice_goes_through_the_pure_rule() {
    let src = SRC;
    // Имя ловушки собираем на лету: иначе тест найдёт собственный литерал.
    let trap = format!("importer::BuildStage::{}(", "stage");
    assert!(
        !src.contains(&trap),
        "стадия выбирается construct::body_stage, а не 1-based функцией импортёра"
    );
    assert!(
        src.contains("construct::body_stage(b.build_progress.to_num::<f32>(), b.built, is_wall)"),
        "правило обязано получать прогресс-храповик ядра и признак стены"
    );
    // Признаки берутся у КЛАССА (`bwall`/`bgate`), а не по номеру вариации:
    // от `bwall` зависит число стадий, от `bgate` — наличие лесов.
    assert!(
        src.contains("let is_wall = class.is_some_and(sim::BuildingClass::is_wall);")
            && src.contains("let gate = class.filter(|c| c.bgate);"),
        "стена и ворота определяются флагами класса (ontagstates.inc:247, 253)"
    );
    assert!(
        src.contains("construct::has_child(is_wall, gate.is_some())"),
        "леса просим ровно по правилу ontagstates.inc:253"
    );
    // Стадии стены лежат у ВАРИАЦИИ (`eurswa_01` → `eurswa_v11`), поэтому
    // и кэш, и импорт обязаны знать её номер.
    assert!(
        src.contains("res.stage_models.get(&(class, variation, stage))"),
        "кэш стадий обязан ключеваться вариацией — у изломов разные актёры"
    );
    // Стадия и срок руины — из ЯДРА (кирпич N-R1-d2): по тем же тикам
    // освобождаются клетки футпринта, а часов клиента у руин нет вовсе.
    assert!(
        src.contains("for r in world.ruins()") && src.contains("stage: r.stage"),
        "стадия обломков обязана читаться из среза sim::World::ruins"
    );
    // Имена собираем на лету — иначе тест найдёт собственные литералы.
    for trap in [
        format!("ruin_{}_secs", "life"),
        format!("ruin_{}_secs", "stage"),
    ] {
        assert!(
            !src.contains(&trap),
            "{trap}: своих сроков руин у клиента нет — их считает sim::ruins"
        );
    }
}

/// N-R1-d2: номер стадии из ядра ложится в имя меша один в один —
/// [`sim::ruins::STAGE_RUBBLE_0`] это `_death1`, `STAGE_RUBBLE_1` —
/// `_death2` (`building.inc/ontagstates.inc:269-274`). Шов между ядром и
/// импортёром больше нигде не проверяется: сдвинь нумерацию на единицу —
/// и обломки молча станут не той стадией.
#[test]
fn core_ruin_stage_maps_to_the_death_mesh() {
    for (stage, want) in [
        (sim::ruins::STAGE_RUBBLE_0, "eurcen_death1.mesh"),
        (sim::ruins::STAGE_RUBBLE_1, "eurcen_death2.mesh"),
    ] {
        assert_eq!(
            construct::body_mesh_name("eurcen", importer::BuildStage::Ruin(stage)),
            want
        );
    }
}

/// Допущение [`RUIN_VARIATION`]: стена и ворота руин не оставляют, поэтому
/// вариация корпуса обломков всегда 0 (`wallvariation` бывает только у
/// них). `bwall` у ворот тоже True — обе ветки стоят под одним `case`
/// (`unit.script:2258-2283`), и `sim::ruins::total_ticks` даёт им 0.
#[test]
fn walls_and_gates_leave_no_ruin_at_all() {
    let mut wall = BuildingClass::simple("eurswa", 1000, Footprint::rect(1, 1));
    wall.bwall = true;
    let mut gate = BuildingClass::simple("eursga", 1000, Footprint::rect(1, 1));
    gate.bwall = true;
    gate.bgate = true;
    let house = BuildingClass::simple("auscen", 1000, Footprint::rect(3, 3));
    let w = sim::World::new(1, Map::open(64, 64), Vec::new())
        .with_building_classes(vec![wall, gate, house]);
    assert_eq!(sim::ruins::total_ticks(&w, 0, true), 0, "стена");
    assert_eq!(sim::ruins::total_ticks(&w, 1, true), 0, "ворота");
    assert!(sim::ruins::total_ticks(&w, 2, true) > 0, "обычное здание");
}

/// Почему ключ зеркала ([`ruin_key`]) вообще имеет право быть ключом:
/// пока руина лежит, её клетки заняты, и второе здание того же класса на
/// тот же якорь не встанет — двух записей с одной парой не бывает.
#[test]
fn a_live_ruin_holds_its_anchor_so_the_key_is_unique() {
    let mut w = sim::World::new(1, Map::open(64, 64), Vec::new()).with_building_classes(vec![
        BuildingClass::simple("auscen", 1000, Footprint::rect(3, 3)),
    ]);
    w.set_nation(0, 0);
    let spot = Map::tile_center(10, 10);
    let id = w.place_building(0, 0, spot).expect("ратуша встала");
    w.damage_building(id, 1_000_000);
    assert_eq!(w.ruins().len(), 1);
    assert!(
        w.place_building(0, 0, spot).is_err(),
        "клетки под обломками заняты — второй руины с тем же ключом не будет"
    );
}

/// Зеркало руин ищет запись ядра по [`ruin_key`] — значит ключ обязан
/// пережить `DeathStage1`: у перехода меняются `stage` и `until`, а класс
/// и якорь остаются. Сменился бы ключ — сущность обломков пересоздавалась
/// бы на каждой стадии (мигание и потеря детей).
#[test]
fn ruin_key_survives_the_stage_change() {
    let mut w = sim::World::new(1, Map::open(64, 64), Vec::new()).with_building_classes(vec![
        BuildingClass::simple("auscen", 1000, Footprint::rect(3, 3)),
    ]);
    w.set_nation(0, 0);
    let id = w
        .place_building(0, 0, Map::tile_center(10, 10))
        .expect("ратуша встала");
    w.damage_building(id, 1_000_000);
    let born = w.ruins().first().cloned().expect("руина заведена");
    assert_eq!(
        born.stage,
        sim::ruins::STAGE_RUBBLE_0,
        "готовое — с _death1"
    );
    let key = ruin_key(&born);
    // Догоняем отложенный переход: часов у клиента нет, срок — в тиках.
    for _ in 0..=sim::ruins::STAGE_0_TICKS {
        w.step(&[]);
    }
    let next = w.ruins().first().cloned().expect("руина ещё лежит");
    assert_eq!(next.stage, sim::ruins::STAGE_RUBBLE_1, "DeathStage1 прошёл");
    assert_eq!(ruin_key(&next), key, "ключ зеркала обязан быть тем же");
    // …а к концу второй стадии запись исчезает — вместе с ней уходит и
    // сущность сцены ([`sync_ruins`]).
    for _ in 0..=sim::ruins::STAGE_1_TICKS {
        w.step(&[]);
    }
    assert!(w.ruins().is_empty(), "DeathStage2 снёс обломки");
}

/// Числа §8: полный цикл альфы 1.3125 с, ключи `max → min → max`.
/// Тонов `cr/cg/cb` в коде нет вовсе — их читает только ветка
/// `bUseColor = True`, которой из GUI никто не ходит.
#[test]
fn blink_keys_match_the_script() {
    assert_eq!(blink_range(true), (0.35, 0.5)); // unit.script:6694-6695
    assert_eq!(blink_range(false), (0.45, 0.5)); // unit.script:6705-6706
    assert!((2.0 * BLINK_HALF_SECS - 1.3125).abs() < 1e-6, "период §8");
    let (amin, amax) = blink_range(true);
    assert!((blink_alpha(0.0, amin, amax) - 0.5).abs() < 1e-6);
    assert!((blink_alpha(BLINK_HALF_SECS, amin, amax) - 0.35).abs() < 1e-6);
    assert!((blink_alpha(2.0 * BLINK_HALF_SECS, amin, amax) - 0.5).abs() < 1e-6);
    // …и ни на каком времени не выходит за ключи
    for k in 0..64 {
        let a = blink_alpha(k as f32 * 0.05, amin, amax);
        assert!((0.35..=0.5).contains(&a), "альфа вне ключей: {a}");
    }
}

/// §10.6: «нельзя» — это КРАСНЫЙ СВЕТ на сохранённой текстуре
/// (`Emission[0..2] = (0.8,0,0)/(0.6,0,0)/(0.8,0,0)`), а не заливка и не
/// зелёный «можно». В режиме «можно» эмиссии нет вовсе (`UseEmission =
/// False`, `unit.script:6696`).
#[test]
fn deny_is_red_light_only() {
    assert_eq!(ghost_emissive(true, 0.0), Vec3::ZERO);
    assert_eq!(ghost_emissive(true, 3.7), Vec3::ZERO);
    for k in 0..64 {
        let e = ghost_emissive(false, k as f32 * 0.05);
        assert!((0.6..=0.8).contains(&e.x), "красный вне ключей: {}", e.x);
        assert_eq!((e.y, e.z), (0.0, 0.0), "зелёного и синего у запрета нет");
    }
    assert!((ghost_emissive(false, 0.0).x - 0.8).abs() < 1e-6);
    assert!((ghost_emissive(false, BLINK_HALF_SECS).x - 0.6).abs() < 1e-6);
}

/// Чек-лист `build-panel-availability.md` §9.6: цвет призрака не зависит от
/// банка ресурсов. Пустой карман — отказ на ВХОДЕ в режим
/// (`eventunitcontrol.inc:483`), а `_misc_CanPlaceBuilding` про деньги не
/// знает вовсе (misc.script:4638-5060) — краснеет только место.
#[test]
fn ghost_verdict_ignores_the_bank() {
    let mut cls = BuildingClass::simple("eurcen", 1000, Footprint::rect(3, 3));
    cls.price = [1_000, 0, 0, 0, 0, 0];
    let mut w = sim::World::new(1, Map::open(64, 64), Vec::new()).with_building_classes(vec![cls]);
    w.set_nation(0, 0);
    let free = Map::tile_center(10, 10);
    w.set_resources(0, [10_000; sim::class::NUM_RESOURCES]);
    assert!(place_ok(&w, 0, 0, free), "богатому на пустом месте — можно");
    w.set_resources(0, [0; sim::class::NUM_RESOURCES]);
    assert!(
        place_ok(&w, 0, 0, free),
        "нищему на том же месте призрак не краснеет"
    );
    assert!(
        w.can_place_building(0, 0, free).is_err(),
        "предикат КОМАНДЫ при этом отказывает — деньги проверяет он"
    );
    // …а занятое место краснеет при любом кармане.
    w.set_resources(0, [10_000; sim::class::NUM_RESOURCES]);
    w.place_building(0, 0, free).expect("ратуша поставлена");
    assert!(!place_ok(&w, 0, 0, free), "поверх здания строить нельзя");
}

#[test]
fn gate_world_box_matches_render_rotation() {
    use client::logic::pick::{gate_local_box, gate_world_box};
    for sid in ["eursga", "russga", "tursga", "ukrwga"] {
        for variant in 14..=17 {
            let local = gate_local_box(sid, variant).unwrap();
            let bounds = gate_world_box(sid, variant).unwrap();
            let rot = wall_variation_rotation(variant);
            let mut min = Vec3::MAX;
            let mut max = Vec3::MIN;
            for x in [local.min.0, local.max.0] {
                for y in [local.min.1, local.max.1] {
                    for z in [local.min.2, local.max.2] {
                        let point = rot * Vec3::new(x, y, z);
                        min = min.min(point);
                        max = max.max(point);
                    }
                }
            }
            assert!(min.distance(Vec3::from(bounds.min)) < 1e-5);
            assert!(max.distance(Vec3::from(bounds.max)) < 1e-5);
        }
    }
}
