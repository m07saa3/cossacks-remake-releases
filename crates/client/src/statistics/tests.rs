use super::*;
use bevy::{camera::RenderTarget, ui::UiSystems};
use sim::{
    building::{BuildingClass, Footprint},
    economy::{RES_STONE, RES_WOOD},
    Map,
};

fn fixture() -> sim::World {
    let mut unit = sim::scenario::m1_classes().remove(0);
    unit.sid = "peaaus".into();
    unit.usage = sim::class::USAGE_PEASANT;
    unit.score = 1000;
    let mut market = BuildingClass::simple("eurmar", 4000, Footprint::rect(4, 4));
    market.bmarket = true;
    let defs =
        sim::classgen::build_upgrades(std::slice::from_ref(&market), std::slice::from_ref(&unit));
    let mut w = sim::World::new(7, Map::open(64, 64), vec![unit])
        .with_building_classes(vec![market])
        .with_upgrades(defs);
    w.set_teams(&[1, 0, 0, 2]);
    for s in [0, 3] {
        w.set_nation(s, 0);
        w.set_resources(s, [2_000_000; 6]);
        for j in 0..3 + s {
            w.spawn(s, 0, Map::tile_center(8 + j as i32, 8 + 12 * s as i32));
        }
    }
    let m = w.place_building(0, 0, Map::tile_center(16, 16)).unwrap();
    w.place_building(3, 0, Map::tile_center(48, 48)).unwrap();
    w.start_match(&[0, 3]);
    w.step(&[sim::Command::Trade {
        market: m,
        sell: RES_WOOD,
        buy: RES_STONE,
        amount: 1234567,
    }]);
    let id = w.spawn(0, 0, Map::tile_center(10, 11));
    for j in 0..5 {
        w.spawn(0, 0, Map::tile_center(19 + j, 10));
    }
    for _ in 1..101 {
        w.step(&[]);
    }
    let def = w
        .upgrade_defs
        .iter()
        .position(|d| {
            d.cid == 0
                && !d.individual
                && d.level <= 2
                && d.itype == sim::nation::upg_type::EFFECTFOOD
        })
        .unwrap();
    sim::upgrade::apply(&mut w, None, 0, def as u16);
    w.kill(id);
    for _ in 101..301 {
        w.step(&[]);
    }
    w
}

#[test]
fn non_contiguous_players_own_counters_and_chart_history() {
    let world = fixture();
    assert_eq!(visible(&world), [0, 3]);
    assert_eq!(world.stat(0).killed_unit(0), 1);
    assert_eq!(world.stat(3).killed_unit(0), 0);
    assert_eq!(world.stat(0).res_sell[RES_WOOD as usize], 1234567);
    assert_eq!(world.stat(3).res_sell[RES_WOOD as usize], 0);
    assert_eq!(world.stat(0).population.len(), 4);
    assert_ne!(world.stat(0).score_points, world.stat(3).score_points);
    assert_eq!(world.upgrade_timeline(0).next().unwrap().1, 101);
}

#[derive(Resource)]
struct Fixture(sim::World);

#[allow(clippy::too_many_arguments)]
fn show_page(
    mut commands: Commands,
    mut atlas: ResMut<HudAtlasRes>,
    mut images: ResMut<Assets<Image>>,
    fonts: Res<BitFonts>,
    fallback: Res<UiFont>,
    page: Res<StatsFlow>,
    world: Res<Fixture>,
    mut screens: Screens,
) {
    let Some(state) = screens.refresh(&mut commands, &page, false) else {
        return;
    };
    View {
        world: &world.0,
        game: &Game::new(),
        local_name: "",
        atlas: &mut atlas,
        images: &mut images,
        fonts: &fonts,
        fallback: &fallback,
    }
    .build(&mut commands, state, true, true);
}

#[test]
fn host_close_refreshes_open_page_once_without_changing_player() {
    fn refresh(
        mut commands: Commands,
        mut screens: Screens,
        flow: Res<StatsFlow>,
        game: Res<Game>,
    ) {
        if let Some(state) = screens.refresh(&mut commands, &flow, game.host_closed) {
            commands.spawn(state);
        }
    }

    let mut app = App::new();
    app.insert_resource(Game::new())
        .insert_resource(StatsFlow {
            open: true,
            page: 2,
            player: 3,
            ..default()
        })
        .add_systems(Update, refresh);
    let mut roots = app.world_mut().query::<(Entity, &Screen)>();
    app.update();
    let old = roots.single(app.world()).unwrap().0;
    app.world_mut().resource_mut::<Game>().host_closed = true;
    app.update();
    let (new, screen) = roots.single(app.world()).unwrap();
    assert_ne!(old, new);
    assert_eq!((screen.page, screen.player), (2, 3));
    app.update();
    assert_eq!(roots.single(app.world()).unwrap().0, new);
}

#[test]
fn frame_fits_small_windows_without_enlarging_full_hd() {
    assert_eq!(fit_scale(1920., 1080.), 1.);
    assert_eq!(fit_scale(3840., 2160.), 2.);
    assert_eq!(fit_scale(1280., 720.), 0.9);
    let border = 2. * widgets::MAIN_WINDOW_HEADER_DY.abs();
    for (w, h) in [(1280., 720.), (1024., 768.), (1080., 1920.)] {
        let scale = fit_scale(w, h);
        assert!(scale * (H + border) <= h + 0.001);
        assert!(scale * (W + border) <= w + 0.001);
    }
}

// ui_focus_system берёт координаты только у Window. На время Focus
// подставляем виртуальное окно без Winit, рендер по-прежнему в Image.
#[derive(Component)]
pub(crate) struct FocusTarget(pub RenderTarget);

pub(crate) fn swap_target(mut cameras: Query<(&mut RenderTarget, &mut FocusTarget)>) {
    let (mut render, mut focus) = cameras.single_mut().unwrap();
    std::mem::swap(render.bypass_change_detection(), &mut focus.0);
}

fn measure_frame(app: &mut App, height: u32, open: bool) {
    app.world_mut().resource_mut::<StatsFlow>().open = open;
    for _ in 0..8 {
        app.update();
    }
    let mut times = [0; 41];
    for us in &mut times {
        let start = std::time::Instant::now();
        app.update();
        *us = start.elapsed().as_micros();
    }
    times.sort_unstable();
    println!(
        "{height}p open={open}: median {} us/update",
        times[times.len() / 2]
    );
}

/// GPU без окна, ввода, подключения к серверу и смены профиля.
#[test]
#[ignore = "N-C16c: GPU и локальная копия для атласа"]
fn render_statistics() {
    use bevy::{
        render::{
            render_resource::{TextureFormat, TextureUsages},
            view::screenshot::{save_to_disk, Screenshot},
        },
        ui::IsDefaultUiCamera,
    };
    let game = importer::find_game_dir(None).unwrap();
    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: None,
                exit_condition: bevy::window::ExitCondition::DontExit,
                ..default()
            })
            .disable::<bevy::winit::WinitPlugin>()
            .disable::<bevy::audio::AudioPlugin>(),
    );
    ui::insert_font(&mut app);
    crate::bitfont::insert_fonts(&mut app, Some(&game));
    let window = app.world_mut().spawn(Window::default()).id();
    app.insert_resource(HudAtlasRes::load(Some(&game)))
        .insert_resource(Fixture(fixture()))
        .init_resource::<StatsFlow>()
        .init_resource::<crate::save_replay::Form>()
        .add_systems(
            PreUpdate,
            (
                swap_target.before(UiSystems::Focus),
                swap_target.after(UiSystems::Focus),
            ),
        )
        .add_systems(
            Update,
            (
                crate::save_replay::update,
                show_page,
                crate::paperwin::sync,
                crate::bitfont::rebuild,
            )
                .chain(),
        );
    while app.plugins_state() == bevy::app::PluginsState::Adding {
        bevy::tasks::tick_global_task_pools_on_main_thread();
    }
    app.finish();
    app.cleanup();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../asset-cache/reference");
    std::fs::create_dir_all(&dir).unwrap();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis();
    for (width, height) in [(1280, 720), (1920, 1080)] {
        let mut image =
            Image::new_target_texture(width, height, TextureFormat::Rgba8UnormSrgb, None);
        image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
        let target = app.world_mut().resource_mut::<Assets<Image>>().add(image);
        app.world_mut()
            .get_mut::<Window>(window)
            .unwrap()
            .resolution
            .set_physical_resolution(width, height);
        let camera = app
            .world_mut()
            .spawn((
                Camera2d,
                IsDefaultUiCamera,
                RenderTarget::Image(target.clone().into()),
                FocusTarget(RenderTarget::Window(bevy::window::WindowRef::Entity(
                    window,
                ))),
            ))
            .id();
        let size = Vec2::new(width as f32, height as f32);
        let scale = fit_scale(size.x, size.y);
        for (page, player, suffix, cursor, expected) in [
            (0, 0, "", None, 0),
            (1, 0, "", None, 0),
            (2, 0, "", None, 0),
            (2, 0, ".player", Some(Vec2::new(106., 143.)), 1),
            (2, 0, ".created", Some(Vec2::new(240., 395.)), 2),
            (2, 0, ".lost", Some(Vec2::new(815., 395.)), 2),
            (2, 0, ".leave", None, 0),
            (2, 3, "", None, 0),
            (2, 3, ".save", None, 0),
        ] {
            let save_open = suffix == ".save";
            let path = dir.join(format!(
                "_nc16c.{stamp}.{height}.{page}.{player}{suffix}.ours.png"
            ));
            let pos = cursor.map(|p| size / 2. + (p - Vec2::new(W, H) / 2.) * scale);
            app.world_mut()
                .get_mut::<Window>(window)
                .unwrap()
                .set_cursor_position(pos);
            app.world_mut().insert_resource(StatsFlow {
                open: true,
                save_open,
                page,
                player,
                ..default()
            });
            for i in 0..150 {
                if save_open && i == 15 {
                    app.world_mut()
                        .write_message(crate::save_replay::tests::text("Битва у реки"));
                }
                app.update();
                if i == 35 {
                    if page == 2 && !save_open {
                        let world = app.world_mut();
                        let hovered = world
                            .query::<&crate::bitfont::BitText>()
                            .iter(world)
                            .filter(|text| text.color == widgets::COMBOBOX_TEXT_HOVER)
                            .count();
                        assert_eq!(hovered, expected, "{height}p {suffix}");
                    }
                    app.world_mut()
                        .spawn(Screenshot::image(target.clone()))
                        .observe(save_to_disk(path.clone()));
                }
                if i > 35 && path.is_file() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            assert!(path.is_file(), "{}", path.display());
            println!("{}", path.display());
            if suffix == ".leave" {
                measure_frame(&mut app, height, true);
                measure_frame(&mut app, height, false);
            }
        }
        app.world_mut().despawn(camera);
    }
}
