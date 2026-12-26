//! Жизнь узлов здания между кадрами: анимированные дети под состоянием
//! стройки, леса недостроя и зеркало руин.
//!
//! Своих часов у руин здесь нет (кирпич N-R1-d2): стадию и снос ведёт ядро
//! тиками мира ([`sim::ruins`]), а [`sync_ruins`] лишь приводит сцену к его
//! срезу [`sim::World::ruins`].

use super::*;

/// Привести анимированных детей здания под его состояние
/// ([`detail::detail_state`], `construction-visual.md` §11).
///
/// - недострой ([`DetailState::Absent`]) — детей НЕТ как сущностей: в оригинале
///   `GameObjectAddNewChild` ещё не звался (§11.2), поэтому лопастям мельницы
///   нечего висеть в воздухе над недостроенным коньком (§11.5);
/// - кадр завершения ([`DetailState::Running`]) — дети создаются, тем же тиком,
///   что и финальный меш корпуса (порядок §11.2: корпус → ребёнок 0 → `anim`);
/// - разрушение ([`DetailState::Frozen`]) — дети прячутся и ЗАМИРАЮТ (снятие
///   `TXProgressChildrenBehaviour`, `ontagstates.inc:277-303`), а не сносятся.
///
/// Возвращает новый список детей (номер слота + сущность).
#[allow(clippy::too_many_arguments)] // ассеты Bevy передаются по одному
pub(super) fn reconcile_anim_details(
    commands: &mut Commands,
    res: &mut BuildingRes,
    entity: Entity,
    current: Option<Vec<(u8, Entity)>>,
    state: DetailState,
    slot_index: usize,
    class: u16,
    variation: u8,
    color: u8,
    prev_color: Option<u8>,
    world: &sim::World,
    game_dir: &GameDirRes,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<TintedMaterial>,
    images: &mut Assets<Image>,
) -> Option<Vec<(u8, Entity)>> {
    if variation > 0 {
        return current; // у сегментов стены анимированных детей нет
    }
    // Сколько детей должно жить: недострой — ноль, готовое и мёртвое — столько,
    // сколько моделей нашлось у класса (у `turmil` их нет вовсе, у `eurcoa` две).
    if detail::anim_child_count(state, detail::MAX_ANIM_CHILDREN) == 0 {
        for (_, e) in current.into_iter().flatten() {
            commands.entity(e).despawn();
        }
        return None;
    }
    if !state.animates() {
        // Смерть: снять «поведение» (компонент аниматора — кадр застывает на
        // текущем) и спрятать. Сам труп корпуса в тот же кадр заменяется
        // сущностью руины ([`sync_ruins`]), так что спрятанные дети уезжают
        // вместе с ним; правило держим здесь одно, чтобы оно не разъехалось.
        for (_, e) in current.iter().flatten() {
            commands
                .entity(*e)
                .remove::<AnimDetail>()
                .insert(Visibility::Hidden);
        }
        return current;
    }
    if let Some(current) = current {
        // Дети уже созданы (пустой список — моделей у класса нет, второй раз их
        // не ищем). Захват здания перекрашивает рекурсивно и их
        // (`misc.script:5074-5081`) — материал меняем только на смене цвета.
        if prev_color != Some(color) {
            for (index, e) in &current {
                let Some(a) = anim_child(res, class, *index, world, game_dir, meshes, images)
                else {
                    continue;
                };
                let m = tinted(res, materials, a.texture.clone(), a.surface, color);
                commands.entity(*e).insert(MeshMaterial3d(m));
            }
        }
        return Some(current);
    }
    let mut spawned = Vec::new();
    for index in 0..detail::anim_child_count(state, detail::MAX_ANIM_CHILDREN) {
        let Some(a) = anim_child(res, class, index, world, game_dir, meshes, images) else {
            continue; // модели такого слота у класса нет — это норма (§11.10 п. 1)
        };
        let material = tinted(res, materials, a.texture.clone(), a.surface, color);
        let clock = detail::LoopClock::new(slot_index, index, a.frames.len());
        let e = commands
            .spawn((
                GameEnt,
                ScaffoldEnt,
                AnimDetail {
                    frames: a.frames.clone(),
                    clock,
                },
                Mesh3d(a.frames[0].clone()),
                MeshMaterial3d(material),
                Transform::IDENTITY,
                Visibility::Inherited,
                ChildOf(entity),
            ))
            .id();
        spawned.push((index, e));
    }
    Some(spawned)
}

/// Анимированная деталь здания в сцене: меш подменяется покадрово. Снятие
/// компонента = снятие `TXProgressChildrenBehaviour` оригинала: кадр застывает.
#[derive(Component)]
pub struct AnimDetail {
    pub(super) frames: Vec<Handle<Mesh>>,
    pub(super) clock: detail::LoopClock,
}

/// Наземное пятно под зданием — фильтр запроса.
#[derive(Component)]
pub struct BuildingDecalEnt;

/// Прокрутка анимированных деталей зданий: цикл `idle` в режиме `aamLoop`
/// идёт по кругу с периодом кадра актёра (`Interval = 33` мс,
/// `refobj.actor:82`) — у лопастей мельницы это цикл за 8,217 с
/// (`eurmilanim.aaf:3`, `construction-visual.md` §11.9). Деталь без
/// компонента (снятая смертью здания) сюда не попадает и стоит замершей.
pub fn animate_building_details(
    time: Res<Time>,
    net: Option<Res<NetRes>>,
    host: Option<Res<crate::hostctl::HostGuard>>,
    mut q: Query<(&mut AnimDetail, &mut Mesh3d)>,
) {
    let delta_ns =
        crate::game::world_delta(time.delta(), net.as_deref(), host.as_deref()).as_nanos() as u64;
    for (mut a, mut mesh) in &mut q {
        let frames = a.frames.len();
        if frames == 0 {
            continue;
        }
        // В момент появления ещё не прошло времени жизни этой детали.
        let elapsed = if a.is_added() { 0 } else { delta_ns };
        let i = a.clock.advance(elapsed, frames);
        if mesh.0 != a.frames[i] {
            mesh.0 = a.frames[i].clone();
        }
    }
}

/// Привести леса под текущую стадию: нужны (`child` Some) — создать дочернюю
/// сущность или обновить её меш/материал; не нужны — снять. Возвращает
/// сущность лесов (None — их нет).
pub(super) fn reconcile_scaffold(
    commands: &mut Commands,
    building: Entity,
    current: Option<Entity>,
    child: &Option<(Handle<Mesh>, Handle<TintedMaterial>)>,
) -> Option<Entity> {
    match (current, child) {
        (Some(sc), Some((mesh, mat))) => {
            // Стадия могла смениться — переставим меш и материал.
            commands
                .entity(sc)
                .insert((Mesh3d(mesh.clone()), MeshMaterial3d(mat.clone())));
            Some(sc)
        }
        (Some(sc), None) => {
            commands.entity(sc).despawn();
            None
        }
        (None, Some((mesh, mat))) => {
            let sc = commands
                .spawn((
                    GameEnt,
                    ScaffoldEnt,
                    Mesh3d(mesh.clone()),
                    MeshMaterial3d(mat.clone()),
                    Transform::IDENTITY,
                    Visibility::Inherited,
                    ChildOf(building),
                ))
                .id();
            Some(sc)
        }
        (None, None) => None,
    }
}

/// Привести руины сцены к списку ядра ([`sim::World::ruins`]).
///
/// Сроков здесь нет: и стадия (`_death1` → `_death2`), и снос считаются в
/// ядре ТИКАМИ мира ([`sim::ruins`], кирпич N-R1-d). Иначе на паузе, на другой
/// скорости игры и после реджойна картинка разъедется с коллизией — обломки
/// держат клетки футпринта, и меш обязан меняться ровно тогда, когда меняется
/// занятость.
///
/// Стены и ворота руин не получают: вся ветка стадий смерти закрыта условием
/// `not bwall` (`settagstates.inc:32`), а сносятся они через `DelayDestroy`
/// (`ontagstates.inc:313-335`). Отдельной проверки здесь поэтому нет — ядро
/// таких записей просто не заводит.
#[allow(clippy::too_many_arguments)] // ассеты Bevy передаются по одному
pub(super) fn sync_ruins(
    commands: &mut Commands,
    res: &mut BuildingRes,
    world: &sim::World,
    game: &Game,
    game_dir: &GameDirRes,
    relief: &crate::scene::ReliefRes,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<TintedMaterial>,
    std_materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) {
    // Записи ядра больше нет — отработал `DeathStage2` (`deathstage2.inc:15`):
    // объект уничтожен, клетки маски свободны, сущность уходит следом.
    let mut i = 0;
    while i < res.ruins.len() {
        if world
            .ruins()
            .iter()
            .any(|r| ruin_key(r) == res.ruins[i].key)
        {
            i += 1;
            continue;
        }
        let gone = res.ruins.swap_remove(i);
        // Вместе с корпусом уезжают обломки и декаль (miscext2.script:2689).
        commands.entity(gone.entity).despawn();
    }
    for r in world.ruins() {
        let key = ruin_key(r);
        let k = match res.ruins.iter().position(|c| c.key == key) {
            Some(k) if res.ruins[k].stage == r.stage => continue,
            Some(k) => k,
            None => {
                let p = r.pos();
                let (bx, by) = (p.x.to_num::<f32>(), p.y.to_num::<f32>());
                let entity = commands
                    .spawn((
                        GameEnt,
                        BuildingEnt,
                        Transform::from_xyz(bx, relief.y(bx, by), by)
                            .with_rotation(building_rotation(world, r.class, RUIN_VARIATION)),
                        Visibility::Inherited,
                    ))
                    .id();
                // В оригинале смена мешей (ontagstates.inc:267–286) оставляет
                // тот же объект с пятном. Здесь старый корень со всеми детьми
                // удаляет sync_buildings. Восстанавливаем пятно один раз,
                // в том числе при первом входе уже на второй стадии.
                spawn_decal(
                    commands,
                    res,
                    entity,
                    r.class,
                    RUIN_VARIATION,
                    world,
                    game_dir,
                    meshes,
                    std_materials,
                    images,
                );
                res.ruins.push(Ruin {
                    key,
                    entity,
                    child: None,
                    stage: r.stage,
                });
                res.ruins.len() - 1
            }
        };
        res.ruins[k].stage = r.stage;
        // Руина держит цвет хозяина: у оригинала после смены меша на `_death*`
        // перекраска зовётся снова (`ontagstates.inc:287-307`), поэтому корпус
        // руин в цвете игрока, а обломки-ребёнок (`debris`, `tfDefault`) — нет.
        let color = game.color_of(r.owner);
        // При отсутствии меша сохраняем прежнюю стадию (или только декаль).
        let Some((body, mat, child)) =
            ruin_assets(res, world, game_dir, meshes, materials, images, r, color)
        else {
            continue;
        };
        let entity = res.ruins[k].entity;
        commands
            .entity(entity)
            .insert((Mesh3d(body), MeshMaterial3d(mat)));
        res.ruins[k].child = reconcile_scaffold(commands, entity, res.ruins[k].child, &child);
    }
}

/// Меш, материал и довесок-обломки для стадии руины `r.stage`. None — актёр
/// класса такого `_death*` не даёт. Декаль остаётся на корне независимо от меша.
#[allow(clippy::too_many_arguments)] // ассеты Bevy передаются по одному
fn ruin_assets(
    res: &mut BuildingRes,
    world: &sim::World,
    game_dir: &GameDirRes,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<TintedMaterial>,
    images: &mut Assets<Image>,
    r: &sim::Ruin,
    color: u8,
) -> Option<RuinVisual> {
    let class = world.building_classes.get(r.class as usize);
    let want_child = construct::has_child(
        class.is_some_and(sim::BuildingClass::is_wall),
        class.is_some_and(|c| c.bgate),
    );
    let sa = stage_model(
        res,
        r.class,
        RUIN_VARIATION,
        importer::BuildStage::Ruin(r.stage),
        want_child,
        world,
        game_dir,
        meshes,
        images,
    )?;
    let material = tinted(
        res,
        materials,
        sa.body.texture.clone(),
        sa.body.surface,
        color,
    );
    // Перекраска рекурсивна (`misc.script:5074-5081`): довесок получает тот же
    // цвет, но свою маску — у обломков (`tfDefault`) она опущена.
    let child = sa.child.as_ref().map(|c| {
        let m = tinted(res, materials, c.texture.clone(), c.surface, color);
        (c.mesh.clone(), m)
    });
    Some((sa.body.mesh.clone(), material, child))
}
