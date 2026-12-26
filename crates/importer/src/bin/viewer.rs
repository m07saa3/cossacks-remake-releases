//! Viewer вехи M0: окно Bevy с анимированным юнитом из Steam-копии игрока.
//!
//! Запуск: `cargo run -p importer --bin viewer [sid] [папка игры]`
//! (по умолчанию sid = pikeman, папка ищется автоматически).
//!
//! Анимация — CPU-морф: позиции вершин интерполируются между соседними
//! кадрами и записываются в меш каждый тик. Управление: ЛКМ/ПКМ + движение
//! мыши — орбита, колесо — зум.

#![allow(clippy::type_complexity)]

use std::f32::consts::FRAC_PI_2;
use std::path::PathBuf;

use bevy::asset::RenderAssetUsages;
use bevy::image::{CompressedImageFormats, Image, ImageSampler, ImageType};
use bevy::input::mouse::{MouseMotion, MouseWheel};
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;

/// Загруженная модель (ресурс, кладётся до старта приложения).
#[derive(Resource)]
struct Model(importer::UnitModel);

/// Хэндл меша юнита, который мутируется каждый кадр.
#[derive(Resource)]
struct UnitMesh(Handle<Mesh>);

/// Состояние анимации: активный цикл и позиция внутри него.
/// Играется ОДИН цикл с зацикливанием внутри его диапазона — прогон всех
/// кадров подряд склеивал бы разные циклы (walk→attack→death) со скачками позы.
#[derive(Resource, Default)]
struct AnimState {
    cycle_idx: usize,
    /// Позиция в кадрах от начала цикла, [0, len).
    frame_pos: f32,
}

/// Диапазон кадров активного цикла: (start, len, имя).
fn current_cycle(m: &importer::UnitModel, idx: usize) -> (usize, usize, &str) {
    match m.cycles.get(idx) {
        Some(c) => (
            c.start as usize,
            (c.end as usize - c.start as usize) + 1,
            c.name.as_str(),
        ),
        // моделям без .aaf (здания и т.п.) — все кадры одним циклом
        None => (0, m.frame_count(), "все кадры"),
    }
}

/// Орбитальная камера вокруг цели.
#[derive(Resource)]
struct Orbit {
    yaw: f32,
    pitch: f32,
    dist: f32,
    target: Vec3,
}

impl Default for Orbit {
    fn default() -> Self {
        Self {
            yaw: 0.6,
            pitch: 0.35,
            dist: 7.0,
            target: Vec3::new(0.0, 1.4, 0.0),
        }
    }
}

fn main() -> anyhow::Result<()> {
    let sid = std::env::args().nth(1).unwrap_or_else(|| "pikeman".into());
    let explicit = std::env::args().nth(2).map(PathBuf::from);
    let game_dir = importer::find_game_dir(explicit.as_deref())?;
    println!("папка игры: {}", game_dir.display());
    let model = importer::load_unit(&game_dir, &sid)?;
    println!(
        "юнит {sid}: {} кадров, {} вершин, {} треугольников, {} циклов, текстура: {}",
        model.frame_count(),
        model.vertex_count(),
        model.indices.len() / 3,
        model.cycles.len(),
        model
            .texture_path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "нет".into()),
    );

    App::new()
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: "Cossacks Remake — viewer".into(),
                ..default()
            }),
            ..default()
        }))
        .insert_resource(Model(model))
        .insert_resource(AnimState::default())
        .insert_resource(Orbit::default())
        .insert_resource(ClearColor(Color::srgb(0.16, 0.17, 0.20)))
        .add_systems(Startup, setup)
        .add_systems(Update, (switch_cycle, animate, orbit_camera))
        .run();
    Ok(())
}

/// Пробел / стрелки ←→ — смена цикла анимации; имя цикла — в заголовке окна.
fn switch_cycle(
    keys: Res<ButtonInput<KeyCode>>,
    model: Res<Model>,
    mut state: ResMut<AnimState>,
    mut windows: Query<&mut Window>,
) {
    let n = model.0.cycles.len().max(1);
    let mut changed = false;
    if keys.just_pressed(KeyCode::Space) || keys.just_pressed(KeyCode::ArrowRight) {
        state.cycle_idx = (state.cycle_idx + 1) % n;
        changed = true;
    }
    if keys.just_pressed(KeyCode::ArrowLeft) {
        state.cycle_idx = (state.cycle_idx + n - 1) % n;
        changed = true;
    }
    if changed {
        state.frame_pos = 0.0;
    }
    // Заголовок обновляем и на первом кадре (changed=false, но имя ещё не выставлено).
    if let Ok(mut w) = windows.single_mut() {
        let (_, _, name) = current_cycle(&model.0, state.cycle_idx);
        let title = format!("Cossacks Remake — viewer [{name}] (Space/←→ — цикл)");
        if w.title != title {
            w.title = title;
        }
    }
}

fn setup(
    mut commands: Commands,
    model: Res<Model>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    let m = &model.0;

    // Меш кадра 0; usage MAIN_WORLD оставляем — позиции мутируются каждый тик.
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, m.frames[0].clone());
    mesh.insert_attribute(
        Mesh::ATTRIBUTE_NORMAL,
        importer::smooth_normals(&m.frames[0], &m.indices),
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, m.uvs.clone());
    mesh.insert_indices(Indices::U32(m.indices.clone()));
    let mesh_handle = meshes.add(mesh);
    commands.insert_resource(UnitMesh(mesh_handle.clone()));

    // Текстура: .dds лежит вне assets/, читаем байты и декодируем сами.
    let texture = m.texture_path.as_ref().and_then(|path| {
        let bytes = std::fs::read(path).ok()?;
        let image = Image::from_buffer(
            &bytes,
            ImageType::Extension("dds"),
            CompressedImageFormats::all(),
            true,
            ImageSampler::Default,
            RenderAssetUsages::RENDER_WORLD,
        )
        .map_err(|e| eprintln!("текстура {} не декодировалась: {e}", path.display()))
        .ok()?;
        Some(images.add(image))
    });

    let material = materials.add(StandardMaterial {
        base_color_texture: texture,
        perceptual_roughness: 0.9,
        metallic: 0.0,
        // юниты GSC рассчитаны на рендер без отсечения задних граней
        double_sided: true,
        cull_mode: None,
        ..default()
    });

    // Модель в координатах игры (z вверх) → поворот в Y-up Bevy.
    commands.spawn((
        Mesh3d(mesh_handle),
        MeshMaterial3d(material),
        Transform::from_rotation(Quat::from_rotation_x(-FRAC_PI_2)),
    ));

    // Земля.
    commands.spawn((
        Mesh3d(meshes.add(Plane3d::default().mesh().size(24.0, 24.0))),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::srgb(0.30, 0.34, 0.26),
            perceptual_roughness: 1.0,
            ..default()
        })),
    ));

    // Свет.
    commands.spawn((
        DirectionalLight {
            illuminance: 12_000.0,
            shadow_maps_enabled: true,
            ..default()
        },
        Transform::from_xyz(4.0, 8.0, 4.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));

    // Камера (позу выставит orbit_camera в первом же Update).
    commands.spawn((
        Camera3d::default(),
        Transform::from_xyz(5.0, 3.0, 5.0).looking_at(Vec3::new(0.0, 1.4, 0.0), Vec3::Y),
        AmbientLight {
            color: Color::WHITE,
            brightness: 300.0,
            ..default()
        },
    ));
}

/// CPU-морф: линейная интерполяция позиций между соседними кадрами
/// внутри активного цикла (замыкание конец→начало тоже интерполируется).
fn animate(
    time: Res<Time>,
    model: Res<Model>,
    unit_mesh: Res<UnitMesh>,
    mut state: ResMut<AnimState>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let m = &model.0;
    if m.frame_count() < 2 {
        return;
    }
    let (start, len, _) = current_cycle(m, state.cycle_idx);
    if len < 2 {
        return;
    }
    state.frame_pos = (state.frame_pos + time.delta_secs() * m.fps as f32) % len as f32;
    let local = state.frame_pos as usize;
    let i0 = start + local;
    let i1 = start + (local + 1) % len;
    let t = state.frame_pos.fract();

    let a = &m.frames[i0];
    let b = &m.frames[i1];
    let positions: Vec<[f32; 3]> = a
        .iter()
        .zip(b)
        .map(|(p, q)| {
            [
                p[0] + (q[0] - p[0]) * t,
                p[1] + (q[1] - p[1]) * t,
                p[2] + (q[2] - p[2]) * t,
            ]
        })
        .collect();

    if let Some(mut mesh) = meshes.get_mut(&unit_mesh.0) {
        mesh.insert_attribute(
            Mesh::ATTRIBUTE_NORMAL,
            importer::smooth_normals(&positions, &m.indices),
        );
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    }
}

/// Орбита мышью: зажатая кнопка — вращение, колесо — зум.
fn orbit_camera(
    buttons: Res<ButtonInput<MouseButton>>,
    mut motion: MessageReader<MouseMotion>,
    mut wheel: MessageReader<MouseWheel>,
    mut orbit: ResMut<Orbit>,
    mut camera: Query<&mut Transform, With<Camera3d>>,
) {
    let dragging = buttons.pressed(MouseButton::Left) || buttons.pressed(MouseButton::Right);
    for ev in motion.read() {
        if dragging {
            orbit.yaw -= ev.delta.x * 0.008;
            orbit.pitch = (orbit.pitch + ev.delta.y * 0.008).clamp(-1.5, 1.5);
        }
    }
    for ev in wheel.read() {
        orbit.dist = (orbit.dist * (1.0 - ev.y * 0.1)).clamp(1.5, 40.0);
    }
    let Ok(mut tf) = camera.single_mut() else {
        return;
    };
    let rot = Quat::from_euler(EulerRot::YXZ, orbit.yaw, -orbit.pitch, 0.0);
    let pos = orbit.target + rot * (Vec3::Z * orbit.dist);
    *tf = Transform::from_translation(pos).looking_at(orbit.target, Vec3::Y);
}
