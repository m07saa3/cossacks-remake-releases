use super::*;
use crate::{
    ambient::{self, AmbientRes},
    game::{pump, NetRes},
    perfprobe::FrameProbe,
    AppState,
};
use bevy::camera::{CameraProjection, ComputedCameraValues, RenderTargetInfo};
use bevy::ecs::schedule::ScheduleLabel;
use net::{
    ClientMsg, ClientState, HostMsg, HostSession, Info, Transport, TransportEvent,
    UdpServerTransport,
};
use sim::{
    building::{BuildingClass, Footprint},
    Command, Map, V2,
};
use std::time::{Duration, Instant};

#[derive(ScheduleLabel, Debug, Clone, PartialEq, Eq, Hash)]
struct SampleSound;

#[test]
fn udp_movement_and_demolition_feed_local_audio() {
    let mut classes = sim::scenario::m1_classes();
    classes[0].weapon = None;
    classes[0].speed = sim::Fx::from_num(8);
    let mut mill = BuildingClass::simple("mill", 100, Footprint::rect(2, 2));
    mill.usage = logic::ambient::USAGE_MILL;
    let mut town = BuildingClass::simple("town", 100, Footprint::rect(2, 2));
    town.usage = logic::ambient::USAGE_CENTER;
    let mut world =
        sim::World::new(17, Map::open(256, 256), classes).with_building_classes(vec![mill, town]);
    let unit = world.spawn(0, 0, Map::tile_center(32, 32));
    world.spawn(1, 0, Map::tile_center(220, 220));
    let mill = world
        .place_building_forced(0, 0, Map::tile_center(32, 40))
        .unwrap();
    let town = world
        .place_building_forced(0, 1, Map::tile_center(40, 40))
        .unwrap();
    world.start_match(&[0, 1]);

    let mut host = HostSession::new(world, vec![], default());
    let mut transport = UdpServerTransport::bind(0, false).unwrap();
    let addr = transport.local_addr();
    let mut app = App::new();
    app.insert_resource(NetRes::new(
        addr,
        addr.to_string(),
        "audio-test".into(),
        Some(0),
        None,
        None,
    ))
    .insert_resource(Game::new())
    .insert_resource(GameDirRes(None))
    .insert_resource(State::new(AppState::Game))
    .insert_resource(AmbientRes::load(None))
    .insert_resource(SoundBank {
        steps: StepType::ALL
            .iter()
            .map(|_| Family {
                handles: vec![Handle::default()],
                durations: vec![0.1],
                volume: 1.0,
                ..default()
            })
            .collect(),
        ..default()
    })
    .init_resource::<FrameProbe>()
    .init_resource::<Time>()
    .init_resource::<SoundSettings>()
    .init_resource::<CamRig>()
    .add_systems(Update, pump)
    .add_systems(SampleSound, (footsteps, ambient::drive).chain());

    app.world_mut().spawn(Window {
        resolution: (1280, 720).into(),
        ..default()
    });
    let mut projection = PerspectiveProjection::default();
    projection.update(1280., 720.);
    let camera = Camera {
        computed: ComputedCameraValues {
            target_info: Some(RenderTargetInfo {
                physical_size: UVec2::new(1280, 720),
                scale_factor: 1.,
            }),
            clip_from_view: projection.get_clip_from_view(),
            ..default()
        },
        ..default()
    };
    let camera_entity = app
        .world_mut()
        .spawn((Camera3d::default(), camera, GlobalTransform::default()))
        .id();

    let start = Instant::now();
    let mut now = 0;
    let mut received = Vec::new();
    let mut until = |app: &mut App, advance, done: &dyn Fn(&Game) -> bool| {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            for event in transport.poll() {
                match event {
                    TransportEvent::Connected(peer) => host.on_connect(peer),
                    TransportEvent::Disconnected(peer) => panic!("unexpected disconnect {peer}"),
                    TransportEvent::Message(peer, bytes) => {
                        let msg = ClientMsg::decode(&bytes).unwrap();
                        if let ClientMsg::Commands { cmds } = &msg {
                            received.extend(cmds.iter().cloned());
                        }
                        host.on_msg(peer, msg);
                    }
                }
            }
            if advance {
                now += 16;
            }
            host.advance_with_network_time(now, start.elapsed().as_millis() as u64);
            for (peer, msg) in host.drain_outbox() {
                assert!(!matches!(
                    &msg,
                    HostMsg::Info(Info::Desync { .. } | Info::Healing)
                ));
                transport.send(peer, msg.encode().unwrap());
            }
            transport.flush();
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(Duration::from_millis(16));
            app.update();
            let game = app.world().resource::<Game>();
            assert!(!game.state.is_terminal());
            if done(game) {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "timeout at tick {:?}, state {:?}",
                game.tick,
                game.state
            );
            std::thread::sleep(Duration::from_millis(3));
        }
    };

    let sample = |app: &mut App, focus: Vec2, height: f32| {
        let w = app.world_mut();
        w.resource_mut::<CamRig>().focus = focus;
        let tf = Transform::from_xyz(focus.x, height, focus.y)
            .looking_at(Vec3::new(focus.x, 0., focus.y), Vec3::NEG_Z);
        *w.get_mut::<GlobalTransform>(camera_entity).unwrap() = tf.into();
        for _ in 0..STEP_EVERY {
            w.resource_mut::<Time>()
                .advance_by(Duration::from_secs_f32(STEP_TICK + 0.01));
            w.run_schedule(SampleSound);
        }
        let voices: Vec<_> = w
            .query_filtered::<(Entity, &PlaybackSettings), With<SfxVoice>>()
            .iter(w)
            .map(|(e, p)| (e, p.volume.to_linear()))
            .collect();
        for (entity, _) in &voices {
            w.despawn(*entity);
        }
        let layers = ambient::headless_storehouse_layers(w.resource::<AmbientRes>());
        (
            voices.into_iter().map(|(_, vol)| vol).collect::<Vec<_>>(),
            layers,
        )
    };
    until(&mut app, false, &|g| {
        g.state == ClientState::Live && g.units.len() == 2 && g.buildings.len() == 2
    });
    let (voices, layers) = sample(&mut app, Vec2::new(32.5, 32.5), 40.);
    assert!(voices.is_empty());
    assert_eq!(layers, [(0.3, true), (1.0, true)]);

    let movement = Command::Move {
        units: vec![unit],
        goal: Map::tile_center(120, 32),
        attack: false,
        dir: V2::ZERO,
    };
    app.world()
        .resource::<NetRes>()
        .send_commands(vec![movement.clone()]);
    until(&mut app, true, &|g| {
        g.units
            .iter()
            .any(|u| u.id == unit && u.walking && u.x > 33.)
    });
    let u = app
        .world()
        .resource::<Game>()
        .units
        .iter()
        .find(|u| u.id == unit)
        .unwrap();
    let pos = Vec2::new(u.x, u.y);
    let full = app.world().resource::<Game>().class_snd[0].step.base_vol()
        * app.world().resource::<SoundSettings>().world();
    let (voices, _) = sample(&mut app, pos, 40.);
    assert_eq!(voices.len(), 1);
    assert!((voices[0] - full).abs() < 1e-5);

    let w = app.world_mut();
    let (center, radius) = {
        let window = w.query::<&Window>().single(w).unwrap();
        camera::ground_frustum(
            w.get::<Camera>(camera_entity).unwrap(),
            w.get::<GlobalTransform>(camera_entity).unwrap(),
            window,
        )
        .unwrap()
    };
    assert!(center.distance(pos) < 1e-4);
    let (voices, _) = sample(&mut app, pos + Vec2::X * (radius * 0.5), 40.);
    assert_eq!(voices.len(), 1);
    assert!((voices[0] - full * 0.5).abs() < 1e-5);
    let (voices, layers) = sample(&mut app, pos + Vec2::X * (radius + 100.), 40.);
    assert!(voices.is_empty());
    assert_eq!(layers, [(0., false), (0., false)]);

    let stop = Command::Stop { units: vec![unit] };
    app.world()
        .resource::<NetRes>()
        .send_commands(vec![stop.clone()]);
    until(&mut app, true, &|g| {
        g.units.iter().any(|u| u.id == unit && !u.walking)
    });
    let (voices, _) = sample(&mut app, pos, 40.);
    assert!(voices.is_empty());

    let center = {
        let b = app
            .world()
            .resource::<Game>()
            .buildings
            .iter()
            .find(|b| b.id == mill)
            .unwrap();
        Vec2::new(b.x, b.y)
    };
    let (_, layers) = sample(&mut app, center, 40. / 0.3);
    assert!((layers[0].0 - 0.15).abs() < 1e-5);
    assert!(layers[0].1);
    let (_, layers) = sample(&mut app, center, 61. / 0.3);
    assert_eq!(layers, [(0., false), (0., false)]);
    let (_, layers) = sample(&mut app, center, 40.);
    assert_eq!(layers, [(0.3, true), (1.0, true)]);

    let demolition = Command::Demolish {
        owner: 0,
        units: vec![],
        buildings: vec![mill, town],
    };
    app.world()
        .resource::<NetRes>()
        .send_commands(vec![demolition.clone()]);
    until(&mut app, true, &|g| {
        !g.buildings
            .iter()
            .any(|b| b.alive && (b.id == mill || b.id == town))
    });
    let (_, layers) = sample(&mut app, center, 40.);
    assert_eq!(layers, [(0., false), (0., false)]);
    assert_eq!(received, vec![movement, stop, demolition]);
}
