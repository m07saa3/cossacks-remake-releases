//! Синхронизация сцены со списком зданий мира: постановка, смена стадии
//! стройки, туман, снос в руины — одна система на кадр.

use super::*;

/// Синхронизация сцены со списком зданий мира: постановка, смена стадии
/// стройки (`docs/spec/world-effects.md` §3.1), снос в руины (§3.2).
#[allow(clippy::too_many_arguments)] // рендер-системе нужны все эти ресурсы
pub fn sync_buildings(
    mut commands: Commands,
    net: Option<Res<NetRes>>,
    game: Res<Game>,
    game_dir: Res<GameDirRes>,
    fow: Res<FowRes>,
    relief: Res<crate::scene::ReliefRes>,
    mut res: ResMut<BuildingRes>,
    mut fx: ResMut<crate::worldfx::WorldFxRes>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<TintedMaterial>>,
    mut std_materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut mats: Query<&mut MeshMaterial3d<TintedMaterial>, With<BuildingEnt>>,
) {
    let Some(net) = net else {
        return;
    };
    let Some(world) = net.world() else {
        return;
    };
    // Руины — отдельный список ядра со своими тиками: зеркалим его до слотов,
    // чтобы обломки умершего в этом кадре здания встали в тот же кадр.
    sync_ruins(
        &mut commands,
        &mut res,
        world,
        &game,
        &game_dir,
        &relief,
        &mut meshes,
        &mut materials,
        &mut std_materials,
        &mut images,
    );

    let n = world.buildings.len();
    if res.ents.len() < n {
        res.ents.resize_with(n, || None);
    }
    for i in 0..res.ents.len() {
        let b = world.buildings.get(i).filter(|b| b.alive);
        // Слот опустел или занят другим зданием — родить руину и снести сущность.
        let died = res.ents[i]
            .as_ref()
            .is_some_and(|slot| b.is_none_or(|b| b.generation != slot.generation));
        if died {
            let slot = res.ents[i].take().expect("died проверил Some");
            // §11.6: при разрушении анимированные дети ПРЯЧУТСЯ и замирают —
            // сначала снимается поведение, крутящее их кадры, потом видимость.
            reconcile_anim_details(
                &mut commands,
                &mut res,
                slot.entity,
                slot.anims.clone(),
                detail::detail_state(false, slot.built),
                i,
                slot.class,
                slot.variation,
                slot.color,
                Some(slot.color),
                world,
                &game_dir,
                &mut meshes,
                &mut materials,
                &mut images,
            );
            // Взрыв обломков (§3.3): три гейта оригинала считает
            // [`client::logic::worldfx::explodes`], точки рождения — маска
            // здания, высота — АВТОРСКИЙ `CustomBoundingAABB` его `.prop`
            // (`unit.script:11436-11438` — габарит объекта, не меша).
            //
            // `game.gate_finished` тут кадровый и посчитан `game::pump` по той
            // же копии мира, которую эта система сейчас читает: `pump` стои́т
            // выше в цепочке кадра (`main.rs`), а копия меняется раз в тик.
            // Пометка едет счётчиком `World::gate_events`, поэтому пропуск
            // тиков каналом мира её больше не теряет (кирпич N-C55).
            //
            // Гейт тумана — на рождении, а не на кадре: одноразовый эффект
            // некому прятать задним числом, а здание, умершее в неразведанной
            // темноте, обломков давать не должно (конвенция
            // [`crate::projectiles`], там та же проверка стоит на кадре).
            let usage = world
                .building_classes
                .get(slot.class as usize)
                .map_or(0, |c| c.usage);
            if client::logic::worldfx::explodes(
                slot.built,
                slot.progress,
                usage,
                game.gate_finished,
            ) && fow.shows_world(slot.pos.0, slot.pos.1)
            {
                let sid = world
                    .building_classes
                    .get(slot.class as usize)
                    .map(|c| c.sid.as_str())
                    .unwrap_or_default();
                let aabb_h = fx.aabb_height(slot.class, sid, &game_dir);
                let cells: Vec<(i16, i16)> = world
                    .building_classes
                    .get(slot.class as usize)
                    .map(|c| c.footprint.cells.clone())
                    .unwrap_or_default();
                crate::worldfx::spawn_building_death(
                    &mut commands,
                    &mut fx,
                    crate::worldfx::DeathCtx {
                        relief: &relief,
                        started: game.world_time,
                        pos: slot.pos,
                        cells: &cells,
                        aabb_h,
                        map_w: world.map.width() as f32,
                        map_h: world.map.height() as f32,
                        seed: client::logic::worldfx::debris_seed(sim::BuildingId {
                            index: i as u32,
                            generation: slot.generation,
                        }),
                    },
                    &mut meshes,
                    &mut std_materials,
                );
            }
            // Обломки на этом месте уже стоят: их родило зеркало
            // [`sync_ruins`] по записи ядра, заведённой в тик смерти
            // (`sim::ruins::spawn`). Слот сцены здесь только сносится.
            //
            // ОТСТУПЛЕНИЕ ОТ ОРИГИНАЛА (наблюдаемо неотличимое). В оригинале
            // разрушенное здание живёт дальше тем же объектом: детей ≥1 он
            // ПРЯЧЕТ (`ontagstates.inc:299-303`), а сносит их только вместе с
            // собой в `DeathStage2` (`b/deathstage2.inc:15`). У нас труп
            // корпуса заменяется отдельной сущностью руины ([`sync_ruins`]),
            // поэтому спрятанные и замороженные дети уезжают каскадным
            // despawn'ом здесь же. На экране разницы нет: к этому кадру они уже
            // невидимы и не анимируются, а руина их и в оригинале не показывает.
            commands.entity(slot.entity).despawn();
        }

        let Some(b) = b else {
            continue;
        };
        // Туман здание НЕ ПРЯЧЕТ: у оригинала объект под пеленой рисуется и
        // тень отбрасывает всегда (в шейдерах здания нет ни одного слагаемого
        // FOW — `data/shaders/obj/build.pvl.smx3.id7.frag`), а чернит его
        // ПОВЕРХНОСТЬ тумана поверх сцены (`SetFOWElevation`,
        // `docs/spec/fog-of-war.md` §6.2). У нас это пелена на самом материале
        // ([`crate::render::TeamTint`]), поэтому силуэт и тень на кромке
        // обзора не переключаются скачком, а гаснут вместе с землёй под ними.
        // Своё здание в темноте не пропадает по той же причине, по какой не
        // пропадает в оригинале: достроенное здание САМО источник обзора
        // (`crate::fow::update`), и над ним всегда светло.
        let p = b.pos();
        let (bx, by) = (p.x.to_num::<f32>(), p.y.to_num::<f32>());
        // Целевая визуальная стадия — чистое правило клиента
        // ([`client::logic::construct`]): готовое → меш без суффикса, недострой
        // → `floor(progress*4)`, у СТЕНЫ и ворот стадий две (`1 + s/3`,
        // `ontagstates.inc:247-248`). Признаки берём у КЛАССА, а не по
        // `variation`: `bwall` решает число стадий, `bgate` — наличие лесов.
        let class = world.building_classes.get(b.class as usize);
        let is_wall = class.is_some_and(sim::BuildingClass::is_wall);
        let gate = class.filter(|c| c.bgate);
        // Та же вариация, что и у прохода (world/buildings.rs:330–337).
        let variation = if b.variation == 0 {
            gate.map_or(0, |c| c.gate_variation)
        } else {
            b.variation
        };
        let want_stage = construct::body_stage(b.build_progress.to_num::<f32>(), b.built, is_wall);
        let Some((body, child)) = stage_assets(
            &mut res,
            b.class,
            variation,
            want_stage,
            construct::has_child(is_wall, gate.is_some()),
            world,
            &game_dir,
            &mut meshes,
            &mut images,
        ) else {
            continue;
        };
        let rot = building_rotation(world, b.class, variation);
        // Цвет владельца (`gMap.players[owner].color`): смена владельца —
        // захват здания — меняет материал на следующем же кадре, как
        // `_misc_ChangePlayer` → `AddObjToPlayerCounters` → перекраска
        // (`miscext.script:914-919`, `unit.script:3859-3860`).
        let color = game.color_of(b.owner);
        let material = tinted(
            &mut res,
            &mut materials,
            body.texture.clone(),
            body.surface,
            color,
        );
        // Перекраска рекурсивна (`misc.script:5074-5081`): довесок получает тот
        // же цвет, но свою маску — у лесов и обломков она опущена.
        let child = child.map(|c| {
            let m = tinted(
                &mut res,
                &mut materials,
                c.texture.clone(),
                c.surface,
                color,
            );
            (c.mesh, m)
        });
        // Состояние анимированных детей — чистое правило клиента
        // ([`client::logic::detail`]): у недостроя их нет вовсе, у готового они
        // есть и крутятся. `take` нужен, чтобы отдать список детей в
        // реконсиляцию по значению и при этом занять `res` под кэш ассетов.
        let anim_state = detail::detail_state(true, b.built);
        let previous = res.ents[i].take();
        let try_buoy = previous.as_ref().is_none_or(|s| !s.built && b.built);
        let mut slot = match previous {
            Some(mut slot) => {
                let entity = slot.entity;
                if let Some(door) = &mut slot.door {
                    door.update(
                        &mut commands,
                        &mut res,
                        &mut materials,
                        b.gate_open,
                        (world.tick as f64 + f64::from(game.alpha)) * 1000.0
                            / f64::from(sim::TICK_RATE),
                        (slot.color != color).then_some(color),
                    );
                }
                let stage_changed = slot.stage != want_stage;
                if stage_changed {
                    commands.entity(entity).insert(Mesh3d(body.mesh.clone()));
                }
                if stage_changed || slot.color != color {
                    if let Ok(mut m) = mats.get_mut(entity) {
                        if m.0 != material {
                            m.0 = material.clone();
                        }
                    }
                }
                // Леса: держим у недостроя, снимаем у готового, переставляем
                // на смене стадии.
                let scaffold = reconcile_scaffold(&mut commands, entity, slot.scaffold, &child);
                // Анимированные дети: рождаются в кадр завершения стройки.
                let anims = reconcile_anim_details(
                    &mut commands,
                    &mut res,
                    entity,
                    slot.anims,
                    anim_state,
                    i,
                    b.class,
                    variation,
                    color,
                    Some(slot.color),
                    world,
                    &game_dir,
                    &mut meshes,
                    &mut materials,
                    &mut images,
                );
                Slot {
                    generation: b.generation,
                    entity,
                    color,
                    stage: want_stage,
                    scaffold,
                    anims,
                    door: slot.door,
                    buoy: slot.buoy,
                    class: b.class,
                    variation,
                    built: b.built,
                    progress: b.build_progress.to_num::<f32>(),
                    pos: (bx, by),
                }
            }
            None => {
                let entity = commands
                    .spawn((
                        GameEnt,
                        BuildingEnt,
                        BuildingRef(sim::BuildingId {
                            index: i as u32,
                            generation: b.generation,
                        }),
                        Mesh3d(body.mesh.clone()),
                        MeshMaterial3d(material),
                        // Здание сидит НА земле: `AutoOffset = True` +
                        // `OffsetCollideOption = ocoTerrain`
                        // (`ref/refbuilding.prop:292-293`). Землю под собой
                        // оригинал НЕ выравнивает (`terrain-relief.md` §3.8),
                        // а перепад по маске держит порог постановки
                        // `cHeightDelta = 0.275` (`misc.script:4645`).
                        Transform::from_xyz(bx, relief.y(bx, by), by).with_rotation(rot),
                        Visibility::Inherited,
                    ))
                    .id();
                let scaffold = reconcile_scaffold(&mut commands, entity, None, &child);
                // Створки появляются уже на строительстве, независимо от anim/anim2.
                let door = gate.and_then(|c| {
                    door::spawn(
                        &mut commands,
                        &mut res,
                        &mut meshes,
                        &mut images,
                        &mut materials,
                        game_dir.0.as_deref()?,
                        world.map_options().winter(),
                        entity,
                        rot,
                        body.scale,
                        &c.sid,
                        variation,
                        color,
                        b.gate_open,
                    )
                });
                // Декаль — с рождения объекта (`b/initial.inc:197-205`,
                // else-ветка для зданий игрока; :118-126 — ветка расы misc),
                // анимированные дети — только если здание УЖЕ готово (стартовая
                // раскладка, редактор, сценарий: §11.10 п. 2).
                spawn_decal(
                    &mut commands,
                    &mut res,
                    entity,
                    b.class,
                    variation,
                    world,
                    &game_dir,
                    &mut meshes,
                    &mut std_materials,
                    &mut images,
                );
                let anims = reconcile_anim_details(
                    &mut commands,
                    &mut res,
                    entity,
                    None,
                    anim_state,
                    i,
                    b.class,
                    variation,
                    color,
                    None,
                    world,
                    &game_dir,
                    &mut meshes,
                    &mut materials,
                    &mut images,
                );
                Slot {
                    generation: b.generation,
                    entity,
                    color,
                    stage: want_stage,
                    scaffold,
                    anims,
                    door,
                    buoy: None,
                    class: b.class,
                    variation,
                    built: b.built,
                    progress: b.build_progress.to_num::<f32>(),
                    pos: (bx, by),
                }
            }
        };
        if class.is_some_and(|c| c.usage == sim::building::USAGE_PORT) {
            let now =
                (world.tick as f64 + f64::from(game.alpha)) * 1000.0 / f64::from(sim::TICK_RATE);
            if let Some(buoy) = &mut slot.buoy {
                buoy.update(&mut commands, &mut res, &mut materials, b, color, now);
            } else if try_buoy {
                slot.buoy = buoy::spawn(
                    &mut commands,
                    &mut res,
                    &mut meshes,
                    &mut images,
                    &mut materials,
                    &game_dir,
                    world,
                    b,
                    slot.entity,
                    Transform::from_xyz(bx, relief.y(bx, by), by).with_rotation(rot),
                    color,
                    now,
                );
            }
        }
        res.ents[i] = Some(slot);
    }
}
