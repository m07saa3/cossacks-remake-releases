//! M4. Стенд поверх client_app. Winit исключён, Window остаётся только ECS-данными.
//! Снимки и инструментирование VAT строго ПОСЛЕ наблюдаемых интервалов.
use super::*;
use bevy::app::MainScheduleOrder;
use bevy::camera::RenderTarget;
use bevy::ecs::schedule::ScheduleLabel;
use bevy::render::render_resource::{TextureFormat, TextureUsages};
use bevy::render::view::screenshot::{save_to_disk, Screenshot, ScreenshotCaptured};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

const SIZE: UVec2 = UVec2::new(1920, 1080);
const EXACT: &str = "perfprobe::bench::series::frames";
const CASES: &[&str] = &[
    "empty",
    "town",
    "army",
    "overview",
    "select",
    "effects",
    "battle",
    "visible10k",
    "volley-musket",
    "volley-archer",
];

#[test]
#[ignore = "локальная копия ресурсов и GPU, отдельные процессы без окон"]
fn frames() {
    let scene = env::var("CR_SERIES_CASE").unwrap_or_else(|_| "overview".into());
    let timed = env::var("CR_SERIES_FULL").as_deref() == Ok("1");
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../asset-cache/perf");
    fs::create_dir_all(&root).unwrap();
    let root = root.canonicalize().unwrap();
    if let Some(dir) = env::var_os("CR_SERIES_CHILD") {
        let dir = PathBuf::from(dir);
        assert!(CASES.contains(&scene.as_str()));
        assert_eq!(dir.parent(), Some(root.as_path()));
        assert_eq!(env::current_dir().unwrap().canonicalize().unwrap(), dir);
        assert_eq!(env::var_os("APPDATA").unwrap(), dir.join("appdata"));
        assert_eq!(env::var("CR_LOOPBACK_ONLY").unwrap(), "1");
        assert_eq!(env::var_os("CR_RECORD_DIR").unwrap(), dir.join("matches"));
        run(&scene, &dir, timed);
        return;
    }
    assert!(CASES.contains(&scene.as_str()) || scene == "all");
    for case in CASES
        .iter()
        .filter(|&&x| (scene == "all" && x != "visible10k") || x == scene)
    {
        let mut records = Vec::new();
        for n in 1..=if timed { 3 } else { 1 } {
            let unique = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_millis();
            let dir = root.join(format!("frame-{unique}-{}-{case}-{n}", std::process::id()));
            fs::create_dir(&dir).unwrap();
            let log = fs::File::create(dir.join("run.log")).unwrap();
            let mut cmd = Command::new(env::current_exe().unwrap());
            for (key, _) in env::vars_os() {
                if key.to_string_lossy().starts_with("CR_")
                    && key != "CR_SERIES_HEIGHT"
                    && key != "CR_SERIES_GRID_X"
                    && key != "CR_SERIES_GRID_Y"
                {
                    cmd.env_remove(key);
                }
            }
            let status = cmd
                .args(["--ignored", "--exact", EXACT, "--nocapture"])
                .current_dir(&dir)
                .env("APPDATA", dir.join("appdata"))
                .env("CR_RECORD_DIR", dir.join("matches"))
                .env("CR_LOOPBACK_ONLY", "1")
                .env("CR_MSAA", "1")
                .env("CR_SERIES_CHILD", &dir)
                .env("CR_SERIES_CASE", case)
                .env("CR_SERIES_FULL", if timed { "1" } else { "0" })
                .env("WGPU_BACKEND", "vulkan")
                .stdout(log.try_clone().unwrap())
                .stderr(log)
                .status()
                .unwrap();
            println!("log {}", dir.display());
            assert!(status.success());
            println!("{}", fs::read_to_string(dir.join("summary.txt")).unwrap());
            let dt: Vec<u64> = fs::read_to_string(dir.join("intervals.ns"))
                .unwrap()
                .lines()
                .map(|s| s.parse().unwrap())
                .collect();
            assert_eq!(
                dt.len(),
                if case.starts_with("volley-") {
                    if timed {
                        1199
                    } else {
                        299
                    }
                } else if timed {
                    3999
                } else {
                    59
                }
            );
            let (percentiles, _) = super::super::interval_stats(
                &dt.iter().map(|&t| t as f32 / 1e6).collect::<Vec<_>>(),
            );
            records.push([
                dt.len() as f64 * 1e9 / dt.iter().sum::<u64>() as f64,
                percentiles[1] as f64,
                percentiles[2] as f64,
            ]);
        }
        if timed {
            let [fps, p95, p99] = std::array::from_fn(|i| {
                records.sort_by(|a, b| a[i].total_cmp(&b[i]));
                records[1][i]
            });
            println!(
                "{case} median fps={fps:.3} p95={p95:.3} p99={p99:.3} within_budget={}",
                fps >= 60. && p95 <= 18. && p99 <= 25.
            );
        }
    }
}

fn run(case: &str, dir: &Path, timed: bool) {
    let is_volley = case.starts_with("volley-");
    let scenario = match case {
        "empty" => "sandbox",
        "town" => "match",
        _ => "battle",
    };
    let mut cli = vec![
        "--host",
        "--port",
        "0",
        "--scenario",
        scenario,
        "--seed",
        "12345",
        "--per-side",
        match case {
            "overview" => "14400",
            "visible10k" => "14000",
            _ => "10000",
        },
    ];
    if case == "town" {
        cli.extend(["--set", "11"]);
    }
    if case == "empty" {
        // Без разведчиков иначе всё поле закрыто туманом.
        cli.push("--no-fog");
    }
    if case == "battle" {
        cli.push("--auto");
    }
    let args = crate::parse_args(
        if is_volley { vec![] } else { cli }
            .into_iter()
            .map(String::from),
    )
    .unwrap();
    let windowed = env::var("CR_SERIES_WINDOW").as_deref() == Ok("1");
    let plugins = if windowed {
        assert!(is_volley);
        DefaultPlugins.build().set(bevy::winit::WinitPlugin {
            run_on_any_thread: true,
            ..default()
        })
    } else {
        DefaultPlugins.build().disable::<bevy::winit::WinitPlugin>()
    };
    let mut app = crate::client_app(args, plugins).unwrap();
    if windowed {
        app.insert_resource(bevy::winit::WinitSettings::continuous());
    } else {
        app.insert_resource(bevy::audio::GlobalVolume::from(bevy::audio::Volume::SILENT));
    }
    if is_volley {
        let replay = if let Some(path) = env::var_os("CR_SERIES_REPLAY") {
            crate::game::NetRes::open_replay(Path::new(&path)).unwrap()
        } else {
            volley::replay(case == "volley-archer")
        };
        fs::write(dir.join("fixture.replay"), replay.encode().unwrap()).unwrap();
        let net = crate::game::NetRes::from_replay(replay).unwrap();
        app.insert_resource(crate::replay_menu::PendingReplay(net));
        app.world_mut()
            .resource_mut::<NextState<AppState>>()
            .set(AppState::Game);
    }
    let world = app.world_mut();
    assert!(world.resource::<crate::GameDirRes>().0.is_some());
    world
        .query::<&mut Window>()
        .single_mut(world)
        .unwrap()
        .resolution = bevy::window::WindowResolution::new(SIZE.x, SIZE.y);
    let mut image = Image::new_target_texture(SIZE.x, SIZE.y, TextureFormat::Rgba8UnormSrgb, None);
    image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
    let target = world.resource_mut::<Assets<Image>>().add(image);
    let offscreen = target.clone();
    if !windowed {
        app.add_systems(
            PreUpdate,
            move |mut cameras: Query<&mut RenderTarget, Added<Camera>>| {
                for mut rt in &mut cameras {
                    *rt = RenderTarget::Image(offscreen.clone().into());
                }
            },
        );
    }
    let synthetic = case == "visible10k";
    let overview = case == "overview";
    let town = case == "town";
    let battle = case == "battle";
    // Отдельный нагрузочный ракурс. Диапазон под тест 120×120, на
    // остальных сценах по умолчанию исходная высота, допустим новый предел.
    let height = if overview {
        let h = env::var("CR_SERIES_HEIGHT").map_or(260., |s| s.parse::<f32>().unwrap());
        assert!((150.0..=260.0).contains(&h));
        h
    } else {
        let h = env::var("CR_SERIES_HEIGHT").map_or(
            if synthetic {
                camera::ZOOM_MAX_HEIGHT
            } else {
                HEIGHT_MAX
            },
            |s| s.parse::<f32>().unwrap(),
        );
        assert!((if is_volley { 20.0 } else { HEIGHT_MAX }..=camera::ZOOM_MAX_HEIGHT).contains(&h));
        h
    };
    if synthetic {
        let step_x = env::var("CR_SERIES_GRID_X").map_or(0.48, |s| s.parse::<f32>().unwrap());
        let step_y = env::var("CR_SERIES_GRID_Y").map_or(0.60, |s| s.parse::<f32>().unwrap());
        assert!(step_x.is_finite() && step_y.is_finite() && step_x > 0.0 && step_y > 0.0);
        println!("synthetic render-only grid=140x100 steps={step_x},{step_y}");
        app.add_systems(
            Update,
            (move |game: ResMut<Game>| synthetic_grid(game, step_x, step_y))
                .after(crate::game::pump)
                .before(crate::fow::update),
        );
    }
    let volley_focus = env::var("CR_SERIES_FOCUS").ok().map(|v| {
        let (x, y) = v.split_once(",").expect("focus x,y");
        Vec2::new(x.parse().unwrap(), y.parse().unwrap())
    });
    app.add_systems(
        Update,
        (move |game: Res<Game>,
               mut rig: ResMut<CamRig>,
               mut camera: Query<&mut Transform, With<Camera3d>>,
               mut initial: Local<Option<Vec2>>| {
            if game.map_w <= 0. {
                return;
            }
            let map = Vec2::new(game.map_w, game.map_h);
            if initial.is_none() {
                *initial = if town {
                    game.buildings
                        .iter()
                        .find(|b| b.alive && b.owner == 0)
                        .map(|b| Vec2::new(b.x, b.y))
                } else {
                    army_center(&game)
                };
            }
            let focus = if let Some(focus) = volley_focus {
                focus
            } else if is_volley || battle || initial.is_none() {
                map * 0.5
            } else if town {
                let p = initial.unwrap();
                // Медленный проезд через поселение в обе стороны.
                let step =
                    ((game.craters.display_tick() % 160) as f32 + game.alpha).rem_euclid(160.);
                camera::clamp_focus(p + Vec2::X * ((step - 80.).abs() * 0.25 - 10.), height, map)
            } else if overview {
                initial.unwrap()
            } else {
                camera::clamp_focus(initial.unwrap(), height, map)
            };
            rig.focus = focus;
            rig.height = height;
            let target = Vec3::new(focus.x, 0., focus.y);
            let eye = target + Vec3::new(0., height, camera::ground_offset(height));
            *camera.single_mut().unwrap() =
                Transform::from_translation(eye).looking_at(target, Vec3::Y);
        })
        .after(crate::editor::camera_start)
        .before(super::super::mark_camera),
    );
    if windowed {
        volley::windowed(app, dir);
        return;
    }
    while app.plugins_state() == bevy::app::PluginsState::Adding {
        bevy::tasks::tick_global_task_pools_on_main_thread();
    }
    app.finish();
    app.cleanup();
    // N-P27. Замер начинается до первого снимка и не сбрасывается при
    // снятии заставки. Вывод откладываем до прогрева, за пределы замера.
    let mut units = app
        .world_mut()
        .query_filtered::<Entity, With<crate::scene::UnitRoot>>();
    let mut startup = String::from(
        "elapsed_ms,update_ms,tick,units,slots,roots,loading,baked,pending_replacements\n",
    );
    let start = Instant::now();
    loop {
        let frame = Instant::now();
        app.update();
        let update = frame.elapsed();
        let world = app.world();
        let game = world.resource::<Game>();
        let total = game.class_sids.len();
        let vat = world.resource::<crate::render::VatRes>();
        let baked = vat.baked();
        let pending = world
            .resource::<crate::scene::SceneRes>()
            .pending_replacements(game, vat);
        {
            use std::fmt::Write;
            writeln!(
                startup,
                "{:.3},{:.3},{},{},{},{},{},{},{pending}",
                start.elapsed().as_secs_f64() * 1000.0,
                update.as_secs_f64() * 1000.0,
                game.tick.unwrap_or_default(),
                game.units.len(),
                game.interp.curr.len(),
                units.iter(world).count(),
                world.resource::<LoadingRes>().shown,
                baked
            )
            .unwrap();
        }
        if game.tick.is_some_and(|t| t >= 2)
            && game.map_w > 0.
            && total > 0
            && baked >= total
            && pending == 0
            && !world.resource::<LoadingRes>().shown
            && (case == "empty" || !game.interp.curr.is_empty())
        {
            println!(
                "ready before warm-up: tick={:?} VAT={baked}/{total}",
                game.tick
            );
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(100),
            "loading stalled {:?}",
            game.tick
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    fs::write(dir.join("startup.csv"), startup).unwrap();
    if case == "select" {
        app.add_systems(
            Update,
            (|mut sent: Local<bool>, mut fired: ResMut<FiredShortcuts>| {
                if !*sent {
                    fired.emulate(Action::SelectAll { military: false });
                    *sent = true;
                }
            })
            .before(input::select_system),
        );
    }
    for _ in 0..if timed { 300 } else { 40 } {
        app.update();
    }
    if battle {
        while app.world().resource::<Game>().tick.unwrap() < 1250 {
            app.update();
            // Не занимаем GPU до сближения армий.
            std::thread::sleep(Duration::from_millis(32));
            assert!(start.elapsed() < Duration::from_secs(180));
        }
        for _ in 0..20 {
            app.update();
        }
    }
    let n = if is_volley {
        if timed {
            1200
        } else {
            300
        }
    } else if timed {
        4000
    } else {
        60
    };
    if is_volley {
        while app.world().resource::<Game>().craters.display_tick() < 390 {
            app.update();
            std::thread::sleep(Duration::from_millis(10));
            assert!(start.elapsed() < Duration::from_secs(180));
        }
    }
    let mut volley_frames =
        String::from("tick,alpha,emitters,live_projectiles,visible_rifle,visible_projectiles,smoke,glow,ribbon,ring,paint_ns,trails_ns,upload_ns\n");
    let capture_tick = env::var("CR_SERIES_CAPTURE_TICK")
        .ok()
        .map(|v| v.parse::<u64>().unwrap());
    let n = if capture_tick.is_some() { 4000 } else { n };
    let mut marks = Vec::with_capacity(n);
    let start = Instant::now();
    let tick = app.world().resource::<Game>().tick.unwrap();
    let mut left = f32::INFINITY;
    let mut right = f32::NEG_INFINITY;
    let mut active = 0;
    for i in 0..n {
        marks.push(start.elapsed());
        if case == "effects" && i % 8 == 0 {
            let center = app.world().resource::<CamRig>().focus;
            app.world_mut()
                .resource_mut::<Game>()
                .particles
                .bench_burst(center);
        }
        app.update();
        assert!(!app.world().resource::<LoadingRes>().shown);
        let x = app.world().resource::<CamRig>().focus.x;
        left = left.min(x);
        right = right.max(x);
        active = active.max(app.world().resource::<Game>().particles.bench_count());
        if is_volley {
            use std::fmt::Write;
            let world = app.world_mut();
            let (camera, transform) = world
                .query_filtered::<(&Camera, &GlobalTransform), With<Camera3d>>()
                .single(world)
                .unwrap();
            let clip = camera.clip_from_view() * Mat4::from(transform.affine().inverse());
            let fow = world.resource::<FowRes>();
            let relief = world.resource::<ReliefRes>();
            let visible = |p: Vec3| {
                let v = clip * p.extend(1.);
                v.w > 0.
                    && v.x.abs() <= v.w
                    && v.y.abs() <= v.w
                    && (0.0..=v.w).contains(&v.z)
                    && fow.shows_world(p.x, p.z)
            };
            let game = world.resource::<Game>();
            let visible_projectiles = game
                .projs
                .curr
                .iter()
                .enumerate()
                .filter(|(i, p)| {
                    p.alive
                        && game.projs.sample(*i, game.alpha).is_some_and(|s| {
                            let [x, h, z] = s.pos;
                            visible(Vec3::new(x, relief.y(x, z) + h, z))
                                && fow.shows_world(s.base_pos[0], s.base_pos[2])
                        })
                })
                .count();
            let scene = &world.resource::<crate::projectiles::ProjRes>().particles;
            let [smoke, glow, ribbon, ring] = scene.bench_quads;
            let [paint_ns, trails_ns, upload_ns] = scene.bench_ns;
            writeln!(
                volley_frames,
                "{},{},{},{},{},{},{smoke},{glow},{ribbon},{ring},{paint_ns},{trails_ns},{upload_ns}",
                game.craters.display_tick(),
                game.alpha,
                game.particles.bench_count(),
                game.projs.curr.iter().filter(|p| p.alive).count(),
                game.particles.bench_rifle(visible),
                visible_projectiles
            )
            .unwrap();
            if capture_tick.is_some_and(|tick| game.craters.display_tick() >= tick) {
                break;
            }
        }
    }
    if is_volley {
        if let Some(tick) = capture_tick {
            assert!(
                app.world().resource::<Game>().craters.display_tick() >= tick,
                "capture tick not reached"
            );
        }
        fs::write(dir.join("volley.csv"), volley_frames).unwrap();
    }
    let n = marks.len();
    let ms: Vec<_> = marks
        .windows(2)
        .map(|p| (p[1] - p[0]).as_secs_f32() * 1000.)
        .collect();
    let (pct, above) = super::super::interval_stats(&ms);
    let fps = (n - 1) as f64 / (marks[n - 1] - marks[0]).as_secs_f64();
    let world = app.world_mut();
    let (cam, tf) = world
        .query_filtered::<(&Camera, &GlobalTransform), With<Camera3d>>()
        .single(world)
        .unwrap();
    assert_eq!(cam.physical_target_size(), Some(SIZE));
    let game = world.resource::<Game>();
    let clip = cam.clip_from_view() * Mat4::from(tf.affine().inverse());
    let projected = visible_units(
        game,
        world.resource::<FowRes>(),
        world.resource::<ReliefRes>(),
        clip,
    );
    let selected = world.resource::<SelRes>().current.len();
    let relief = world.resource::<ReliefRes>();
    let buildings = game
        .buildings
        .iter()
        .filter(|b| {
            let p = clip * Vec4::new(b.x, relief.y(b.x, b.y), b.y, 1.);
            b.alive
                && b.owner == 0
                && p.w > 0.
                && p.x.abs() <= p.w
                && p.y.abs() <= p.w
                && (0.0..=p.w).contains(&p.z)
        })
        .count();
    if town {
        assert!(buildings > 0 && right > left);
    }
    if case == "effects" {
        assert!(active > 0);
    }
    if case == "select" {
        assert_eq!(selected, 10000);
    }
    let end = game.tick.unwrap();
    assert!(end > tick);
    let mut summary=format!("{case} timed={timed} 1920x1080 h={height} n={} ticks={tick}..{end} projected={projected} selected={selected} buildings={buildings} fps={fps:.2} p50/95/99={pct:?} over25/33/50={above:?}",ms.len());
    summary.push_str(&format!(" pan={:.3} particles_peak={active}", right - left));
    println!("{summary}");
    fs::write(
        dir.join("intervals.ns"),
        marks
            .windows(2)
            .map(|p| format!("{}\n", (p[1] - p[0]).as_nanos()))
            .collect::<String>(),
    )
    .unwrap();
    // Сохраняем мир, позу и HUD последнего кадра при дальнейшей смене раскраски.
    world
        .resource_mut::<MainScheduleOrder>()
        .labels
        .retain(|s| *s != Update.intern());
    app.add_systems(
        PostUpdate,
        bevy::render::view::screenshot::trigger_screenshots,
    );
    let normal = screenshot(&mut app, &target, dir.join("scene.png"));
    if case == "empty" {
        // В центральной области нет HUD. Чёрный прямоугольник под туманом
        // и однотонная заглушка до разбора поверхности проверку не пройдут.
        let mut range = (255u8, 0u8);
        let mut lit = 0;
        for row in normal.chunks_exact(SIZE.x as usize * 4).skip(340).take(400) {
            for p in row.chunks_exact(4).skip(560).take(800) {
                range.0 = range.0.min(p[1]);
                range.1 = range.1.max(p[1]);
                lit += usize::from(p[1] > 20);
            }
        }
        assert!(
            lit > 300000 && range.1 > range.0,
            "empty map: {lit} {range:?}"
        );
        summary.push_str(&format!(" lit={lit}/320000 green={range:?}"));
    }
    if !is_volley && !town && case != "empty" && !(synthetic && timed) {
        summary.push_str(&ids::measure(&mut app, &target, dir, overview));
    }
    fs::write(dir.join("summary.txt"), summary).unwrap();
}

// Synthetic presentation only. Keep the ordinary host, models and rendering;
// arrange our live views in a staggered grid centered in the camera footprint.
// The layout is deliberately denser than ordinary gameplay formations.
fn synthetic_grid(mut game: ResMut<Game>, step_x: f32, step_y: f32) {
    let Some(side) = game.play_side() else {
        return;
    };
    // The battle's own army starts at (8.5,8.5), or its reflected X offset.
    // Use the original army center; do not derive it from rewritten views.
    let center = Vec2::new(if side == 0 { 67.0 } else { game.map_w - 67.0 }, 67.0);
    let mut ordinal = 0;
    let interp = &mut game.interp;
    for (i, u) in interp.curr.iter_mut().enumerate() {
        if u.alive && u.owner == side {
            let row = ordinal / 140;
            let col = ordinal % 140;
            ordinal += 1;
            let p = center
                + Vec2::new(
                    (col as f32 - 69.5 + (row % 2) as f32 * 0.5) * step_x,
                    (row as f32 - 49.5) * step_y - 3.0,
                );
            u.x = p.x;
            u.y = p.y;
            if let Some(prev) = interp.prev.get_mut(i).filter(|prev| prev.id == u.id) {
                prev.x = p.x;
                prev.y = p.y;
            }
        }
    }
}

fn screenshot(app: &mut App, target: &Handle<Image>, path: PathBuf) -> Vec<u8> {
    let (tx, rx) = std::sync::mpsc::channel();
    app.world_mut()
        .spawn(Screenshot::image(target.clone()))
        .observe(save_to_disk(path))
        .observe(move |ev: On<ScreenshotCaptured>| {
            tx.send(ev.image.data.clone().unwrap()).unwrap();
        });
    for _ in 0..120 {
        app.update();
        if let Ok(bytes) = rx.try_recv() {
            assert_eq!(bytes.len(), 4 * SIZE.x as usize * SIZE.y as usize);
            return bytes;
        }
    }
    panic!("no readback");
}
mod ids;
mod volley;
