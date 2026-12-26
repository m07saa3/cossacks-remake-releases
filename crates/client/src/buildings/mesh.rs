//! Меш и материал здания: разворот из `DefaultRollAngle`, видимость по
//! туману, чтение `.osm`/`.dds` из копии игрока и печение меша.

use super::*;

/// Разворот здания при спауне из `DefaultRollAngle` его класса
/// (`docs/spec/object-direction.md` §3.1, §6.1: базис тот же, что у юнитов —
/// `yaw = yaw_from_dir(direction)`). Здание в оригинале НИКОГДА не крутится,
/// угол — чистая функция класса (auscen 45°, engcen 135°, bavcen 225°,
/// porcen 315°).
///
/// Сегмент стены и ворот (`variation > 0`) приезжает в справочник ядра одним
/// sid (`eurswa`), а каждый излом ломаной — отдельный `eurswa_NN.prop` со своим
/// `DefaultRollAngle`. Поэтому угол сегмента задаёт ВАРИАЦИЯ экземпляра
/// ([`sim::building::wall_variation_roll`], `docs/spec/object-direction.md`
/// §3.4): 0/90/180/270 у стен, ±45 у ворот. Без этого стены-«повороты» стоят
/// одинаково развёрнутыми, и ломаная не смыкается по силуэту.
pub(super) fn building_rotation(world: &sim::World, class: u16, variation: u8) -> Quat {
    if variation > 0 {
        return wall_variation_rotation(variation);
    }
    let Some(bc) = world.building_classes.get(class as usize) else {
        return Quat::IDENTITY;
    };
    let d = bc.direction();
    let yaw = client::logic::yaw_from_dir(d.x.to_num::<f32>(), d.y.to_num::<f32>());
    Quat::from_rotation_y(yaw + MESH_YAW_OFFSET)
}

/// Базовый разворот меша ЗДАНИЯ относительно логического угла — единственная
/// величина §6.1 спеки `object-direction.md`, которая из скриптов не выводится
/// («куда смотрит сам меш при угле 0»). Спека предписывает закрыть её ОДНИМ
/// общим сдвигом, кратным 90°, и снять его замером.
///
/// Замер: `aushou` (`DefaultRollAngle = 135`) на нашем кадре стоял к камере
/// глухими стенами, а на кадре оригинала (`obs.32.unsel.png`,
/// `_p1.house.orig.png`) — фасадом с лестницей и аркой, вогнутым углом «V» к
/// зрителю. Оба силуэта симметричны относительно экранной вертикали, то есть
/// ошибка кратна 180°, а не ±90°. Отсюда π.
///
/// Почему сдвиг вообще есть: `vat::to_bevy` композирует конвертацию осей с
/// разворотом на 180°, выверенным ПО ЮНИТАМ (модели GSC смотрят в −Y игры).
/// У зданий «перёд» меша лежит по другой оси, и композиция даёт лишние 180°.
pub const MESH_YAW_OFFSET: f32 = std::f32::consts::PI;

/// Разворот сегмента стены/ворот по его вариации: меши изломов делит один
/// актёр (`eurswa_turn`, `eurswa_v1`), а угол задаёт `DefaultRollAngle`
/// вариации ([`sim::building::wall_variation_roll`]).
pub(super) fn wall_variation_rotation(variation: u8) -> Quat {
    let d = sim::rotate::dir_from_roll(sim::building::wall_variation_roll(variation));
    let yaw = client::logic::yaw_from_dir(d.x.to_num::<f32>(), d.y.to_num::<f32>());
    Quat::from_rotation_y(yaw + MESH_YAW_OFFSET)
}

/// Ассеты класса зданий: из кэша либо импорт из копии игры.
pub(super) fn model(
    res: &mut BuildingRes,
    class: u16,
    variation: u8,
    world: &sim::World,
    game_dir: &GameDirRes,
    meshes: &mut Assets<Mesh>,
    images: &mut Assets<Image>,
) -> Option<BuildingAssets> {
    if let Some(cached) = res.models.get(&(class, variation)) {
        return cached.clone();
    }
    // Замер N-P2: загрузка модели идёт СИНХРОННО в кадре, на первом появлении
    // класса или вариации (а вариация меняется ещё и по стадиям стройки).
    let t0 = std::time::Instant::now();
    let built = build_model(class, variation, world, game_dir, meshes, images);
    crate::perfprobe::charge_building(t0.elapsed());
    res.models.insert((class, variation), built.clone());
    built
}

pub(super) fn build_model(
    class: u16,
    variation: u8,
    world: &sim::World,
    game_dir: &GameDirRes,
    meshes: &mut Assets<Mesh>,
    images: &mut Assets<Image>,
) -> Option<BuildingAssets> {
    let base = &world.building_classes.get(class as usize)?.sid;
    let dir = game_dir.0.as_deref()?;
    // Разбор и заливка — общий код с прогревом (N-P21, `warm`): у загрузки в
    // кадре и у фонового прогрева не может разъехаться поведение.
    warm::build_now_model(
        dir,
        base,
        variation,
        world.map_options().winter(),
        meshes,
        images,
    )
}

/// Меш здания в осях Bevy: `to_bevy` × `DefaultScale` объекта, сглаженные
/// нормали. Масштаб у каждого здания свой (`aushou` 0.5044, `eurmil` 0.43,
/// сегмент стены 0.33333) и приезжает из `.prop` вместе с моделью —
/// `docs/spec/model-scale.md` §4.3.
pub(super) fn model_mesh(model: &importer::UnitModel) -> Mesh {
    let scale = model.scale.xyz;
    let positions: Vec<[f32; 3]> = model
        .frames
        .first()
        .map(|frame| frame.iter().map(|p| to_world(*p, scale)).collect())
        .unwrap_or_default();
    let normals = importer::smooth_normals(&positions, &model.indices);
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, model.uvs.clone());
    mesh.insert_indices(Indices::U32(model.indices.clone()));
    mesh
}

/// Декод `.dds` БЕЗ доступа к хранилищу — половина работы, которую прогрев
/// N-P21 делает вне потока кадра (`warm`). Синхронный путь зовёт её же.
pub(super) fn decode_texture(path: &std::path::Path, label: &str) -> Option<Image> {
    let bytes = std::fs::read(path)
        .map_err(|e| {
            warn!(
                "здание {label}: текстура {} не читается: {e}",
                path.display()
            )
        })
        .ok()?;
    Image::from_buffer(
        &bytes,
        ImageType::Extension("dds"),
        CompressedImageFormats::all(),
        true,
        ImageSampler::Default,
        RenderAssetUsages::RENDER_WORLD,
    )
    .map_err(|e| {
        warn!(
            "здание {label}: текстура {} не декодируется: {e}",
            path.display()
        )
    })
    .ok()
}

/// Материал здания: диффузка как есть, без тонировки (туман бинарный — тонировать
/// нечего). Модели GSC — без отсечения задних граней.
pub(super) fn building_material(texture: Option<Handle<Image>>) -> StandardMaterial {
    StandardMaterial {
        base_color: Color::WHITE,
        base_color_texture: texture,
        perceptual_roughness: 1.0,
        metallic: 0.0,
        double_sided: true,
        cull_mode: None,
        ..default()
    }
}
