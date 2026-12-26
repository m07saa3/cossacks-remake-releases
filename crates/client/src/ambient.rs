//! Эмбиент-петли (`doambientsound.inc`, `gui.script:3234-3335`).
//!
//! Пять петель из СЕМИ ambient-потоков оригинала; оставшиеся два — `music` и
//! `battle` — живут в [`crate::music`] (там же разобрано, что `battle`
//! звучит и в партии, а не только в меню). Две играют всегда вне главного
//! меню с постоянной громкостью, три слышны ровно настолько, насколько их
//! насчитал кадр:
//!
//! | Петля | Громкость | Откуда |
//! |---|---|---|
//! | `amb_wind` | 0.2 постоянно | `doambientsound.inc:59`, `:77` |
//! | `amb_atmosphere` | 1.0 постоянно | `:167`, `:185` |
//! | `amb_windmill` | `max(1-(dst-20)/40) × 0.3` по мельницам | `gui.script:3287-3301` |
//! | `amb_towneur` | то же по городским центрам, `× 1.0` | `gui.script:3294-3303` |
//! | `amb_sea` | по точкам воды в кадре, `× 0.5 × seafactor` | `gui.script:3306-3335` |
//!
//! Два уровня громкости — как в оригинале. «Громкость звука»
//! (`SetSndAmbientThreadSoundVolume`) выставляется расчётом сразу, без
//! сглаживания; «поток играет» (`SetSndAmbientThreadSetPlaying`) включается и
//! гаснет с фейдом 2 с, настроенным один раз при создании потока
//! (`SetSndAmbientThreadSetPlayingFade2(hnd, 2, name, 1)`,
//! `doambientsound.inc:68`). Слышимое = громкость звука × фейд × `svgAmbient`.
//!
//! Числа и формулы — в [`client::logic::ambient`], здесь только потоки.
//!
//! Отступления, которые не выводятся из скриптов:
//!
//! * высота объектов и воды берётся нулевой (уровень земли): в снимке клиента
//!   высоты объекта нет, а рельеф под зданием оригинал берёт из его позиции
//!   (`gui.script:3281`). На шкале 20…60 тайлов это единицы процентов;
//! * `RayCastWater` (`:3318`) заменён меткой клетки `TAG_WATER`
//!   ([`client::logic::peacetime::post_in_water`]) — тем же источником, по
//!   которому клиент ставит столбы перемирия в воде;
//! * ПРИОРИТЕТ и ДИАПАЗОНЫ потока не перенесены:
//!   `SetSndAmbientThreadPriority(10000000)` («если источников больше
//!   максимума — всё равно играть») и `SetSndAmbientThreadRanges` +
//!   `UseRanges` (`doambientsound.inc:206-208`; у ветра это осмысленные
//!   −5…100, `:75-76`, у остальных ±1000). У нас эмбиент непозиционный —
//!   одна глобальная дорожка на петлю, — и приложить диапазоны не к чему, а
//!   бороться за канал не с кем. Это именно отступление, а не «нечего
//!   переносить»: спека держит диапазоны отдельной колонкой (§5.1) и
//!   отдельным пунктом §9.3.

use crate::camera::CamRig;
use crate::game::{Game, NetRes};
use crate::music::OggCache;
use crate::sound::SoundSettings;
use crate::AppState;
use bevy::audio::Volume;
use bevy::prelude::*;
use client::logic::ambient as amb;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fow::FowRes;
    use client::logic::fow::{Fow, Source};
    use sim::building::{BuildingClass, Footprint};
    use std::time::Duration;

    #[test]
    fn fog_audio_storehouse_ambience_is_local_and_owner_independent() {
        for side in [0, 1] {
            let mut mill = BuildingClass::simple("mill", 100, Footprint::rect(2, 2));
            mill.usage = amb::USAGE_MILL;
            let mut town = BuildingClass::simple("town", 100, Footprint::rect(2, 2));
            town.usage = amb::USAGE_CENTER;
            let mut world =
                sim::World::new(1, sim::Map::open(256, 256), sim::scenario::m1_classes())
                    .with_building_classes(vec![mill, town]);
            world
                .place_building_forced(1 - side, 0, sim::Map::tile_center(32, 32))
                .unwrap();
            let mut game = Game::new();
            game.side = Some(side);
            game.buildings = client::logic::view_buildings(&world);
            game.buildings[0].built = false;
            let mut fow = FowRes::default();
            fow.fow = Fow::new(256., 256.);
            let mut rig = CamRig::default();
            rig.focus = Vec2::new(32., 32.);
            let mut app = App::new();
            app.insert_resource(game)
                .insert_resource(fow)
                .insert_resource(rig)
                .insert_resource(NetRes::for_test_world(world))
                .insert_resource(AmbientRes::load(None))
                .insert_resource(State::new(AppState::Game))
                .init_resource::<Time>()
                .init_resource::<SoundSettings>()
                .add_systems(Update, drive);
            app.world_mut().spawn((
                Camera3d::default(),
                GlobalTransform::from_translation(Vec3::new(32., 40., 32.)),
            ));
            for (sample, (x, built, playing)) in [
                (100., false, false),
                (100., true, true),
                (32., false, false),
                (32., true, true),
                (100., true, true),
                (32., true, true),
            ]
            .into_iter()
            .enumerate()
            {
                let w = app.world_mut();
                w.resource_mut::<FowRes>()
                    .fow
                    .recompute([Source { x, y: 32., dov: 4 }]);
                w.resource_mut::<Game>().buildings[0].built = built;
                w.resource_mut::<Time>()
                    .advance_by(Duration::from_secs_f32(crate::sound::TICK + 0.01));
                app.update();
                let w = app.world();
                let layer = &w.resource::<AmbientRes>().loops[WINDMILL];
                let building = &w.resource::<Game>().buildings[0];
                let vis = w.resource::<FowRes>().fow.at(building.x, building.y);
                println!(
                    "mill side={side} visibility={vis:?} built={built} volume={:.6}",
                    layer.vol
                );
                // Existing audibility contract.
                if sample >= 2 {
                    assert_eq!(layer.playing, playing);
                }
            }

            // The camera is at height 40, so the listener is at height 12.
            // Exercise both building types using own sources and exact
            // three-dimensional distances (horizontal offset: sqrt(d²-12²)).
            app.world_mut()
                .resource_mut::<FowRes>()
                .fow
                .set_enabled(false);
            for (class, layer, base) in [(0, WINDMILL, 0.3), (1, TOWN, 1.0)] {
                for (distance, built, alive, factor) in [
                    (12.0_f32, true, true, 1.0),
                    (20.0, true, true, 1.0),
                    (40.0, true, true, 0.5),
                    (59.0, true, true, 0.025),
                    (61.0, true, true, 0.0),
                    (20.0, false, true, 0.0),
                    (20.0, true, false, 0.0),
                    (20.0, true, true, 1.0),
                ] {
                    let w = app.world_mut();
                    let building = &mut w.resource_mut::<Game>().buildings[0];
                    building.owner = side;
                    building.class = class;
                    building.x = 32. + (distance * distance - 144.).sqrt();
                    building.y = 32.;
                    building.built = built;
                    building.alive = alive;
                    w.resource_mut::<Time>()
                        .advance_by(Duration::from_secs_f32(crate::sound::TICK + 0.01));
                    app.update();
                    let loops = &app.world().resource::<AmbientRes>().loops;
                    assert!((loops[layer].vol - base * factor).abs() < 1e-5);
                    assert_eq!(loops[layer].playing, factor > 0.0);
                    let other = if layer == WINDMILL { TOWN } else { WINDMILL };
                    assert_eq!(loops[other].vol, 0.0);
                    assert!(!loops[other].playing);
                }
            }
        }
    }
}

/// Метка сущности петли: по слою она ищется и ей же правится громкость.
#[derive(Component)]
pub struct AmbientVoice(usize);

/// Один поток: заявленная расчётом громкость, состояние фейда и сущность.
#[derive(Default)]
struct Loop {
    /// Имя файла и потока.
    name: &'static str,
    /// `SetSndAmbientThreadSoundVolume` — что насчитал кадр (0..1).
    vol: f32,
    /// `SetSndAmbientThreadSetPlaying` — включён ли поток.
    playing: bool,
    /// Ход фейда 2 с: 0 — поток молчит, 1 — раскрылся полностью.
    gain: f32,
    entity: Option<Entity>,
}

impl Loop {
    fn new(name: &'static str) -> Self {
        Loop { name, ..default() }
    }
}

/// Порядок слоёв в [`AmbientRes::loops`].
const WIND: usize = 0;
const ATMOSPHERE: usize = 1;
const WINDMILL: usize = 2;
const TOWN: usize = 3;
const SEA: usize = 4;

#[derive(Resource)]
pub struct AmbientRes {
    sounds: OggCache,
    loops: [Loop; 5],
    /// Накопитель такта расчёта (`gui.script:3230` идёт в такте звука).
    acc: f32,
}

impl AmbientRes {
    pub fn load(game_dir: Option<&std::path::Path>) -> Self {
        AmbientRes {
            sounds: OggCache::load(game_dir),
            loops: [
                Loop::new(amb::WIND),
                Loop::new(amb::ATMOSPHERE),
                Loop::new(amb::WINDMILL),
                Loop::new(amb::TOWN),
                Loop::new(amb::SEA),
            ],
            acc: 0.0,
        }
    }
}

/// Снос петель на переходе меню↔партия (как [`crate::music::clear_all`]).
///
/// Громкости и фейды обнуляются вместе с сущностями: у оригинала потоки живут
/// дольше, но их состояние всё равно переписывается первым же тактом
/// `doambientsound.inc`, а `amb_sea` в главном меню не считается вовсе
/// (`gui.script:3230`).
pub fn clear_all(
    mut commands: Commands,
    mut res: ResMut<AmbientRes>,
    q: Query<Entity, With<AmbientVoice>>,
) {
    for e in &q {
        commands.entity(e).despawn();
    }
    for l in &mut res.loops {
        l.entity = None;
        l.gain = 0.0;
        l.vol = 0.0;
        l.playing = false;
    }
}

/// Расчёт громкостей: такт 0.087 с, тот же, что у мировых звуков.
#[allow(clippy::too_many_arguments)] // эмбиенту нужны мир, камера и настройки
pub fn drive(
    time: Res<Time>,
    state: Res<State<AppState>>,
    settings: Res<SoundSettings>,
    game: Option<Res<Game>>,
    net: Option<Res<NetRes>>,
    rig: Option<Res<CamRig>>,
    cam: Query<(&Camera, &GlobalTransform), With<Camera3d>>,
    mut res: ResMut<AmbientRes>,
) {
    let _s = crate::perfprobe::span("  эмбиент: расчёт");
    res.acc += time.delta_secs();
    if res.acc < crate::sound::TICK {
        return;
    }
    res.acc = 0.0;

    // `SetSndAmbientThreadSetPlaying(gInterface.gamemode <> gc_gamemode_mainmenu)`
    // (`doambientsound.inc:77`, `:185`): вне партии молчат ВСЕ петли — три
    // динамические ещё и потому, что их расчёт стоит под `bprocess`
    // (`gui.script:3230`).
    let in_game = *state.get() == AppState::Game;
    res.loops[WIND].vol = amb::WIND_VOL;
    res.loops[WIND].playing = in_game;
    res.loops[ATMOSPHERE].vol = amb::ATMOSPHERE_VOL;
    res.loops[ATMOSPHERE].playing = in_game;

    let dynamics = in_game && settings.world_enabled();
    if !dynamics {
        for i in [WINDMILL, TOWN, SEA] {
            res.loops[i].playing = false;
        }
        // Громкость моря оригинал не обнуляет: она хранится на потоке и
        // продолжится с того же места (`GetSndAmbientThreadSoundVolume`,
        // `gui.script:3329`).
        return;
    }
    let (Some(game), Some(net), Some(rig)) = (game, net, rig) else {
        return;
    };
    let Ok((camera, cam_tf)) = cam.single() else {
        return;
    };
    let Some(world) = net.world() else {
        return;
    };

    let ground = (rig.focus.x, 0.0, rig.focus.y);
    let c = cam_tf.translation();
    // Мир сима 2D `(x, y)` лежит на плоскости XZ Bevy.
    let listener = amb::listener((c.x, c.y, c.z), ground);

    // --- мельницы и городские центры (`gui.script:3274-3304`) ---
    //
    // Обход у оригинала — по спискам складов ВСЕХ игроков
    // (`gPlayer[i].lists.storehouses`, `:3274-3275`), то есть чужая мельница
    // слышна так же, как своя; отбор внутри — по `usage` (`:3285`, `:3292`) и
    // по «достроено» (`:3279`).
    let built = game.buildings.iter().filter(|b| b.alive && b.built);
    let (mill, town) = amb::storehouse_volumes(
        listener,
        built.filter_map(|b| {
            let class = world.building_classes.get(b.class as usize)?;
            Some(((b.x, b.y), class.usage))
        }),
    );
    res.loops[WINDMILL].vol = mill * amb::MILL_BASE;
    res.loops[WINDMILL].playing = mill > 0.0;
    res.loops[TOWN].vol = town * amb::TOWN_BASE;
    res.loops[TOWN].playing = town > 0.0;

    // --- море (`gui.script:3306-3335`) ---
    let Some(quad) = crate::minimap::frustum_ground(camera, cam_tf) else {
        return;
    };
    let (mut min_x, mut max_x) = (f32::MAX, f32::MIN);
    let (mut min_z, mut max_z) = (f32::MAX, f32::MIN);
    for p in quad {
        min_x = min_x.min(p.x);
        max_x = max_x.max(p.x);
        min_z = min_z.min(p.y);
        max_z = max_z.max(p.y);
    }
    let (points, sea) = amb::sea_scan(listener, (min_x, min_z, max_x, max_z), |x, z| {
        client::logic::peacetime::post_in_water(world, x, z)
    });
    let target = sea * amb::SEA_BASE * amb::sea_factor(points);
    let cur = res.loops[SEA].vol;
    res.loops[SEA].vol = amb::sea_volume_step(cur, target);
    res.loops[SEA].playing = res.loops[SEA].vol > amb::SEA_PLAY;
}

/// Фейд потоков и применение громкости к сущностям.
pub fn ramp(
    mut commands: Commands,
    time: Res<Time>,
    settings: Res<SoundSettings>,
    mut assets: ResMut<Assets<AudioSource>>,
    mut res: ResMut<AmbientRes>,
    mut sinks: Query<(&AmbientVoice, &mut AudioSink)>,
) {
    let _s = crate::perfprobe::span("  эмбиент: фейд");
    let dt = time.delta_secs();
    let group = settings.group("svgAmbient");
    for i in 0..res.loops.len() {
        let target = if res.loops[i].playing { 1.0 } else { 0.0 };
        res.loops[i].gain = amb::fade_step(res.loops[i].gain, target, dt);
        // Поток заводится, когда впервые понадобился: файл весит мегабайты и
        // читается задачей пула, поэтому первые кадры петля молчит.
        if res.loops[i].entity.is_none() && res.loops[i].playing {
            let name = res.loops[i].name;
            if let Some(h) = res.sounds.track(&mut assets, name) {
                let e = commands
                    .spawn((
                        AmbientVoice(i),
                        AudioPlayer(h),
                        PlaybackSettings::LOOP.with_volume(Volume::Linear(0.0)),
                    ))
                    .id();
                res.loops[i].entity = Some(e);
            }
        }
    }
    // Погасшая петля НЕ сносится: у оригинала поток живёт всю партию, а
    // `SetSndAmbientThreadSetPlaying(False)` только глушит его (`:3302`,
    // `:3304`, `:3335`). Сносить пришлось бы перечитывать файл в 1–6 МБ на
    // каждом заходе мельницы в радиус слышимости.
    for (v, mut sink) in &mut sinks {
        let Some(l) = res.loops.get(v.0) else {
            continue;
        };
        sink.set_volume(Volume::Linear(l.vol * l.gain * group));
    }
}
#[cfg(test)]
pub(crate) fn headless_storehouse_layers(res: &AmbientRes) -> [(f32, bool); 2] {
    [WINDMILL, TOWN].map(|i| (res.loops[i].vol, res.loops[i].playing))
}
