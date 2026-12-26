//! Куски здания и их ассеты: материал с мастью, стадии стройки, довески-дети,
//! анимированные детали и наземная декаль под корпусом.

use super::*;

/// Материал корпуса/довеска из кэша по диффузке, цвету, маске и свету.
pub(super) fn tinted(
    res: &mut BuildingRes,
    materials: &mut Assets<TintedMaterial>,
    texture: Option<Handle<Image>>,
    surface: BuildingSurface,
    color: u8,
) -> Handle<TintedMaterial> {
    let key = TintKey {
        texture: texture.as_ref().map(|h| h.id()),
        color,
        surface,
    };
    if let Some(h) = res.mats.get(&key) {
        return h.clone();
    }
    let h = materials.add(TintedMaterial {
        base: building_material(texture),
        extension: surface.tint(color),
    });
    res.mats.insert(key, h.clone());
    h
}

/// Ассеты для целевой стадии: готовое здание — кэш готовых моделей,
/// недострой/руины — стадийный меш + леса/обломки. При отсутствии стадийного
/// меша (у части зданий его нет) — откат на готовый меш.
///
/// `want_child` — решение [`construct::has_child`]: у стены авточайлда нет
/// вовсе, у ворот ветка лесов отключена по `bgate` (`ontagstates.inc:253`).
#[allow(clippy::too_many_arguments)] // ассеты Bevy передаются по одному
pub(super) fn stage_assets(
    res: &mut BuildingRes,
    class: u16,
    variation: u8,
    stage: importer::BuildStage,
    want_child: bool,
    world: &sim::World,
    game_dir: &GameDirRes,
    meshes: &mut Assets<Mesh>,
    images: &mut Assets<Image>,
) -> Option<(BuildingAssets, Option<ChildAssets>)> {
    if stage == importer::BuildStage::Finished {
        let body = model(res, class, variation, world, game_dir, meshes, images)?;
        // Достроенное здание ребёнка НЕ прячет: он получает меш `<actor>a.mesh`
        // и материал `detail` (`ontagstates.inc:117-127`).
        let child = want_child
            .then(|| detail_child(res, class, world, game_dir, meshes, images))
            .flatten();
        return Some((body, child));
    }
    match stage_model(
        res, class, variation, stage, want_child, world, game_dir, meshes, images,
    ) {
        Some(sa) => Some((sa.body, sa.child)),
        // Стадийного меша нет — рисуем готовый (лучше «дом сразу», чем ничего).
        // Так живут ворота: `eurswa_gate.actor` перечисляет один меш без стадий.
        None => model(res, class, variation, world, game_dir, meshes, images).map(|b| (b, None)),
    }
}

/// Ассеты стадии недостроя/руины: из кэша либо импорт корпуса + довеска.
#[allow(clippy::too_many_arguments)] // ассеты Bevy передаются по одному
pub(super) fn stage_model(
    res: &mut BuildingRes,
    class: u16,
    variation: u8,
    stage: importer::BuildStage,
    want_child: bool,
    world: &sim::World,
    game_dir: &GameDirRes,
    meshes: &mut Assets<Mesh>,
    images: &mut Assets<Image>,
) -> Option<StageAssets> {
    if let Some(cached) = res.stage_models.get(&(class, variation, stage)) {
        return cached.clone();
    }
    let built = build_stage_model(
        class, variation, stage, want_child, world, game_dir, meshes, images,
    );
    res.stage_models
        .insert((class, variation, stage), built.clone());
    built
}

/// Импорт корпуса стадии и его довеска-лесов/обломков из копии игры.
///
/// Стена и ворота приезжают в ядро одним классом (`eurswa`), а на диске это
/// отдельный объект на каждый излом (`eurswa_01.prop` … `_17.prop`) со своим
/// `LODActorName`. Стадию поэтому ищем у ВАРИАЦИИ — там она и лежит
/// (`eurswa_v1.actor`: `eurswa_v1`, `eurswa_v11`, `eurswa_v12`), а на голый sid
/// откатываемся, только если файла вариации нет.
#[allow(clippy::too_many_arguments)] // ассеты Bevy передаются по одному
pub(super) fn build_stage_model(
    class: u16,
    variation: u8,
    stage: importer::BuildStage,
    want_child: bool,
    world: &sim::World,
    game_dir: &GameDirRes,
    meshes: &mut Assets<Mesh>,
    images: &mut Assets<Image>,
) -> Option<StageAssets> {
    let base = &world.building_classes.get(class as usize)?.sid;
    let dir = game_dir.0.as_deref()?;
    let winter = world.map_options().winter();
    warm::build_now_stage(
        dir, base, variation, stage, want_child, winter, meshes, images,
    )
}

/// Детализация ДОСТРОЕННОГО здания (`<actor>a.mesh` + материал `detail`) из
/// кэша либо импортом. Есть не у всех зданий — тогда None.
pub(super) fn detail_child(
    res: &mut BuildingRes,
    class: u16,
    world: &sim::World,
    game_dir: &GameDirRes,
    meshes: &mut Assets<Mesh>,
    images: &mut Assets<Image>,
) -> Option<ChildAssets> {
    if let Some(cached) = res.details.get(&class) {
        return cached.clone();
    }
    let built = build_detail_child(class, world, game_dir, meshes, images);
    res.details.insert(class, built.clone());
    built
}

pub(super) fn build_detail_child(
    class: u16,
    world: &sim::World,
    game_dir: &GameDirRes,
    meshes: &mut Assets<Mesh>,
    images: &mut Assets<Image>,
) -> Option<ChildAssets> {
    let sid = &world.building_classes.get(class as usize)?.sid;
    let dir = game_dir.0.as_deref()?;
    warm::build_now_detail(dir, sid, world.map_options().winter(), meshes, images)
}

/// Анимированная деталь `<actor>anim`/`anim2` из кэша либо импортом.
pub(super) fn anim_child(
    res: &mut BuildingRes,
    class: u16,
    index: u8,
    world: &sim::World,
    game_dir: &GameDirRes,
    meshes: &mut Assets<Mesh>,
    images: &mut Assets<Image>,
) -> Option<AnimAssets> {
    if let Some(cached) = res.anims.get(&(class, index)) {
        return cached.clone();
    }
    let built = build_anim_child(class, index, world, game_dir, meshes, images);
    res.anims.insert((class, index), built.clone());
    built
}

pub(super) fn build_anim_child(
    class: u16,
    index: u8,
    world: &sim::World,
    game_dir: &GameDirRes,
    meshes: &mut Assets<Mesh>,
    images: &mut Assets<Image>,
) -> Option<AnimAssets> {
    let sid = &world.building_classes.get(class as usize)?.sid;
    let dir = game_dir.0.as_deref()?;
    warm::build_now_anim(
        dir,
        sid,
        index,
        world.map_options().winter(),
        meshes,
        images,
    )
}

/// Декаль класса из кэша либо импортом (`objcustom.cfg` + `decals.mat`).
pub(super) fn decal_assets(
    res: &mut BuildingRes,
    class: u16,
    world: &sim::World,
    game_dir: &GameDirRes,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> Option<DecalAssets> {
    if let Some(cached) = res.decals.get(&class) {
        return cached.clone();
    }
    let built = build_decal(class, world, game_dir, meshes, materials, images);
    res.decals.insert(class, built.clone());
    built
}

pub(super) fn build_decal(
    class: u16,
    world: &sim::World,
    game_dir: &GameDirRes,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> Option<DecalAssets> {
    let sid = &world.building_classes.get(class as usize)?.sid;
    let dir = game_dir.0.as_deref()?;
    let winter = world.map_options().winter();
    warm::build_now_decal(dir, sid, winter, meshes, images, materials)
}

/// Высота квада декали над землёй, тайлы. Земля лежит на 0, внешнее кольцо
/// воронки залежи — на 0.0095 тайла (`nature-deposits.md` §4.3), поэтому
/// подъём должен быть МЕНЬШЕ него: иначе пятно шахты перекроет ободок ямы,
/// на которой она стоит.
pub(super) const DECAL_LIFT: f32 = 0.004;

/// Квад декали в плоскости XZ. UV растянуты `texscalefix = 1.3` со сдвигом
/// −0.15 (`unit.script:7076-7083`): картинка занимает центральные `size/1.3`
/// тайла, а поля квада приходятся на прозрачный край текстуры.
pub(crate) fn decal_mesh(size: f32) -> Mesh {
    let h = size / 2.0;
    let f = importer::decal::TEX_SCALE_FIX;
    let (u0, u1) = (-(f - 1.0) / 2.0, 1.0 + (f - 1.0) / 2.0);
    let positions = vec![
        [-h, DECAL_LIFT, -h],
        [h, DECAL_LIFT, -h],
        [h, DECAL_LIFT, h],
        [-h, DECAL_LIFT, h],
    ];
    let uvs = vec![[u0, u0], [u1, u0], [u1, u1], [u0, u1]];
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 1.0, 0.0]; 4]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_indices(Indices::U32(vec![0, 3, 2, 0, 2, 1]));
    mesh
}

/// Декаль — наземное пятно под зданием. Она живёт столько же, сколько сама
/// постройка: `_unit_AddDecoration` зовётся в `Initial`
/// (`b/initial.inc:197-205` — else-ветка зданий игрока; :118-126 — только
/// раса misc), то есть при СОЗДАНИИ объекта, и
/// действительно видна уже под фундаментом. Анимированные дети сюда НЕ входят —
/// у них свой момент рождения ([`reconcile_anim_details`]).
#[allow(clippy::too_many_arguments)] // ассеты Bevy передаются по одному
pub(super) fn spawn_decal(
    commands: &mut Commands,
    res: &mut BuildingRes,
    entity: Entity,
    class: u16,
    variation: u8,
    world: &sim::World,
    game_dir: &GameDirRes,
    meshes: &mut Assets<Mesh>,
    std_materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) {
    if variation > 0 {
        return; // у сегментов стены декали нет
    }
    if let Some(d) = decal_assets(res, class, world, game_dir, meshes, std_materials, images) {
        commands.spawn((
            GameEnt,
            BuildingDecalEnt,
            Mesh3d(d.mesh.clone()),
            MeshMaterial3d(d.material.clone()),
            Transform::from_xyz(d.offset.x, 0.0, d.offset.y)
                .with_rotation(Quat::from_rotation_y(d.angle)),
            Visibility::Inherited,
            NotShadowCaster,
            ChildOf(entity),
        ));
    }
}
