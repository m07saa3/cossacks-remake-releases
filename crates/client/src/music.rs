//! Музыка (`docs/spec/sounds.md` §9): два «ambient-потока» — национальный трек
//! и `bat1` (боевой + музыка главного меню). Треки — родные `.ogg` из
//! Steam-копии (`data/sounds/ambient`), в git/дистрибутив не попадают.
//!
//! Поведение:
//! - главное меню — играет `bat1` (`doambientsound.inc:32,153`);
//! - в партии — трек нации игрока интерфейса (`country.script:7-41`, имя = SID
//!   нации), зацикленный;
//! - тревога/бой → кроссфейд в `bat1` (выключение 3 с, включение 5 с,
//!   `sound.script:555-557`), затишье → обратно.
//!
//! ДОПУЩЕНИЕ (белое пятно `music.md` §3.5, §8.4). Буквальные пороги 400/200 с
//! оригинала при статическом чтении дают вырожденный цикл, а владелец
//! подтвердил, что в живой игре боевая музыка слышна — значит вывод держался
//! на ложном допущении о движке, и ДЛИТЕЛЬНОСТЬ боевой музыки без замера на
//! живой игре неизвестна. Взята модель: боевое состояние держится, пока идут
//! боевые события, плюс «хвост» [`BATTLE_HOLD`] секунд тишины; вход в бой даёт
//! и ТРЕВОГА (`doprogress.inc:88` — в оригинале это единственный вход).
//!
//! Плейлиста в игре нет: в потоке `music` лежит по треку на нацию, активен
//! ровно один — трек нации игрока интерфейса, зацикленный (`music.md` §3.1,
//! §8.1). Каталог треков — [`client::logic::soundcat::MUSIC_TRACKS`].

use crate::sound::{SoundSettings, UiSoundQueue};
use crate::AppState;
use crate::{fow::FowRes, game::Game};
use bevy::audio::Volume;
use bevy::prelude::*;
use bevy::tasks::{block_on, poll_once, AsyncComputeTaskPool, Task};
use client::logic::soundcat;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Кроссфейд, сек (`sound.script:555-557`).
const FADE_IN: f32 = 5.0;
const FADE_OUT: f32 = 3.0;
/// «Хвост» боевого состояния после последнего боевого события, сек (допущение,
/// см. модуль). Держит боевую музыку, пока идёт бой, и немного после.
const BATTLE_HOLD: f32 = 20.0;

/// Какой слой играет сущность музыки.
#[derive(Clone, Copy, PartialEq)]
enum Layer {
    /// Трек нации (мирная фаза партии).
    National,
    /// `bat1` — бой в партии и музыка меню.
    Battle,
}

#[derive(Component)]
pub struct MusicVoice {
    layer: Layer,
}

/// Состояние трека в кэше (кирпич N-P25).
///
/// Зачем стадия, а не сразу хэндл: трек нации весит 8–16 МБ, и `std::fs::read`
/// прямо в системе стоил кадру 60 мс на холодном файле (`perf-plan.md` §10.9).
/// Чтение уехало в `AsyncComputeTaskPool`, в кадре остался `Assets::add`.
enum TrackStage {
    /// Файл читается фоновой задачей; слой этого трека пока молчит.
    Loading(Task<Option<Vec<u8>>>),
    /// Байты залиты в хранилище — играть можно.
    Ready(Handle<AudioSource>),
    /// Файла нет или он не читается: второй раз не заказываем.
    Missing,
}

/// Кэш `.ogg` из `data/sounds/ambient` — ОДИН на музыку и на эмбиент
/// ([`crate::ambient`]).
///
/// Общий он не для экономии строк: файлы лежат в одной папке, весят от 0.8 до
/// 16 МБ и читаются одинаково — задачей пула, а не в кадре (кирпич N-P25).
/// Второй экземпляр этой машинки означал бы второе место, где чтение может
/// вернуться в поток кадра.
#[derive(Default)]
pub struct OggCache {
    /// Папка `data/sounds/ambient` (None — копии игры нет, тишина).
    dir: Option<PathBuf>,
    cache: HashMap<String, TrackStage>,
}

/// Состояние музыкального слоя.
#[derive(Resource, Default)]
pub struct MusicRes {
    sounds: OggCache,
    national: Option<Entity>,
    battle: Option<Entity>,
    nat_target: f32,
    bat_target: f32,
    clock: f32,
    last_combat: f32,
    seen_combat: bool,
}

impl MusicRes {
    pub fn load(game_dir: Option<&Path>) -> Self {
        MusicRes {
            sounds: OggCache::load(game_dir),
            ..default()
        }
    }
}

impl OggCache {
    pub fn load(game_dir: Option<&Path>) -> Self {
        OggCache {
            dir: game_dir.map(|d| d.join("data").join("sounds").join("ambient")),
            cache: HashMap::new(),
        }
    }

    /// Хэндл звука по имени файла без расширения (SID нации, `bat1`, `amb_*`);
    /// `None` — файл ещё едет, его нет или копии игры нет. Зовущему это одно и
    /// то же: слой молчит и пробует снова следующим кадром.
    pub fn track(
        &mut self,
        assets: &mut Assets<AudioSource>,
        name: &str,
    ) -> Option<Handle<AudioSource>> {
        if !self.cache.contains_key(name) {
            self.order(name);
            return None;
        }
        let ready = match self.cache.get_mut(name) {
            Some(TrackStage::Ready(h)) => return Some(h.clone()),
            // Опрос РОВНО ОДИН: `poll_once` ЗАБИРАЕТ результат задачи, и
            // второй опрос вернул бы `None`, потеряв прочитанное.
            Some(TrackStage::Loading(task)) => block_on(poll_once(&mut *task)),
            _ => return None,
        };
        // Задача ещё читает — этот кадр слой молчит.
        let bytes = ready?;
        let Some(bytes) = bytes else {
            warn!("музыка: трек {name} не читается");
            self.cache.insert(name.to_string(), TrackStage::Missing);
            return None;
        };
        // Единственное, что осталось в кадре: заливка готовых байтов.
        let h = assets.add(AudioSource {
            bytes: bytes.into(),
        });
        self.cache
            .insert(name.to_string(), TrackStage::Ready(h.clone()));
        Some(h)
    }

    /// Заказать чтение файла вне потока кадра.
    fn order(&mut self, name: &str) {
        let Some(dir) = self.dir.clone() else {
            // Копии игры нет — тишина, и заказывать нечего.
            self.cache.insert(name.to_string(), TrackStage::Missing);
            return;
        };
        let path = dir.join(format!("{name}.ogg"));
        let task = AsyncComputeTaskPool::get().spawn(async move {
            let _s = crate::perfprobe::span("  муз: чтение .ogg");
            std::fs::read(&path).ok()
        });
        self.cache
            .insert(name.to_string(), TrackStage::Loading(task));
    }
}

fn spawn_voice(commands: &mut Commands, handle: Handle<AudioSource>, layer: Layer) -> Entity {
    // Стартуем с нуля — ramp плавно поднимет (кроссфейд/появление).
    commands
        .spawn((
            MusicVoice { layer },
            AudioPlayer(handle),
            PlaybackSettings::LOOP.with_volume(Volume::Linear(0.0)),
        ))
        .id()
}

/// Сброс боевых таймеров на входе в партию.
pub fn enter_game(mut res: ResMut<MusicRes>) {
    res.seen_combat = false;
    res.last_combat = res.clock;
}

/// Снос всех музыкальных сущностей (переход меню↔партия).
pub fn clear_all(
    mut commands: Commands,
    mut res: ResMut<MusicRes>,
    q: Query<Entity, With<MusicVoice>>,
) {
    for e in &q {
        commands.entity(e).despawn();
    }
    res.national = None;
    res.battle = None;
}

/// Выбор целевых громкостей слоёв и создание нужных сущностей.
#[allow(clippy::too_many_arguments)] // музыке нужны состояние, мир и настройки
pub fn drive(
    mut commands: Commands,
    time: Res<Time>,
    state: Res<State<AppState>>,
    game: Option<Res<Game>>,
    fow: Option<Res<FowRes>>,
    settings: Res<SoundSettings>,
    mut uisnd: ResMut<UiSoundQueue>,
    mut assets: ResMut<Assets<AudioSource>>,
    mut res: ResMut<MusicRes>,
) {
    let _s = crate::perfprobe::span("  муз: drive");
    res.clock += time.delta_secs();
    let vol = settings.music();

    // Меню: играет только bat1 (`doambientsound.inc:32,153`).
    if *state.get() != AppState::Game {
        res.nat_target = 0.0;
        res.bat_target = vol;
        if res.battle.is_none() {
            if let Some(h) = res.sounds.track(&mut assets, soundcat::BATTLE_TRACK) {
                let e = spawn_voice(&mut commands, h, Layer::Battle);
                res.battle = Some(e);
            }
        }
        return;
    }

    // Партия.
    let Some(game) = game else { return };
    // Национальный трек — когда мир пришёл и у нас есть игровая сторона.
    // Нация без трека (`mis`/`tat`/`lit`, `music.md` §7) остаётся без музыки:
    // оригинал в этом месте тоже не проверяет результат и играет тишину.
    let ready = game.tick.is_some() && game.play_side().is_some();
    if ready && res.national.is_none() {
        if let Some(track) = soundcat::music_track_by_cid(game.nation) {
            if let Some(h) = res.sounds.track(&mut assets, track) {
                let e = spawn_voice(&mut commands, h, Layer::National);
                res.national = Some(e);
            }
        }
    }

    // Бой: боевое событие или ТРЕВОГА продлевают боевое состояние.
    // Тревога — вход оригинала (`doprogress.inc:88`), боевые cues — наша
    // модель вместо вырожденных порогов 400/200 (см. шапку модуля).
    // Модель боевой музыки использует только наблюдаемые события: скрытый
    // дальний бой не должен сообщать о себе через глобальный музыкальный слой.
    let visible_combat = fow.as_ref().is_some_and(|fow| {
        game.cues.iter().any(|c| {
            // Вне карты Fow::at возвращает Visible для нужд интерфейса.
            // Разрыв снаряда за границей карты не подтверждает обзор боя.
            c.cue.is_combat()
                && (!fow.fow.enabled()
                    || (c.x >= 0.0 && c.x < game.map_w && c.y >= 0.0 && c.y < game.map_h))
                && fow.shows_world(c.x, c.y)
        })
    });
    if uisnd.take_alarm() || visible_combat {
        res.last_combat = res.clock;
        res.seen_combat = true;
    }
    let battle = res.seen_combat && (res.clock - res.last_combat) < BATTLE_HOLD;

    if battle {
        res.nat_target = 0.0;
        res.bat_target = vol;
        if res.battle.is_none() {
            if let Some(h) = res.sounds.track(&mut assets, soundcat::BATTLE_TRACK) {
                let e = spawn_voice(&mut commands, h, Layer::Battle);
                res.battle = Some(e);
            }
        }
    } else {
        res.bat_target = 0.0;
        res.nat_target = if res.national.is_some() { vol } else { 0.0 };
    }
}

/// Шаг кроссфейда: включение за [`FADE_IN`] секунд, выключение за
/// [`FADE_OUT`] (`sound.script:555-557, 575-577`). Скорость считается от ПОЛНОЙ
/// шкалы 0..1, поэтому фейд длится ровно эти секунды при любой цели.
fn fade_step(cur: f32, target: f32, dt: f32) -> f32 {
    let fade = if target > cur { FADE_IN } else { FADE_OUT };
    let step = dt / fade.max(0.05);
    cur + (target - cur).clamp(-step, step)
}

/// Плавное ведение громкостей к целям; выгоревший слой сносится.
pub fn ramp(
    mut commands: Commands,
    time: Res<Time>,
    mut res: ResMut<MusicRes>,
    mut q: Query<(Entity, &MusicVoice, &mut AudioSink)>,
) {
    let _s = crate::perfprobe::span("  муз: ramp");
    let dt = time.delta_secs();
    for (e, v, mut sink) in &mut q {
        let target = match v.layer {
            Layer::National => res.nat_target,
            Layer::Battle => res.bat_target,
        };
        let cur = sink.volume().to_linear();
        let next = fade_step(cur, target, dt);
        sink.set_volume(Volume::Linear(next));
        if target <= 0.0 && next < 0.01 {
            commands.entity(e).despawn();
            match v.layer {
                Layer::National => res.national = None,
                Layer::Battle => res.battle = None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use client::logic::{
        fow::{Fow, Source},
        soundgrid::Cue,
        WorldCue,
    };
    use std::time::Duration;

    fn music_app(side: u8) -> App {
        let mut app = App::new();
        let mut game = Game::new();
        game.side = Some(side);
        game.map_w = 512.;
        game.map_h = 384.;
        let mut fow = FowRes::default();
        fow.fow = Fow::new(game.map_w, game.map_h);
        app.insert_resource(game)
            .insert_resource(fow)
            .insert_resource(State::new(AppState::Game))
            .init_resource::<Time>()
            .init_resource::<SoundSettings>()
            .init_resource::<UiSoundQueue>()
            .init_resource::<Assets<AudioSource>>()
            .init_resource::<MusicRes>()
            .add_systems(Update, drive);
        app
    }

    #[test]
    fn fog_audio_music_only_observed_combat_or_alarm() {
        for side in [0, 1] {
            let mut app = music_app(side);
            // Combat in the enemy's distant sector. Move our sight in and out.
            for (x, cue, alarm, audible) in [
                (8., Cue::Musket, false, false),
                (400., Cue::Musket, false, true),
                (8., Cue::Musket, false, false),
                (400., Cue::WorkWood, false, false),
                (400., Cue::Musket, false, true),
                (8., Cue::Musket, true, true),
            ] {
                let w = app.world_mut();
                w.resource_mut::<Time>()
                    .advance_by(Duration::from_secs_f32(BATTLE_HOLD + 1.));
                w.resource_mut::<FowRes>()
                    .fow
                    .recompute([Source { x, y: 300., dov: 4 }]);
                w.resource_mut::<Game>().cues = vec![WorldCue {
                    cue,
                    x: 400.,
                    y: 300.,
                }];
                if alarm {
                    w.resource_mut::<UiSoundQueue>().alarm();
                }
                app.update();
                assert_eq!(app.world().resource::<MusicRes>().bat_target > 0., audible);
            }
        }
    }

    #[test]
    fn fog_audio_music_checks_map_edges_only_with_fog_enabled() {
        for side in [0, 1] {
            let mut app = music_app(side);
            for (enabled, x, y, battle) in [
                (true, -0.5, 300., false),
                (true, 512., 300., false),
                (true, 400., -0.5, false),
                (true, 400., 384., false),
                (true, 511., 300., true),
                (false, 512., 300., true),
                (false, 400., 384., true),
                (false, 400., 300., true),
                (true, 512., 300., false),
            ] {
                let w = app.world_mut();
                w.resource_mut::<Time>()
                    .advance_by(Duration::from_secs_f32(BATTLE_HOLD + 1.));
                let mut res = w.resource_mut::<FowRes>();
                res.fow.set_enabled(enabled);
                res.fow.recompute([Source {
                    x: 511.,
                    y: 300.,
                    dov: 4,
                }]);
                w.resource_mut::<Game>().cues = vec![WorldCue {
                    cue: Cue::Explosion,
                    x,
                    y,
                }];
                app.update();
                assert_eq!(
                    app.world().resource::<MusicRes>().bat_target > 0.,
                    battle,
                    "side={side}, fog={enabled}, cue=({x}, {y})"
                );
            }
        }
    }

    /// `music.md` §9.1-9.2: трек — по SID нации игрока интерфейса, меню и бой
    /// играют `bat1`; нация без трека даёт `None`, а не панику.
    #[test]
    fn track_choice_follows_nation() {
        assert_eq!(soundcat::music_track_by_cid(4), Some("rus"));
        assert_eq!(soundcat::music_track_by_cid(2), Some("eng"));
        assert_eq!(soundcat::music_track_by_cid(12), None, "mis без трека");
        assert_eq!(soundcat::BATTLE_TRACK, "bat1");
    }

    /// §9.3 «якорь»: плейлиста нет. В коде не должно быть ни очереди треков,
    /// ни перехода к следующему — активный трек один и зациклен сам на себя.
    #[test]
    fn there_is_no_playlist() {
        // Берём код ДО тестового модуля: иначе тест ловит собственные строки.
        let src = include_str!("music.rs");
        let code = src.split("#[cfg(test)]").next().unwrap_or_default();
        assert!(
            !code.contains("shuffle") && !code.contains("next_track"),
            "появился плейлист — это отступление, его надо заводить решением владельца"
        );
        assert_eq!(soundcat::MUSIC_TRACKS.len(), 21, "по треку на нацию");
    }

    /// Кроссфейд: включение 5 с, выключение 3 с (`sound.script:555-557`).
    /// Шкала полная, поэтому за 1 с включения набирается ровно 1/5 громкости.
    #[test]
    fn crossfade_takes_five_in_three_out() {
        assert_eq!(FADE_IN, 5.0);
        assert_eq!(FADE_OUT, 3.0);
        let mut v = 0.0;
        for _ in 0..10 {
            v = fade_step(v, 1.0, 0.1); // 1 с включения
        }
        assert!((v - 0.2).abs() < 1e-5, "за 1/5 фейда набралось {v}");
        let mut v = 1.0;
        for _ in 0..10 {
            v = fade_step(v, 0.0, 0.1); // 1 с выключения
        }
        assert!((v - 2.0 / 3.0).abs() < 1e-5, "за 1/3 фейда осталось {v}");
        // Цель достигается точно, без перелёта.
        assert_eq!(fade_step(0.9, 1.0, 10.0), 1.0);
        assert_eq!(fade_step(0.1, 0.0, 10.0), 0.0);
    }

    /// Сторож кирпича N-P25: чтение трека (8–16 МБ) обязано жить ВНУТРИ
    /// задачи пула, а не в теле системы. Синхронный `fs::read` в кадре стоил
    /// спайка 60 мс на холодном файле (`perf-plan.md` §10.9).
    #[test]
    fn the_only_file_read_lives_inside_the_task() {
        let src = include_str!("music.rs");
        // Берём код ДО тестового модуля и БЕЗ комментариев: иначе сторож
        // ловит собственную объяснительную строку.
        let code: String = src
            .split("#[cfg(test)]")
            .next()
            .unwrap_or_default()
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join(" ");
        let at: Vec<usize> = code
            .match_indices("std::fs::read")
            .map(|(i, _)| i)
            .collect();
        assert_eq!(at.len(), 1, "чтений файла должно остаться ровно одно");
        let spawn = code
            .find("AsyncComputeTaskPool::get().spawn")
            .expect("чтение заказывается задаче пула");
        assert!(at[0] > spawn, "чтение вернулось в поток кадра");
    }

    /// Трек приезжает из задачи и переживает ВТОРОЙ опрос: `poll_once`
    /// ЗАБИРАЕТ результат, и стадия обязана смениться на `Ready` в тот же
    /// раз, иначе прочитанные байты потеряются навсегда.
    #[test]
    fn track_arrives_from_the_task_and_survives_a_second_ask() {
        AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::default);
        let root = std::env::temp_dir().join(format!("cr-music-{}", std::process::id()));
        let dir = root.join("data").join("sounds").join("ambient");
        std::fs::create_dir_all(&dir).expect("временная папка");
        std::fs::write(dir.join("tst.ogg"), b"OggS-not-really").expect("временный трек");

        let mut res = MusicRes::load(Some(&root));
        let mut assets = Assets::<AudioSource>::default();
        assert!(
            res.sounds.track(&mut assets, "tst").is_none(),
            "первый заход только заказывает чтение и не держит кадр"
        );
        let mut got = None;
        for _ in 0..2000 {
            got = res.sounds.track(&mut assets, "tst");
            if got.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let got = got.expect("трек так и не приехал");
        assert_eq!(
            res.sounds.track(&mut assets, "tst"),
            Some(got),
            "второй заход потерял забранный результат задачи"
        );
        // Отсутствующий трек не заказывается по кругу. Проверять надо СТАДИЮ
        // после того, как задача отработала: первый заход отдаёт `None` в
        // любом случае — по ветке «ключа ещё нет», — и утверждение про
        // `None` истинно даже при полностью сломанном трёхзначном кэше.
        for _ in 0..2000 {
            if res.sounds.track(&mut assets, "нет-такого").is_none()
                && matches!(
                    res.sounds.cache.get("нет-такого"),
                    Some(TrackStage::Missing)
                )
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(
            matches!(
                res.sounds.cache.get("нет-такого"),
                Some(TrackStage::Missing)
            ),
            "отсутствующий трек обязан осесть в `Missing`, иначе его будут заказывать каждый кадр"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Боевая фаза держится «хвостом» после последнего события; тревога — тот
    /// же вход, что и боевые cues (`doprogress.inc:86-89`).
    #[test]
    fn battle_hold_window() {
        assert_eq!(BATTLE_HOLD, 20.0);
        let active = |since: f32| since < BATTLE_HOLD;
        assert!(active(0.0));
        assert!(active(19.9));
        assert!(!active(20.1), "через хвост — возврат к национальной");
    }
}
