//! N-C75. Внеэкранный вариант editor.peasant-shadow и замер burst.ps1.
use super::*;
use bevy::camera::RenderTarget;
use bevy::mesh::MeshTag;
use bevy::render::render_resource::{TextureFormat, TextureUsages};
use bevy::render::view::screenshot::{save_to_disk, Screenshot, ScreenshotCaptured};
use std::fmt::Write;
use std::time::{Duration, Instant};

const SAMPLES: usize = 480;
const GRID: (usize, usize) = (65, 32);
// Основное окно, его сдвиг на 5 px от кольца, тело юнита, неподвижная трава.
const REGIONS: [(usize, usize); 4] = [(244, 180), (239, 180), (304, 165), (200, 230)];

/// Тот же Rec.601, что в burst.ps1. Сетка 1:1, без масштабирования.
fn luma(image: &Image, x: usize, y: usize) -> Vec<f64> {
    assert_eq!(
        image.texture_descriptor.format,
        TextureFormat::Rgba8UnormSrgb
    );
    let stride = image.width() as usize * 4;
    image
        .data
        .as_ref()
        .unwrap()
        .chunks_exact(stride)
        .skip(y)
        .take(GRID.1)
        .flat_map(|row| row[x * 4..(x + GRID.0) * 4].chunks_exact(4))
        .map(|rgb| 0.299 * rgb[0] as f64 + 0.587 * rgb[1] as f64 + 0.114 * rgb[2] as f64)
        .collect()
}

#[test]
#[ignore = "GPU, ресурсы игры, локальная песочница. Отдельный процесс с --exact"]
fn editor_peasant_shadow() {
    // В редакторе файлы классов и реплеи лежат относительно cwd. Весь запуск
    // изолирован в кэше, не меняем cwd у соседних тестов.
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../asset-cache/reference");
    let sandbox = dir.join("_nc75-sandbox");
    std::fs::create_dir_all(&sandbox).unwrap();
    if std::env::current_dir().unwrap().canonicalize().unwrap() != sandbox.canonicalize().unwrap() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .current_dir(sandbox)
            .args([
                "--ignored",
                "--nocapture",
                "--exact",
                "shadow_series::editor_peasant_shadow",
            ])
            .stderr(std::process::Stdio::inherit())
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&output.stdout);
        print!("{out}");
        assert!(output.status.success() && out.contains("shadow/body/grass"));
        return;
    }
    let args = parse_args(
        ["--editor", "--seed", "12345"]
            .map(String::from)
            .into_iter(),
    )
    .unwrap();
    let mut app = client_app(
        args,
        DefaultPlugins.build().disable::<bevy::winit::WinitPlugin>(),
    )
    .unwrap();
    let world = app.world_mut();
    let mut window = world.query::<&mut Window>().single_mut(world).unwrap();
    window.resolution = bevy::window::WindowResolution::new(1280, 720);
    let mut image = Image::new_target_texture(1280, 720, TextureFormat::Rgba8UnormSrgb, None);
    image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
    let target = world.resource_mut::<Assets<Image>>().add(image);
    let offscreen = target.clone();
    app.add_systems(
        PreUpdate,
        move |mut cameras: Query<&mut RenderTarget, Added<Camera>>| {
            for mut rt in &mut cameras {
                *rt = RenderTarget::Image(offscreen.clone().into());
            }
        },
    );
    while app.plugins_state() == bevy::app::PluginsState::Adding {
        bevy::tasks::tick_global_task_pools_on_main_thread();
    }
    app.finish();
    app.cleanup();
    let deadline = Instant::now() + Duration::from_secs(90);
    loop {
        app.update();
        let world = app.world_mut();
        if world.resource::<game::Game>().map_w > 0.
            && world
                .query::<&loading::LoadingRoot>()
                .iter(world)
                .next()
                .is_none()
        {
            break;
        }
        assert!(Instant::now() < deadline, "редактор не загрузился");
        std::thread::sleep(Duration::from_millis(10));
    }
    for _ in 0..30 {
        app.update();
    }
    let world = app.world_mut();
    let mut query = world.query_filtered::<(&Camera, &GlobalTransform), With<Camera3d>>();
    let (cam, tf) = query.single(world).unwrap();
    let game = world.resource::<game::Game>();
    let (x, y) = editor::place_pos(cam, tf, Vec2::new(430., 250.), game, false).unwrap();
    let class = game.class_sids.iter().position(|s| s == "peaaus").unwrap() as u16;
    world
        .resource::<game::NetRes>()
        .send_commands(vec![sim::Command::Spawn {
            owner: game.side.unwrap(),
            class,
            pos: sim::V2 {
                x: sim::Fx::from_num(x),
                y: sim::Fx::from_num(y),
            },
        }]);
    let mut rig = world.resource_mut::<camera::CamRig>();
    assert!(camera::wheel_zoom(&mut rig, -20.));
    for _ in 0..120 {
        app.update();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(app.world().resource::<game::Game>().units.len(), 1);
    let fixed = std::env::var("CR_SHADOW_FIXED").is_ok_and(|s| s == "1");
    if fixed {
        // Фиксируем только позу единственного юнита перед загрузкой буфера.
        // Часы, симуляция, камера, тени и оба прохода VAT работают как обычно.
        let game = app.world().resource::<game::Game>();
        let unit = &game.units[0];
        assert_eq!(unit.class, class);
        let mut pose = game.anim.pose(unit.id.index as usize, class).unwrap();
        pose.previous = None;
        pose.current.phase = 0.;
        let instance = scene::vat_instance(Some(pose), game.color_of(unit.owner) as f32);
        println!("fixed VAT {instance:?}");
        app.add_systems(
            Update,
            (move |mut vat: ResMut<render::VatRes>, tags: Query<(&Mesh3d, &MeshTag)>| {
                let parts = vat.parts_mut(class).expect("нет VAT крестьянина");
                let body = parts.fixed().next().unwrap();
                let (_, slot) = tags.iter().find(|(m, _)| m.0 == body.mesh).unwrap();
                parts.write(slot.0, instance);
            })
            .after(scene::sync_units)
            .before(render::upload_instances),
        );
    }
    // Одинаковый прогрев обеих серий, включая смену позы в очереди рендера.
    for _ in 0..10 {
        app.update();
    }
    let prefix = format!(
        "_nc75-{}-{}-{}-{}",
        perfprobe::shadow_map_size(),
        perfprobe::shadow_volume_fit() as u8,
        if fixed { "fixed" } else { "live" },
        std::process::id()
    );
    let (tx, rx) = std::sync::mpsc::channel();
    let start = Instant::now();
    for i in 0..SAMPLES {
        let mut entity = app.world_mut().spawn(Screenshot::image(target.clone()));
        if i == 0 || i == SAMPLES - 1 {
            entity.observe(save_to_disk(dir.join(format!("{prefix}.{i}.png"))));
        }
        let tx = tx.clone();
        let ms = start.elapsed().as_millis();
        entity.observe(move |ev: On<ScreenshotCaptured>| {
            tx.send((i, ms, REGIONS.map(|(x, y)| luma(&ev.image, x, y))))
                .unwrap();
        });
        app.update();
        std::thread::sleep(
            (start + Duration::from_secs_f64((i + 1) as f64 / 60.))
                .saturating_duration_since(Instant::now()),
        );
    }
    let elapsed = start.elapsed();
    for _ in 0..20 {
        app.update();
    }
    let mut samples: Vec<_> = rx.try_iter().collect();
    samples.sort_by_key(|s| s.0);
    assert_eq!(samples.len(), SAMPLES);
    let mut csv = String::from("frame;ms;shadow;shifted;body;grass\n");
    let mut sums = [0.; REGIONS.len()];
    for pair in samples.windows(2) {
        assert_eq!(pair[0].0 + 1, pair[1].0);
        write!(csv, "{};{}", pair[1].0, pair[1].1).unwrap();
        for (sum, (a, b)) in sums.iter_mut().zip(pair[0].2.iter().zip(&pair[1].2)) {
            assert_eq!(a.len(), GRID.0 * GRID.1);
            let delta =
                a.iter().zip(b).map(|(v, w)| (v - w).abs()).sum::<f64>() / (GRID.0 * GRID.1) as f64;
            write!(csv, ";{delta:.8}").unwrap();
            *sum += delta;
        }
        csv.push('\n');
    }
    std::fs::write(dir.join(format!("{prefix}.csv")), csv).unwrap();
    let means = sums.map(|s| s / (SAMPLES - 1) as f64);
    println!("{prefix} {SAMPLES} frames {elapsed:?} ROI {GRID:?} primary/shifted-shadow/body/grass {REGIONS:?} {means:?}");
    if fixed {
        assert_eq!(means[2], 0., "тело менялось при фиксированной позе");
        assert_eq!(means[3], 0., "контрольная трава менялась");
        if perfprobe::shadow_map_size() > 0 {
            let [shadow, _, _, grass] = &samples[0].2;
            assert!(
                shadow.iter().sum::<f64>() < grass.iter().sum::<f64>(),
                "нет тени"
            );
            assert!(means[0] <= 0.005, "дрожание тени при неподвижной позе");
        }
    } else {
        assert!(means[2] > means[3], "нет движения на фоне травы");
    }
}
