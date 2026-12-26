use super::*;
use crate::{bitfont, resbar, ui};
use std::time::Duration;

#[test]
fn explicit_and_implicit_hint() {
    let mut atlas =
        HudAtlasRes::test_with_gui_locale(&[("a|b", "quoted"), ("a", "plain"), ("empty", "")]);
    for raw in [
        "hello",
        "|a",
        "gui|",
        "gui|missing",
        "gui|empty",
        "unknown|a",
        "\"gui|a\"",
    ] {
        assert_eq!(resolve(raw, &atlas), raw);
    }
    assert_eq!(resolve("gui|a|b", &atlas), "plain");
    assert_eq!(resolve("gui|\"a|b\"|c", &atlas), "quoted");
    let named = |name: &str, material: &str| GuiHint::Named {
        name: name.into(),
        material: material.into(),
    };
    let btn = named("btnmenu", "btn.menu");
    assert!(btn.text(&atlas).is_none());
    for value in ["", "tooltip|btnmenu"] {
        atlas.loc_tooltip.insert("btnmenu".into(), value.into());
        assert!(btn.text(&atlas).is_none());
    }
    atlas.loc_tooltip.insert("btnmenu".into(), "menu".into());
    assert_eq!(btn.text(&atlas).as_deref(), Some("menu"));
    assert_eq!(
        named("btnmenu", "misc.black").text(&atlas).as_deref(),
        Some("menu")
    );
    assert!(named("btnmenu", "Misc.BLANK").text(&atlas).is_none());
    assert!(named("", "btn.menu").text(&atlas).is_none());
    assert_eq!(
        GuiHint::Explicit("gui|a".into()).text(&atlas).as_deref(),
        Some("plain")
    );
}

#[test]
fn hint_wait_fade_and_owner() {
    let mut state = HintRes::default();
    let a = Some(Owner::Cell((0, 1)));
    let b = Some(Owner::Cell((1, 1)));
    assert_eq!(state.advance(a, 0.3), None);
    assert_eq!(state.advance(a, 0.05), None);
    assert_eq!(state.advance(a, 0.05), Some(0.));
    assert!((state.advance(a, 0.05).unwrap() - 0.5).abs() < 0.00001);
    assert_eq!(state.advance(a, 0.05), Some(1.));
    assert_eq!(state.advance(b, 0.1), None);
    state.keep = true;
    assert_eq!(state.advance(b, 0.), Some(1.));
    assert_eq!(state.advance(None, 0.1), None);
    assert!(!state.keep);
    state.wait = 0.;
    assert_eq!(state.advance(a, 0.), Some(1.));
}

#[test]
fn hint_popup_after_mouse_leave() {
    for keep in [true, false] {
        let mut app = App::new();
        app.init_resource::<Time<Real>>()
            .init_resource::<UiHover>()
            .init_resource::<BitFonts>()
            .init_resource::<Assets<Image>>()
            .insert_resource(HudAtlasRes::test_with_gui_locale(&[]))
            .add_systems(Update, (hover, fade).chain());
        let entity = app
            .world_mut()
            .spawn(Popup {
                alpha: 1.,
                outgoing: None,
                panel: false,
            })
            .id();
        app.insert_resource(HintRes {
            owner: Some(Owner::Cell((0, 1))),
            active: Some(WindowInfo {
                entity,
                placement: Placement {
                    screen: Vec2::new(1920., 1080.),
                    os: 1.,
                    anchor: Rect::default(),
                    map: None,
                },
                raw: "hint".into(),
            }),
            keep,
            ..default()
        });

        // Окно уже показано, под курсором больше нет владельца.
        app.update();
        let state = app.world().resource::<HintRes>();
        assert!(state.owner.is_none() && !state.keep);
        let popup = app.world().get::<Popup>(entity).expect("popup on leave");
        assert_eq!(popup.outgoing.is_none(), keep);
        assert_eq!(
            state.active.as_ref().map(|w| w.entity),
            keep.then_some(entity)
        );
        app.world_mut()
            .resource_mut::<Time<Real>>()
            .advance_by(Duration::from_millis(150));
        app.update();
        let popup = app.world().get::<Popup>(entity);
        assert_eq!(popup.map(|p| p.alpha), keep.then_some(1.));
    }
}

#[test]
fn hint_flip_dpi_and_minimap_before_clamping() {
    for (h, d) in [(1535., 1.), (1536., 2.)] {
        let placement = Placement {
            anchor: Rect::new(2., 0., 50., 41.),
            screen: Vec2::new(2400., h),
            os: 1.25,
            map: None,
        };
        let (node, tf) = placement.layout(183., 28.);
        assert_eq!(tf.scale, Vec2::splat(d / 1.25));
        let (Val::Px(x), Val::Px(y)) = (node.left, node.top) else {
            panic!()
        };
        let origin = (Vec2::new(x, y) + Vec2::new(100., 20.)) * 1.25 - Vec2::new(100., 20.) * d;
        assert!(origin.abs_diff_eq(Vec2::new(13., 42.), 0.001));
        let map = Rect::new(2152., h - 248., 2392., h - 8.);
        let clamp =
            |x, y| widgets::tooltip_restrict((x, y), (200., 40.), (2400., h), 42., Some(map));
        let edge = map.min - Vec2::splat(20. * d) - Vec2::new(200., 40.);
        assert_eq!(clamp(edge.x, edge.y + 1.).0, edge.x);
        assert_eq!(clamp(2400., edge.y).0, 2187.);
        assert_eq!(clamp(2400., edge.y + 1.).0, 2187. - 240. - 20. * d);
    }
    assert_eq!(
        widgets::tooltip_restrict((0., 0.), (200., 40.), (150., 30.), 20., None),
        (-63., -23.)
    );
}

#[test]
#[ignore = "нужны GPU и каталог игры"]
fn render_hint_hud() {
    use bevy::camera::RenderTarget;
    use bevy::render::render_resource::{TextureFormat, TextureUsages};
    use bevy::render::view::screenshot::{save_to_disk, Screenshot};
    use bevy::ui::IsDefaultUiCamera;
    use std::path::Path;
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
    app.add_plugins(crate::render::tone::TonePlugin);
    ui::insert_font(&mut app);
    let mut image = Image::new_target_texture(1920, 1027, TextureFormat::Rgba8UnormSrgb, None);
    image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
    let target = app.world_mut().resource_mut::<Assets<Image>>().add(image);
    app.world_mut().spawn((
        Camera2d,
        CompositingSpace::Srgb,
        IsDefaultUiCamera,
        RenderTarget::Image(target.clone().into()),
    ));
    let dir = importer::find_game_dir(None).unwrap();
    app.insert_resource(HudAtlasRes::load(Some(&dir)));
    bitfont::insert_fonts(&mut app, Some(&dir));
    let mut win = Window::default();
    win.resolution.set(1920., 1027.);
    let window = app.world_mut().spawn(win).id();
    let mut game = Game::new();
    game.pop_cap = 10;
    app.insert_resource(game)
        .init_resource::<resbar::IdleRes>()
        .init_resource::<UiHover>()
        .init_resource::<HintRes>()
        .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            Duration::from_millis(25),
        ))
        .add_systems(Startup, resbar::setup)
        .add_systems(
            Update,
            (
                resbar::layout,
                resbar::update,
                hover,
                bitfont::rebuild,
                fade,
            )
                .chain(),
        );
    while app.plugins_state() == bevy::app::PluginsState::Adding {
        bevy::tasks::tick_global_task_pools_on_main_thread();
    }
    app.finish();
    app.cleanup();
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../asset-cache/reference");
    let mut files = vec![];
    for (label, x, y, frames) in [
        ("base", 960., 300., 40),
        ("wait", 18., 80., 4),
        ("half", 18., 80., 3),
        ("peasants", 18., 80., 10),
        ("out", 960., 300., 3),
        ("gone", 960., 300., 2),
        ("mines", 18., 130., 10),
        ("icon", 18., 20., 10),
        ("population", 100., 20., 10),
        ("wood", 525., 14., 10),
        ("food", 687., 14., 10),
        ("stone", 849., 14., 10),
        ("gold", 1011., 14., 10),
        ("iron", 1173., 14., 10),
        ("coal", 1335., 14., 10),
        ("menu", 1810., 12., 12),
    ] {
        app.world_mut()
            .get_mut::<Window>(window)
            .unwrap()
            .set_physical_cursor_position(Some(Vec2::new(x, y).into()));
        for _ in 1..frames {
            app.update();
            std::thread::sleep(Duration::from_millis(20));
        }
        let file = dir.join(format!("N-C94.gpu.{label}.png"));
        files.push((file.clone(), std::time::SystemTime::now()));
        app.world_mut()
            .spawn(Screenshot::image(target.clone()))
            .observe(save_to_disk(file));
        app.update();
        std::thread::sleep(Duration::from_millis(20));
        let world = app.world_mut();
        let mut q = world.query::<(&Popup, &Node)>();
        let current: Vec<_> = q
            .iter(world)
            .map(|(p, n)| (p.alpha, n.left, n.top, n.width, n.height))
            .collect();
        println!("{label} {current:?}");
        let alpha = match label {
            "base" | "wait" | "gone" | "menu" => None,
            "half" | "out" => Some(0.5),
            _ => Some(1.),
        };
        if let Some(want) = alpha {
            assert_eq!(current.len(), 1, "{label}");
            assert!((current[0].0 - want).abs() < 0.00001, "{label}");
        } else {
            assert!(current.is_empty(), "{label}");
        }
        let text = world
            .resource::<HintRes>()
            .active
            .as_ref()
            .map(|w| w.raw.as_str());
        let table = world.resource::<HudAtlasRes>();
        match label {
            "peasants" | "mines" => {
                let key = if label == "peasants" {
                    "control.btn.idlepeasants"
                } else {
                    "control.btn.idlemines"
                };
                assert_eq!(text, Some(table.loc_gui[key].as_str()));
            }
            "icon" | "population" => assert_eq!(
                text,
                Some(table.loc_gui["resourcepanel.populationlimit"].as_str())
            ),
            "wood" | "food" | "stone" | "gold" | "iron" | "coal" => {
                let key = format!("resourcepanel.{label}.hint");
                let mut expected = format!("%style(sans13)%{}", table.loc_gui[&key]);
                if label != "food" {
                    expected.push_str("\r\n%style(spacer4)%\r\n%style(normal)%");
                    expected.push_str(&table.loc_gui[&format!("{key}.add")]);
                }
                assert_eq!(text, Some(expected.as_str()));
            }
            _ => {}
        }
    }
    for _ in 0..35 {
        std::thread::sleep(Duration::from_millis(20));
        app.update();
    }
    for (file, start) in files {
        assert!(file.metadata().unwrap().modified().unwrap() >= start);
    }
}
