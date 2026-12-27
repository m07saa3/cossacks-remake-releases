//! Граница локального файла. Просмотр не создаёт ни хоста, ни транспорта.
use super::{simthread, NetRes, Pacer};
use client::logic::fow;
use sim::{replay::REPLAY_VERSION, Replay};
use std::{fs::File, io::Read, path::Path};

// Тот же предел, что у net::replay_transfer при экспорте.
const MAX_BYTES: usize = 64 * 1024 * 1024;

fn check_version(version: u32) -> Result<(), String> {
    if version != REPLAY_VERSION {
        return Err(format!(
            "Версия повтора {version} не поддерживается, нужна {REPLAY_VERSION}"
        ));
    }
    Ok(())
}

fn validate(replay: &Replay) -> Result<(), String> {
    check_version(replay.version)?;
    if !replay.commands.windows(2).all(|p| p[0].0 <= p[1].0) {
        return Err("Нарушен порядок команд повтора".into());
    }
    let map = &replay.map;
    // fog_subdiv не уменьшает масштаб ниже одного текселя на клетку.
    // Ограничение общей площади не отсекает очень длинную узкую карту.
    let (gw, gh) = fow::grid_size(map.width() as f32, map.height() as f32);
    if gw.max(gh) > fow::FOG_TEX_MAX {
        return Err("Карта повтора превышает размер текстуры тумана".into());
    }
    let cells = u64::from(map.width()) * u64::from(map.height());
    if cells == 0 || cells.checked_mul(4) != Some(map.half_cells() as u64) {
        return Err("Некорректные размеры карты повтора".into());
    }
    // Хост пишет данные всех сторон, включая незанятые. Лимит лобби
    // относится только к участникам расстановки, номера могут иметь пропуски.
    if replay.nations.len() > sim::MAX_PLAYERS
        || replay.teams.len() > sim::MAX_PLAYERS
        || replay.start_resources.len() > sim::MAX_PLAYERS
    {
        return Err("Слишком много сторон в повторе".into());
    }
    if let Some(start) = &replay.start {
        if start.slots.len() > crate::lobby::MAX_NON_SPECTATORS
            || (start.slots.is_empty() && !start.sandbox)
        {
            return Err("Неверное число игроков в повторе".into());
        }
        for (i, &slot) in start.slots.iter().enumerate() {
            if usize::from(slot) >= sim::MAX_PLAYERS || start.slots[..i].contains(&slot) {
                return Err("Неверный или повторный номер игрока в повторе".into());
            }
        }
        // Пустой список разрешён сценарию. Число точек не обязано
        // совпадать с числом игроков (в том числе у хоста без кэша масок).
        if start.points.len() > sim::start::MAX_START_POINTS {
            return Err("Слишком много стартовых точек в повторе".into());
        }
        for (i, &point) in start.points.iter().enumerate() {
            if map.clamp(point) != point || start.points[..i].contains(&point) {
                return Err("Некорректная стартовая точка повтора".into());
            }
        }
    }
    // Длины внутренних векторов приватны. Проверяем доступ к дальнему
    // углу всех слоёв до передачи карты системам рендера.
    std::panic::catch_unwind(|| {
        map.height_at_vertex(map.width() as i32, map.height() as i32);
        let (fw, fh) = map.water_field_dims();
        map.is_water_field(fw - 1, fh - 1);
        for layer in [sim::map::Layer::Units, sim::map::Layer::Buildings] {
            map.tag(map.half_width() - 1, map.half_height() - 1, layer);
        }
    })
    .map_err(|_| "Повреждены слои карты повтора".to_owned())
}

impl NetRes {
    pub fn open_replay(path: &Path) -> Result<Replay, String> {
        let meta = path
            .symlink_metadata()
            .map_err(|e| format!("Повтор недоступен: {e}"))?;
        #[cfg(windows)]
        let link = {
            use std::os::windows::fs::MetadataExt;
            meta.file_attributes() & 0x400 != 0 // FILE_ATTRIBUTE_REPARSE_POINT
        };
        #[cfg(not(windows))]
        let link = meta.is_symlink();
        if !meta.is_file()
            || link
            || !path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("replay"))
        {
            return Err("Нужен обычный файл .replay".into());
        }
        let mut bytes = Vec::new();
        File::open(path)
            .and_then(|file| file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes))
            .map_err(|e| format!("Не удалось открыть повтор: {e}"))?;
        if bytes.len() > MAX_BYTES {
            return Err("Повтор превышает 64 МиБ".into());
        }
        let cfg = bincode::config::standard().with_limit::<MAX_BYTES>();
        // Сначала первое поле, чтобы даже запись с другой схемой выдала
        // точную причину отказа. Replay::decode допускает лишний хвост.
        let (version, _) = bincode::serde::decode_from_slice::<u32, _>(&bytes, cfg)
            .map_err(|_| "Повреждён заголовок повтора")?;
        check_version(version)?;
        let replay = Replay::decode(&bytes).map_err(|_| "Повреждены данные повтора")?;
        if replay.encode().map_err(|_| "Ошибка проверки повтора")? != bytes {
            return Err("Некорректное содержимое повтора".into());
        }
        validate(&replay)?;
        Ok(replay)
    }

    pub fn from_replay(replay: Replay) -> Result<Self, String> {
        validate(&replay)?;
        let (sim, join) = std::panic::catch_unwind(|| simthread::spawn_playback(replay))
            .map_err(|_| "Не удалось восстановить стартовый мир повтора")??;
        Ok(Self {
            name: "Повтор".into(),
            sim,
            join: Some(join),
            mirror: simthread::Mirror::default(),
            world: None,
        })
    }

    pub fn is_replay(&self) -> bool {
        self.sim.is_replay()
    }

    pub fn playback(&self) -> Option<simthread::Playback> {
        self.sim.playback()
    }

    pub fn set_playback_paused(&self, paused: bool) {
        self.sim.set_playback_paused(paused);
    }

    pub fn set_playback_speed(&self, speed: u32) {
        self.sim.set_playback_speed(speed);
    }

    pub fn set_playback_side(&mut self, side: u8) {
        self.sim.set_playback_side(side);
    }

    pub(super) fn game_rate(&self) -> f32 {
        match self.playback() {
            None => self.mirror.tick_rate as f32 / sim::TICK_RATE as f32,
            Some(p) if p.paused || self.world.is_none() => 0.0,
            Some(p) => p.speed as f32 / crate::settings::GAME_SPEED_FACTORS[1] as f32,
        }
    }

    pub(super) fn tick_budget(&self, pacer: &mut Pacer, dt: f32) -> u32 {
        let Some(p) = self.playback() else {
            let ms = dt * 1000.0;
            let tick = client::logic::pacing::TICK_MS;
            let lag = self.lag_ticks();
            // При ровно двух тиках за кадр нужен третий, чтобы разобрать
            // накопившуюся пачку при продолжающейся подаче.
            if pacer.network_active() && (2.0 * tick..=4.0 * tick).contains(&ms) {
                return pacer.network_budget(ms, lag);
            }
            if self.mirror.tick_rate > sim::TICK_RATE && ms > tick {
                // При 20 FPS на ×1,4 иногда нужны два батча за кадр.
                // Не выдаём повторно уже учтённый батч или третий шаг догона.
                let first = pacer.budget(tick, lag);
                let rest = lag.saturating_sub(u64::from(first));
                let second = pacer.budget((ms - tick).min(tick), rest.min(1));
                return (first + second).min(2);
            }
            return pacer.budget(ms, lag);
        };
        if p.paused {
            return 0;
        }
        // Весь журнал в памяти, но для Pacer готов ровно один тик:
        // большую очередь он считает отставанием от хоста и удваивает темп.
        // После финиша фаза всё ещё нужна до показа последнего снимка.
        let ready = u64::from(p.actual_hash.is_none() && p.error.is_none());
        let ms = dt * 1000.0;
        let tick = client::logic::pacing::TICK_MS;
        // Ускоренный просмотр может требовать двух шагов за кадр даже
        // при 20 FPS. Потолок выдачи бюджета — два тика за кадр.
        // Фаза показа может погасить до четырёх тиков после голода.
        if ms > tick {
            pacer.budget(tick, ready) + pacer.budget((ms - tick).min(tick), ready)
        } else {
            pacer.budget(ms, ready)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::{pump, Game};
    use bevy::prelude::*;
    use sim::{scenario::battle, snapshot::state_hash, Command, MatchStart};
    use std::time::{Duration, Instant};

    fn app(replay: Replay) -> App {
        let mut app = App::new();
        app.insert_resource(Time::<()>::default())
            .init_resource::<crate::perfprobe::FrameProbe>()
            .insert_resource(crate::GameDirRes(None))
            .insert_resource(Game::new())
            .insert_resource(NetRes::from_replay(replay).unwrap())
            .add_systems(Update, pump);
        app.update();
        assert_eq!(app.world().resource::<Game>().tick, Some(0));
        assert!(!app.world().resource::<Game>().pacer.network_active());
        app
    }

    fn net(app: &App) -> &NetRes {
        app.world().resource::<NetRes>()
    }

    fn advance(app: &mut App, ms: u64) {
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(ms));
        app.update();
    }

    fn wait_tick(app: &mut App, tick: u64) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while net(app).playback().unwrap().tick < tick {
            assert!(Instant::now() < deadline, "{:?}", net(app).playback());
            advance(app, 0);
            std::thread::yield_now();
        }
        assert_eq!(app.world().resource::<Game>().tick, Some(tick));
    }

    #[test]
    fn playback_rate_is_local_and_does_not_trigger_network_catchup() {
        let app = app(battle(1, 1000, 81));
        let net = net(&app);
        assert_eq!(net.lag_ticks(), 0);
        for (speed, ticks) in [(7, 14), (10, 20), (14, 28)] {
            net.set_playback_speed(speed);
            let mut pacer = Pacer::new();
            let count: u32 = (0..20)
                .map(|_| net.tick_budget(&mut pacer, 0.05 * net.game_rate()))
                .sum();
            assert_eq!(count, ticks);
            net.set_playback_paused(true);
            assert_eq!(net.tick_budget(&mut pacer, 100.0), 0);
            net.set_playback_paused(false);
            assert_eq!(net.tick_budget(&mut pacer, 0.001), 0);
        }
    }

    #[test]
    fn playback_matches_each_tick_with_speed_pause_and_ignored_commands() {
        let mut replay = battle(4, 8, 521);
        let mut hashes = vec![state_hash(&replay.world())];
        replay.run_with(|_, w| hashes.push(state_hash(w)));
        replay.expected_hash = replay.final_hash();
        assert_eq!(Some(&replay.expected_hash), hashes.last());
        let mut app = app(replay);
        assert_eq!(state_hash(net(&app).world().unwrap()), hashes[0]);
        assert!(net(&app).request_replay().try_recv().unwrap().is_err());
        net(&app).send_commands(vec![Command::Surrender { owner: 0 }]);
        for (tick, expected) in hashes.iter().enumerate().skip(1) {
            let (speed, duration) = match tick {
                2 => (7, 72),
                3 => (14, 36),
                _ => (10, 50),
            };
            net(&app).set_playback_speed(speed);
            net(&app).set_playback_paused(true);
            advance(&mut app, 5000);
            net(&app).set_playback_paused(false);
            advance(&mut app, duration);
            wait_tick(&mut app, tick as u64);
            assert_eq!(state_hash(net(&app).world().unwrap()), *expected);
        }
        let result = net(&app).playback().unwrap();
        assert_eq!(result.actual_hash, Some(result.expected_hash));
        assert_eq!(result.error, None);
        net(&app).set_playback_paused(false);
        advance(&mut app, 1000);
        assert_eq!(net(&app).world().unwrap().tick, 8);
        let game = app.world().resource::<Game>();
        assert!(game.tickbuf.is_empty());
        assert_eq!(game.alpha, 1.0);
        assert!(!game.host_closed);
    }

    #[test]
    fn playback_zero_ticks_missing_hash_and_wrong_hash() {
        for expected in [0, 123] {
            let mut replay = battle(1, 0, 42);
            let actual = replay.final_hash();
            replay.expected_hash = expected;
            let app = app(replay);
            let result = net(&app).playback().unwrap();
            assert_eq!(result.actual_hash, Some(actual));
            let error = result.error.unwrap();
            if expected == 0 {
                assert!(error.contains("нет контрольного"));
            } else {
                assert!(error.contains(&format!("{actual:016x}")));
                assert!(error.contains(&format!("{expected:016x}")));
            }
        }
    }

    #[test]
    fn playback_switch_from_defeated_to_active_restores_fog_while_paused() {
        let mut replay = battle(1, 5, 63);
        replay.start = Some(MatchStart {
            slots: vec![2, 5, 7],
            colors: vec![8, 4, 6],
            bots: vec![Some(1)],
            ..default()
        });
        replay.commands = vec![(0, Command::Surrender { owner: 5 })];
        let mut app = app(replay);
        assert_eq!(net(&app).side(), Some(5));
        assert_eq!(app.world().resource::<Game>().color_of(5), 4);
        advance(&mut app, 50);
        wait_tick(&mut app, 1);
        net(&app).set_playback_paused(true);
        let fog = |a: &App| {
            let g = a.world().resource::<Game>();
            client::logic::fow::fog_enabled(
                g.play_side(),
                &g.teams,
                &g.balloon,
                g.match_over,
                false,
                true,
            )
        };
        assert!(!fog(&app));
        app.world_mut()
            .resource_mut::<NetRes>()
            .set_playback_side(7);
        advance(&mut app, 500);
        assert!(fog(&app));
        assert_eq!(net(&app).world().unwrap().tick, 1);
        assert_eq!(app.world().resource::<Game>().play_side(), Some(7));
    }

    #[test]
    fn playback_checks_each_fog_axis_before_starting() {
        let max = fow::FOG_TEX_MAX as u32;
        let mut replay = battle(1, 0, 7);
        for (w, h) in [(max, 1), (1, max)] {
            replay.map = sim::Map::open(w, h);
            validate(&replay).unwrap();
        }
        for (w, h) in [(max + 1, 1), (1, max + 1)] {
            replay.map = sim::Map::open(w, h);
            assert!(matches!(
                NetRes::from_replay(replay.clone()),
                Err(e) if e.contains("тумана")
            ));
        }
    }

    #[test]
    fn playback_checks_participants_separately_from_host_sides() {
        let mut replay = battle(1, 0, 7);
        replay.teams = vec![0; sim::MAX_PLAYERS];
        replay.nations = vec![0; sim::MAX_PLAYERS];
        replay
            .start_resources
            .resize(sim::MAX_PLAYERS, Default::default());
        let max = crate::lobby::MAX_NON_SPECTATORS as u8;
        replay.start = Some(MatchStart {
            slots: (0..max - 1).chain([10]).collect(),
            ..default()
        });
        validate(&replay).unwrap();
        replay.teams.push(0);
        assert!(validate(&replay).is_err());
        replay.teams.pop();
        for slots in [
            vec![],
            vec![2, 5, 2],
            vec![sim::MAX_PLAYERS as u8],
            (0..=max).collect(),
        ] {
            replay.start.as_mut().unwrap().slots = slots;
            assert!(validate(&replay).is_err());
        }
    }

    #[test]
    fn playback_checks_start_points_before_deployment() {
        let mut replay = battle(1, 0, 7);
        replay.start = Some(MatchStart {
            slots: vec![2, 5],
            ..default()
        });
        let points = |n: usize| (0..n).map(|x| sim::V2::from_int(x as i32, 1)).collect();
        for n in [0, sim::start::MAX_START_POINTS] {
            replay.start.as_mut().unwrap().points = points(n);
            validate(&replay).unwrap();
        }
        for invalid in [
            points(sim::start::MAX_START_POINTS + 1),
            vec![sim::V2::ZERO; 2],
            vec![sim::V2::from_int(-1, 0)],
            vec![sim::V2::from_int(0, replay.map.height() as i32)],
        ] {
            replay.start.as_mut().unwrap().points = invalid;
            assert!(validate(&replay).is_err());
        }
    }

    #[test]
    fn playback_bad_files_and_versions() {
        let path = std::env::temp_dir().join(format!("Проверка-{}.Replay", std::process::id()));
        let mut replay = battle(1, 3, 7);
        let mut bytes = replay.encode().unwrap();
        let read = |b: &[u8]| {
            std::fs::write(&path, b).unwrap();
            NetRes::open_replay(&path)
        };
        assert!(read(&bytes).is_ok());
        assert!(read(&bytes[..bytes.len() - 1]).is_err());
        bytes.push(0);
        assert!(read(&bytes).is_err());
        replay.start = Some(MatchStart {
            slots: vec![3, 3],
            ..default()
        });
        assert!(read(&replay.encode().unwrap())
            .unwrap_err()
            .contains("номер игрока"));
        replay.start = None;
        replay.commands.reverse();
        assert!(read(&replay.encode().unwrap()).is_err());
        replay.version -= 1;
        assert!(read(&replay.encode().unwrap())
            .unwrap_err()
            .contains("Версия"));
        std::fs::remove_file(path).unwrap();
        assert!(NetRes::from_replay(replay).is_err());
    }
}
