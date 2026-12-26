use super::*;
use crate::saves::{AutosaveGate, SaveDir, AUTOSAVE_NAME};
use sim::{saveload::autosave::PERIOD_TICKS, snapshot::state_hash};

// Два локальных игрока. В сетевом D6 при двух клиентах таймер выключен.
pub(super) fn wait_and_load(w: &mut World) -> World {
    assert!(w.tick < PERIOD_TICKS);
    while w.tick < PERIOD_TICKS {
        w.step(&[]);
    }
    let gate = AutosaveGate {
        match_running: w.stage() == sim::MatchStage::Running,
        ..Default::default()
    };
    assert_eq!(gate.due_window(w.tick, 0), Some(w.tick));
    let path = std::env::temp_dir().join(format!("cr3-m4-battle-{}", std::process::id()));
    std::fs::create_dir(&path).unwrap();
    let dir = SaveDir::new(path);
    dir.save_world(AUTOSAVE_NAME, w, &[]).unwrap();
    let restored = dir.load_world(AUTOSAVE_NAME).unwrap();
    dir.delete(AUTOSAVE_NAME).unwrap();
    std::fs::remove_dir(dir.root()).unwrap();
    assert_eq!(state_hash(&restored), state_hash(w));
    assert_same_outcome(w, &restored);
    restored
}

pub(super) fn finish(mut restored: World, original: &World, replay: &sim::Replay) -> usize {
    let start = replay
        .commands
        .partition_point(|(tick, _)| *tick < restored.tick);
    let tail = &replay.commands[start..];
    let mut sides = [false; 2];
    for (tick, cmd) in tail {
        assert_eq!(*tick, restored.tick);
        let Command::Move {
            units,
            attack: true,
            ..
        } = cmd
        else {
            panic!("expected attack move, got {cmd:?}");
        };
        sides[restored.unit(units[0]).unwrap().owner as usize] = true;
        restored.step(std::slice::from_ref(cmd));
    }
    assert_eq!(sides, [true; 2]);
    while restored.tick < replay.ticks {
        restored.step(&[]);
    }
    assert_eq!(state_hash(&restored), replay.expected_hash);
    assert_same_outcome(original, &restored);
    tail.len()
}
