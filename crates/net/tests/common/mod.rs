use net::{HostConfig, HostSession};
use sim::{scenario, MatchStage, V2};

pub fn start(bot: Option<u8>) -> HostSession {
    let mut setup = scenario::MatchSetup {
        map_size: 96,
        seed: 77,
        ..Default::default()
    };
    setup.slots[1].cid = 0;
    setup.slots[1].bot = bot;
    // Минимальная таблица для обычной высадки без извлечённых файлов.
    let mut peasant = scenario::m1_classes().remove(0);
    peasant.sid = "peaaus".into();
    peasant.usage = sim::start::USAGE_PEASANT;
    peasant.weapon = None;
    let replay = scenario::match_replay(
        &setup,
        vec![peasant],
        vec![],
        vec![],
        None,
        vec![V2::from_int(24, 24), V2::from_int(72, 72)],
    );
    let world = replay.world();
    assert_eq!(world.stage(), MatchStage::Running);
    for owner in [0, 1] {
        assert!(world.units.iter().any(|u| u.alive && u.owner == owner));
        assert!(world.player(owner).in_game());
    }
    assert_eq!(world.is_bot(1), bot.is_some());
    HostSession::new_with_start_map(
        world,
        replay.commands,
        HostConfig {
            seed: setup.seed,
            start: replay.start,
            ..Default::default()
        },
        replay.map,
    )
}
