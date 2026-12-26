//! N-C116 и N-C117. Семплер и координаты стыков проверяются отдельно.
use super::*;
use bevy::{
    camera::RenderTarget,
    render::{
        render_resource::{TextureFormat, TextureUsages},
        view::screenshot::{save_to_disk, Screenshot, ScreenshotCaptured},
    },
};
use std::{fs, time::Duration};

fn assert_sampling(image: &Image) {
    let ImageSampler::Descriptor(d) = &image.sampler else {
        panic!("для alpha.bmp назначен семплер по умолчанию");
    };
    assert_eq!(image.texture_descriptor.mip_level_count, 1);
    assert_eq!(d.mag_filter, ImageFilterMode::Nearest);
    assert_eq!(d.min_filter, ImageFilterMode::Nearest);
    assert_eq!(d.mipmap_filter, ImageFilterMode::Nearest);
    assert_eq!(d.address_mode_u, ImageAddressMode::Repeat);
    assert_eq!(d.address_mode_v, ImageAddressMode::Repeat);
}

// N-C117 §3.2. Порядок внутреннего блока 4×4 по исходному номеру,
// независимо от mask_cell и от порядка вызовов emit_cell.
fn atlas_origin(m: u8, variant: u8) -> (u32, u32) {
    let index = [0u32, 2, 1, 3, 8, 10, 9, 11, 4, 6, 5, 7, 12, 14, 13, 15][m as usize];
    (index / 4 + 4 * u32::from(variant), index % 4)
}

fn corners(m: u8) -> [usize; 4] {
    [8, 4, 2, 1].map(|bit| usize::from(m & bit != 0))
}

#[test]
fn mask_uv_tracks_world_vertices_across_all_upper_layers_and_pits() {
    let emit = |n, mask| {
        let mut p = MeshParts::default();
        emit_cell(
            &mut p,
            7.,
            12.,
            n,
            ([0.25, 0.5], [0.5, 0.25]),
            mask,
            &|_, _| 0.,
            &|_, _| [0., 1., 0.],
        );
        p
    };
    for n in [1, PIT_SUBDIV] {
        let base = emit(n, None);
        assert!(base.uvs2.is_empty());
        assert_eq!(base.uvs.len(), (n * n * 4) as usize);
        for m in 1..15 {
            let c = corners(m);
            let (layers, count) = cell_layers(c, &[0, 1]);
            assert_eq!(&layers[..count], &[0, 1]);
            for v in 0..2 {
                let (col, row) = atlas_origin(m, v);
                let top = emit(n, Some(mask_uv(c, layers[1], v)));
                assert_eq!(top.uvs, base.uvs);
                assert_eq!(top.positions, base.positions);
                assert_eq!(top.uvs2.len(), top.positions.len());
                for ([x, _, z], uv) in top.positions.iter().zip(top.uvs2) {
                    let expected = [
                        (col as f32 + 1. - (x - 7.)) / 8.,
                        (row as f32 + 1. - (z - 12.)) / 4.,
                    ];
                    assert_eq!(uv, expected, "code={m}, v={v}, n={n}, pos=({x},{z})");
                }
            }
        }
    }
}

#[test]
fn loaded_ground_mask_preserves_intensity_and_sampler() {
    // Однопиксельный BMP24, у B, G и R разные значения.
    let mut bmp = [0u8; 58];
    bmp[..2].copy_from_slice(b"BM");
    for (offset, value) in [
        (2, 58),
        (10, 54),
        (14, 40),
        (18, 1),
        (22, 1),
        (26, 1),
        (28, 24),
    ] {
        bmp[offset] = value;
    }
    bmp[54..57].copy_from_slice(&[17, 51, 123]);
    let root = std::env::temp_dir().join(format!("ground-atlas-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let dir = root.join("data/terrain/tiles/textures");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("alpha.bmp"), bmp).unwrap();
    let loaded = ground_mask_atlas(&root);
    fs::remove_dir_all(root).unwrap();
    let image = loaded.expect("открыть alpha.bmp");
    assert_sampling(&image);
    assert_eq!(image.data.unwrap(), [255, 255, 255, 123]);
}

fn render_masks(width: u32, height: u32, filename: &str, setup: impl FnOnce(&mut World)) -> Image {
    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: None,
                exit_condition: bevy::window::ExitCondition::DontExit,
                ..default()
            })
            .disable::<bevy::log::LogPlugin>()
            .disable::<bevy::winit::WinitPlugin>()
            .disable::<bevy::audio::AudioPlugin>(),
    );
    while app.plugins_state() == bevy::app::PluginsState::Adding {
        bevy::tasks::tick_global_task_pools_on_main_thread();
    }
    app.finish();
    app.cleanup();
    let world = app.world_mut();
    let mut canvas = Image::new_target_texture(width, height, TextureFormat::Rgba8UnormSrgb, None);
    canvas.texture_descriptor.usage |= TextureUsages::COPY_SRC;
    let mut images = world.resource_mut::<Assets<Image>>();
    let target = images.add(canvas);
    world.spawn((
        Camera2d,
        Camera {
            clear_color: ClearColorConfig::Custom(Color::BLACK),
            ..default()
        },
        Msaa::Off,
        RenderTarget::Image(target.clone().into()),
    ));
    setup(world);
    for _ in 0..60 {
        app.update();
        std::thread::sleep(Duration::from_millis(10));
    }
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../asset-cache/reference");
    fs::create_dir_all(&out).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    app.world_mut()
        .spawn(Screenshot::image(target))
        .observe(save_to_disk(out.join(filename)))
        .observe(move |ev: On<ScreenshotCaptured>| tx.send(ev.image.clone()).unwrap());
    let start = std::time::Instant::now();
    loop {
        app.update();
        if let Ok(image) = rx.try_recv() {
            return image;
        }
        assert!(start.elapsed() < Duration::from_secs(30));
    }
}

/// Одна клетка без геометрии и освещения. Слева эталон по центрам пикселей,
/// в середине семплер из ground_mask_atlas, справа линейный контроль.
#[test]
#[ignore = "нужны GPU и оригинальный alpha.bmp, запускать отдельно"]
fn gpu_ground_mask_samples_the_same_seam_at_three_scales() {
    let dir = importer::find_game_dir(None).unwrap();
    let src = importer::terrain::alpha_atlas(&dir).unwrap();
    let mask = ground_mask_atlas(&dir).unwrap();
    assert_sampling(&mask);
    let mut linear = mask.clone();
    linear.sampler = ImageSampler::linear();
    // Берём один и тот же участок клетки (1, 0). Нечётная сторона исключает
    // попадание центра пикселя точно между текселями при любом масштабе.
    const SIDE: u32 = 63;
    let rect = Rect::new(64., 0., 64. + SIDE as f32, SIDE as f32);
    let rows = [(0, SIDE), (64, 40), (104, 160)];
    let result = render_masks(480, 264, "_nc116.filter.png", |world| {
        let mut images = world.resource_mut::<Assets<Image>>();
        let atlas = [images.add(mask), images.add(linear)];
        for (top, size) in rows {
            let mut pixels = Vec::new();
            let texel = |n| (2 * n + 1) * SIDE / (2 * size);
            for y in 0..size {
                for x in 0..size {
                    let i = (texel(y) * src.width + 64 + texel(x)) as usize;
                    pixels.extend_from_slice(&[255, 255, 255, src.rgba[i * 4]]);
                }
            }
            let mut expected = Image::new(
                bevy::render::render_resource::Extent3d {
                    width: size,
                    height: size,
                    depth_or_array_layers: 1,
                },
                bevy::render::render_resource::TextureDimension::D2,
                pixels,
                TextureFormat::Rgba8Unorm,
                bevy::asset::RenderAssetUsages::RENDER_WORLD,
            );
            expected.sampler = ImageSampler::nearest();
            let expected = world.resource_mut::<Assets<Image>>().add(expected);
            let y = 132. - top as f32 - size as f32 * 0.5;
            let offset = (size % 2) as f32 * 0.5;
            world.spawn((
                Sprite::from_image(expected),
                Transform::from_xyz(-160. + offset, y, 0.),
            ));
            for (column, image) in atlas.iter().enumerate() {
                world.spawn((
                    Sprite {
                        image: image.clone(),
                        rect: Some(rect),
                        custom_size: Some(Vec2::splat(size as f32)),
                        ..default()
                    },
                    Transform::from_xyz(column as f32 * 160. + offset, y, 0.),
                ));
            }
        }
    });
    for (top, size) in rows {
        let mut delta = [0; 2];
        let mut extrema = (255, 0);
        for y in top..top + size {
            let left = 80 - size / 2;
            for x in left..left + size {
                let sample = |x| result.get_color_at(x, y).unwrap().to_srgba().to_u8_array()[0];
                let v = sample(x);
                extrema = (extrema.0.min(v), extrema.1.max(v));
                delta[0] += u32::from(sample(x + 160) != v);
                delta[1] += u32::from(sample(x + 320) != v);
            }
        }
        println!("{size}: range={extrema:?}, nearest/linear={delta:?}");
        assert!(extrema.0 < 10 && extrema.1 > 245);
        assert_eq!(delta[0], 0);
        if size != SIDE {
            assert!(delta[1] > size);
        } else {
            assert_eq!(delta[1], 0);
        }
    }
}

/// В каждой из трёх колонок 28 верхних масок в масштабе 1:1.
/// Нижний ряд — две версии m=8 при 2:1 и три проверки границы U,V=1.
/// Слева прямое чтение палитры, затем UV1 клиента и прежняя раскладка.
#[test]
#[ignore = "нужны GPU и оригинальный alpha.bmp, запускать отдельно"]
fn gpu_ground_mask_checks_orientation_and_atlas_edges() {
    let dir = importer::find_game_dir(None).unwrap();
    let bmp = fs::read(dir.join("data/terrain/tiles/textures/alpha.bmp")).unwrap();
    let word = |i: usize| u32::from_le_bytes(bmp[i..i + 4].try_into().unwrap());
    assert_eq!((word(14), word(18), word(22), bmp[28]), (40, 512, 256, 8));
    let alpha = |x: u32, y: u32| {
        let pos = word(10) + (255 - y % 256) * 512 + x % 512;
        bmp[54 + bmp[pos as usize] as usize * 4 + 2]
    };
    let mask = ground_mask_atlas(&dir).unwrap();
    assert_sampling(&mask);
    let result = render_masks(1536, 384, "_nc117.grid.png", |world| {
        let mut pixels = vec![255; 512 * 384 * 4];
        let image = world.resource_mut::<Assets<Image>>().add(mask);
        let mut draw = |x: u32, y: u32, side: u32, start: Vec2, end: Vec2, column: f32| {
            world.spawn((
                Sprite {
                    image: image.clone(),
                    rect: Some(Rect::from_corners(start, end)),
                    flip_x: start.x > end.x,
                    flip_y: start.y > end.y,
                    custom_size: Some(Vec2::splat(side as f32)),
                    ..default()
                },
                Transform::from_xyz(
                    column * 512. + x as f32 + side as f32 / 2. - 768.,
                    192. - y as f32 - side as f32 / 2.,
                    0.,
                ),
            ));
        };
        // Незаполненные участки прозрачны.
        for p in pixels.chunks_exact_mut(4) {
            p[3] = 0;
        }
        for (m, v, side) in (1..15u8)
            .flat_map(|m| [(m, 0, 64), (m, 1, 64)])
            .chain([(8, 0, 128), (8, 1, 128)])
        {
            let slot = 2 * u32::from(m - 1) + u32::from(v);
            let (x, y) = if side == 64 {
                (slot % 8 * 64, slot / 8 * 64)
            } else {
                (u32::from(v) * side, 256)
            };
            let (col, row) = atlas_origin(m, v);
            for j in 0..side {
                for i in 0..side {
                    pixels[(((y + j) * 512 + x + i) * 4 + 3) as usize] =
                        alpha(col * 64 + 63 - i * 64 / side, row * 64 + 63 - j * 64 / side);
                }
            }
            let (a, b) = mask_uv(corners(m), 1, v);
            let dims = Vec2::new(512., 256.);
            draw(x, y, side, Vec2::from(a) * dims, Vec2::from(b) * dims, 1.);
            let old = Vec2::new((m % 4 + 4 * v) as f32, (m / 4) as f32) * 64.;
            draw(x, y, side, old + 0.5, old + 63.5, 2.);
        }
        // UV на краю атласа. Выборка 1.0 должна повторять нулевой
        // столбец/строку, а не последний тексель (twBoth).
        for (index, (u, v)) in [(512, 32), (32, 256), (512, 256)].into_iter().enumerate() {
            let x = 256 + 64 * index as u32;
            let p = Vec2::new(u as f32, v as f32);
            let value = alpha(u, v);
            assert_ne!(value, alpha(u.min(511), v.min(255)));
            for y in 256..320 {
                for i in x..x + 64 {
                    pixels[((y * 512 + i) * 4 + 3) as usize] = value;
                }
            }
            draw(x, 256, 64, p, p, 1.);
        }
        let mut reference = Image::new(
            bevy::render::render_resource::Extent3d {
                width: 512,
                height: 384,
                depth_or_array_layers: 1,
            },
            bevy::render::render_resource::TextureDimension::D2,
            pixels,
            TextureFormat::Rgba8Unorm,
            bevy::asset::RenderAssetUsages::RENDER_WORLD,
        );
        reference.sampler = ImageSampler::nearest();
        let expected = world.resource_mut::<Assets<Image>>().add(reference);
        world.spawn((
            Sprite::from_image(expected),
            Transform::from_xyz(-512., 0., 0.),
        ));
    });
    let mut delta = [0; 28];
    for y in 0..384 {
        for x in 0..512 {
            let read = |x| result.get_color_at(x, y).unwrap().to_srgba().to_u8_array();
            assert_eq!(read(x), read(x + 512), "pixel {x},{y}");
            let slot = ((y / 64) * 8 + x / 64) as usize;
            if slot < delta.len() && read(x) != read(x + 1024) {
                delta[slot] += 1;
            }
        }
    }
    println!("old layout delta per upper mask: {delta:?}");
    assert!(delta.into_iter().all(|d| d > 0));
}
