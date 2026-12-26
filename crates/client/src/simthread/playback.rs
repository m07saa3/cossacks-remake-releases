//! Локальная дорожка кадра. Единственный автор команд — журнал хоста.
//! Меню видит тик и результат только вместе с соответствующей копией мира.
use super::{frame_copy, lock, snapshot, ClientEvent, ClientState, Frame, Mirror, Shared, SimOut};
use sim::{snapshot::state_hash, Replay, World};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};

#[derive(Clone, Debug)]
pub struct Playback {
    pub tick: u64,
    pub ticks: u64,
    pub paused: bool,
    pub speed: u32,
    pub expected_hash: u64,
    pub actual_hash: Option<u64>,
    pub error: Option<String>,
}

struct State {
    status: Playback,
    budget: u32,
    // Снимки попадают в inbox только в take_frame. Иначе поток может
    // опередить drain() на кадр, в том числе после нажатия паузы.
    pending: Vec<SimOut>,
    final_hash: Option<u64>,
}

pub(super) struct Controller {
    state: Mutex<State>,
    changed: Condvar,
}

impl Shared {
    pub fn is_replay(&self) -> bool {
        self.playback.is_some()
    }

    pub fn playback(&self) -> Option<Playback> {
        self.playback
            .as_ref()
            .map(|c| lock(&c.state).status.clone())
    }

    pub fn set_playback_paused(&self, paused: bool) {
        if let Some(c) = &self.playback {
            let mut s = lock(&c.state);
            if s.status.paused != paused
                && s.status.actual_hash.is_none()
                && s.status.error.is_none()
            {
                s.status.paused = paused;
                if paused {
                    s.budget = 0;
                }
                c.changed.notify_one();
            }
        }
    }

    pub fn set_playback_speed(&self, speed: u32) {
        if let Some(c) = &self.playback {
            if crate::settings::GAME_SPEED_FACTORS.contains(&speed) {
                lock(&c.state).status.speed = speed;
            }
        }
    }

    pub fn set_playback_side(&self, side: u8) {
        if self.is_replay() && usize::from(side) < sim::MAX_PLAYERS {
            lock(&self.frame).mirror.side = Some(side);
        }
    }
}

impl Controller {
    pub(super) fn add_budget(&self, n: u32) {
        let mut s = lock(&self.state);
        if !s.status.paused && s.status.actual_hash.is_none() && s.status.error.is_none() {
            // Не накапливать секунды долга на медленной машине.
            s.budget = s.budget.saturating_add(n).min(4);
            self.changed.notify_one();
        }
    }

    pub(super) fn stop(&self) {
        // С тем же замком, что у wait_while: stop между проверкой и
        // засыпанием рабочего потока не должен потерять уведомление.
        let _guard = lock(&self.state);
        self.changed.notify_one();
    }

    pub(super) fn take_frame(&self, shared: &Shared) -> (Mirror, Option<Arc<World>>) {
        let mut s = lock(&self.state);
        let mut frame = lock(&shared.frame);
        if s.status.paused && frame.world.as_ref().is_some_and(|w| w.tick != 0) {
            return (frame.mirror.clone(), None);
        }
        let world = frame.world.take();
        if let Some(w) = &world {
            lock(&shared.inbox).extend(s.pending.drain(..));
            s.status.tick = w.tick;
            if let Some(hash) = s.final_hash.take() {
                s.status.actual_hash = Some(hash);
                let expected = s.status.expected_hash;
                if expected == 0 {
                    s.status.error = Some("В записи нет контрольного хеша".into());
                } else if expected != hash {
                    s.status.error = Some(format!(
                        "Хеш повтора не совпал: {hash:016x}, ожидался {expected:016x}"
                    ));
                }
            }
            self.changed.notify_one();
        }
        (frame.mirror.clone(), world)
    }

    fn run(&self, shared: &Shared, mut world: World, replay: Replay) {
        let ticks = replay.ticks;
        let mut commands = replay.commands.into_iter().peekable();
        let mut batch = Vec::new();
        let stopped = || shared.stop.load(std::sync::atomic::Ordering::Relaxed);
        while world.tick < ticks {
            // Один непрочитанный кадр максимум, включая нулевой Resync.
            let mut s = self
                .changed
                .wait_while(lock(&self.state), |s| {
                    !stopped() && (s.status.paused || s.budget == 0 || !s.pending.is_empty())
                })
                .unwrap_or_else(|e| e.into_inner());
            if stopped() {
                return;
            }
            let budget = std::mem::take(&mut s.budget);
            drop(s);
            let mut out = Vec::new();
            for _ in 0..budget {
                if stopped() {
                    return;
                }
                if !out.is_empty() && lock(&self.state).status.paused {
                    break;
                }
                // Replay::run_with группирует по тику ДО шага, без
                // перестановки внутри группы. Хвост >= ticks игнорируется.
                batch.clear();
                while let Some((_, cmd)) = commands.next_if(|(t, _)| *t == world.tick) {
                    batch.push(cmd);
                }
                let launches = crate::buildings::balloon::pending(&world);
                world.step(&batch);
                out.push(shared.completed_tick(&world, launches));
                if world.tick == ticks {
                    break;
                }
            }
            let hash = (world.tick == ticks).then(|| state_hash(&world));
            let copy = frame_copy(shared, &mut world);
            let mut s = lock(&self.state);
            s.pending = out;
            s.final_hash = hash;
            lock(&shared.frame).world = Some(copy);
        }
    }
}

pub fn spawn_playback(replay: Replay) -> Result<(Arc<Shared>, JoinHandle<()>), String> {
    let mut world = replay.world();
    use client::logic::playercolor::{colors_from_start, default_colors};
    let colors = replay
        .start
        .as_ref()
        .map_or_else(default_colors, colors_from_start);
    let mut side = 0;
    if let Some(start) = &replay.start {
        side = start
            .slots
            .iter()
            .enumerate()
            .find(|(i, _)| start.bots.get(*i).is_none_or(Option::is_none))
            .map_or(0, |(_, &slot)| slot);
    }
    let mut shared = Shared::new();
    let status = Playback {
        tick: 0,
        ticks: replay.ticks,
        paused: false,
        speed: crate::settings::GAME_SPEED_FACTORS[1],
        expected_hash: replay.expected_hash,
        actual_hash: None,
        error: None,
    };
    let pending = vec![
        SimOut::Event(ClientEvent::Welcome {
            side,
            colors,
            roster: Vec::new(),
        }),
        SimOut::Resync(Box::new(snapshot(&world))),
    ];
    Arc::get_mut(&mut shared).unwrap().playback = Some(Controller {
        state: Mutex::new(State {
            status,
            budget: 0,
            pending,
            final_hash: (replay.ticks == 0).then(|| state_hash(&world)),
        }),
        changed: Condvar::new(),
    });
    shared.finish_replay(None, Err("Во время просмотра запись недоступна".into()));
    *lock(&shared.frame) = Frame {
        mirror: Mirror {
            state: ClientState::Live,
            side: Some(side),
            ..Mirror::default()
        },
        world: Some(Arc::new(world.view_clone())),
    };
    let worker = shared.clone();
    let join = thread::Builder::new()
        .name("replay".into())
        .spawn(move || {
            let control = worker.playback.as_ref().unwrap();
            if std::panic::catch_unwind(|| control.run(&worker, world, replay)).is_err() {
                lock(&control.state).status.error =
                    Some("Повтор повреждён: ошибка симуляции".into());
            }
        })
        .map_err(|e| format!("Не удалось запустить повтор: {e}"))?;
    Ok((shared, join))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn playback_pause_holds_unread_result_and_does_not_accumulate_budget() {
        let mut replay = sim::scenario::battle(2, 3, 33);
        replay.commands.clear();
        replay.expected_hash = replay.final_hash();
        let (shared, join) = spawn_playback(replay).unwrap();
        assert_eq!(shared.take_frame().1.unwrap().tick, 0);
        assert!(shared
            .drain()
            .iter()
            .any(|o| matches!(o, SimOut::Resync(t) if t.tick == 0)));
        shared.send_commands(vec![sim::Command::Surrender { owner: 0 }]);
        assert!(lock(&shared.outbox).is_empty());
        shared.add_budget(3);
        let deadline = Instant::now() + Duration::from_secs(3);
        while !join.is_finished() {
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
        shared.set_playback_paused(true);
        shared.add_budget(99);
        assert_eq!(lock(&shared.playback.as_ref().unwrap().state).budget, 0);
        assert!(shared.take_frame().1.is_none());
        assert!(shared.drain().is_empty());
        assert!(shared.playback().unwrap().actual_hash.is_none());
        shared.set_playback_paused(false);
        assert_eq!(shared.take_frame().1.unwrap().tick, 3);
        let status = shared.playback().unwrap();
        assert_eq!(status.actual_hash, Some(status.expected_hash));
        assert_eq!(shared.drain().len(), 3);
        join.join().unwrap();
    }

    #[test]
    fn playback_stop_wakes_a_paused_worker_and_interrupts_long_replays() {
        for paused in [true, false] {
            let (shared, join) = spawn_playback(sim::scenario::battle(1, u64::MAX, 8)).unwrap();
            shared.set_playback_paused(paused);
            shared.take_frame();
            shared.add_budget(u32::MAX);
            let start = Instant::now();
            shared.stop();
            while !join.is_finished() {
                assert!(start.elapsed() < Duration::from_secs(1));
                thread::yield_now();
            }
            join.join().unwrap();
        }
    }
}
