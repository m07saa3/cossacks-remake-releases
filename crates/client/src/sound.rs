//! Звук боя и работы (пакет «Клиент-4»): родные `.ogg` из Steam-копии игрока
//! (`data/sounds/units`), читаются с диска в рантайме — в git и дистрибутив
//! ассеты GSC не попадают. Папки/устройства нет — тишина, без падений.
//!
//! Архитектура оригинала (`docs/spec/sounds.md` §3.2): событие мира не играет
//! звук напрямую, а кладёт заявку в ячейку пространственной сетки
//! ([`client::logic::soundgrid`]); раз в ~0.087 с проход схлопывает соседние
//! заявки того же вида, отсекает далёкие и играет **не более одного** сэмпла на
//! кластер. Отсюда: «залпа» в C3 нет (§7.2) — двадцать мушкетов в ячейке дают
//! один выстрел, слитый сеткой. Затухание — линейное до радиуса вида (белое
//! пятно §8.3, выбрана линейная модель). Полифония ограничена 48 каналами.
//!
//! Громкости и приоритеты берутся из `.snd` ([`importer::snd`]) — скриптовая
//! `loudness` задаёт только радиус, реальная громкость файла лежит там
//! (`arrow 0.15`, `sabre 0.3`, `workconstruct 0.2`).

use crate::camera::{self, CamRig};
use crate::game::Game;
use crate::input::SelRes;
use crate::{GameDirRes, GameEnt};
use bevy::audio::Volume;
use bevy::prelude::*;
use client::logic;
use client::logic::footsteps::{self, StepType};
use client::logic::soundcat;
use client::logic::soundgrid::{self, Cue, RequestGrid, SoundGrid, MAX_CHANNELS};
use client::logic::uisound::VoicePool;
use serde::{Deserialize, Serialize};
use sim::BuildingId;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

/// Такт звукового прохода, сек (`0.067+0.02`, `gui.script:3223`).
pub const TICK: f32 = 0.087;
/// Порог такта прохода шагов, сек (`deltatime > 0.09`, `gui.script:2835`).
const STEP_TICK: f32 = 0.09;
/// Шаг звучит каждый 3-й такт (`ifreq = 3`, «temp fix», `gui.script:2902`).
const STEP_EVERY: u64 = 3;

/// Громкости профиля (`profile.script:10-16`, `docs/spec/music.md` §3.7).
///
/// Пять групп движка (`svgMusic`, `svgAmbient`, `svgSFX`, `svgInterface`,
/// `svgVoice`) плюс общий `Sound.Master`; итоговая громкость — ПРОИЗВЕДЕНИЕ
/// группы на мастер (белое пятно `music.md` §8.5, выбрана линейная модель).
/// `svgVoice` мёртвая: ни один звук в неё не назначен и ползунка нет — поэтому
/// поля для неё здесь нет вовсе.
///
/// Ресурс, а не константы: экран настроек применяет ползунок сразу при
/// перетаскивании (`eventsettings.inc:362-399`) — это делает
/// [`crate::settings::apply`], единственный писатель этого ресурса. Сами
/// значения живут в хранилище настроек ([`crate::settings::SettingsStore`],
/// improvements `settings-global-single-store`), отсюда serde.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SoundSettings {
    pub master: f32,
    pub music: f32,
    pub ambient: f32,
    pub fx: f32,
    pub interface: f32,
    /// `sndmute` — глушит ВСЕ группы разом (`doambientsound.inc:215-217`).
    pub mute: bool,
}

impl Default for SoundSettings {
    /// Значения профиля по умолчанию (`profile.script:11-16`).
    fn default() -> Self {
        SoundSettings {
            master: 0.75,
            music: 0.75,
            ambient: 0.75,
            fx: 0.75,
            interface: 0.5,
            mute: false,
        }
    }
}

impl SoundSettings {
    /// Значения после «сброса настроек» (`profile.script:241-246`) — отличаются
    /// от стартовых ровно интерфейсом: 0.33 вместо 0.5. Зовёт их кнопка «По
    /// умолчанию» экрана настроек ([`crate::settings::defaults_for_tab`]).
    pub fn after_reset() -> Self {
        SoundSettings {
            interface: 0.33,
            ..SoundSettings::default()
        }
    }

    /// Громкость группы `.snd` с учётом мастера и mute; зажата в 0..1
    /// (`profile.script:507-512`).
    pub fn group(&self, group: &str) -> f32 {
        if self.mute {
            return 0.0;
        }
        let g = match group {
            "svgMusic" => self.music,
            "svgAmbient" => self.ambient,
            "svgInterface" => self.interface,
            // `svgSFX` и всё неизвестное — эффекты (умолчание `.snd`).
            _ => self.fx,
        };
        (g.clamp(0.0, 1.0) * self.master.clamp(0.0, 1.0)).clamp(0.0, 1.0)
    }

    /// Мировые звуки (заявки сетки, шаги) — группа `svgSFX`.
    pub fn world(&self) -> f32 {
        self.group("svgSFX")
    }

    /// Музыка — группа `svgMusic`.
    pub fn music(&self) -> f32 {
        self.group("svgMusic")
    }

    /// `gSoundManager.bprocess`: весь мировой звук выключается при
    /// `sndmute > 0 or sndmaster = 0 or sndfx = 0` (`doinitialize.inc:255`).
    /// Музыки это НЕ касается (`music.md` §3.7).
    pub fn world_enabled(&self) -> bool {
        !self.mute && self.master > 0.0 && self.fx > 0.0
    }
}

/// Метка играющего мирового звука — по ней считается занятость каналов.
#[derive(Component)]
pub struct SfxVoice;

/// Семейство вариантов одного вида звука + громкость/приоритет из `.snd`.
#[derive(Default)]
struct Family {
    handles: Vec<Handle<AudioSource>>,
    /// Длительность каждого варианта, сек (нужна полифонии 2D-звуков).
    durations: Vec<f32>,
    /// `DefVolume` файла (0..1).
    volume: f32,
    /// `DefPriority` — при нехватке каналов держатся громкие приоритеты.
    priority: f32,
    /// `VolumeGroup` файла: у части интерфейсных сэмплов это `svgSFX`, а не
    /// `svgInterface` (`interface.snd:134-235`, `music.md` §4.5).
    group: String,
}

/// Банк звуков матча: семейства по видам + накопитель заявок сетки.
#[derive(Resource, Default)]
pub struct SoundBank {
    /// Индекс = [`Cue::key`].
    families: Vec<Family>,
    grid: Option<RequestGrid>,
    map_w: f32,
    map_h: f32,
    acc: f32,
    /// Круговой выбор варианта (без rand в клиенте — детерминизма это не
    /// касается, но и энтропию тянуть незачем).
    salt: usize,
    /// Семейства шагов, индекс = [`StepType::index`] (`sounds.md` §3.3).
    steps: Vec<Family>,
    /// Накопитель такта прохода шагов и его счётчик (`progresstick`).
    step_acc: f32,
    step_tick: u64,
    /// Общий круговой вариант шага (`gint_soundsteptick`, `gui.script:2757`).
    step_salt: usize,
}

#[cfg(test)]
pub(crate) fn headless_world_bank() -> SoundBank {
    SoundBank {
        families: CUES
            .iter()
            .map(|_| Family {
                handles: vec![Handle::default()],
                durations: vec![0.1],
                volume: 1.0,
                ..default()
            })
            .collect(),
        ..default()
    }
}

/// Все виды [`Cue`] по порядку ключей — для сборки таблицы семейств.
const CUES: [Cue; 15] = [
    Cue::Pike,
    Cue::Sabre,
    Cue::Musket,
    Cue::Arrow,
    Cue::Cannon,
    Cue::ArrowImpact,
    Cue::Explosion,
    Cue::DeathInf,
    Cue::DeathCav,
    Cue::DeathArt,
    Cue::DeathShip,
    Cue::DeathBuilding,
    Cue::WorkWood,
    Cue::WorkStone,
    Cue::WorkConstruct,
];

/// Загрузка семейства ПО ИМЕНАМ каталога ([`soundcat::LIBRARY`]) — по слотам, в
/// том же порядке, что регистрирует `sound.script`. Именно по именам, а не по
/// префиксу: `arrow` не должен цеплять `arrowimpact`, `shotcannon` —
/// `shotcannoncannister`, а `cannonballhitship` вообще собран из чужих файлов
/// (`sound.script:196-199`).
fn load_family(
    entries: &[importer::snd::SndEntry],
    dir: &std::path::Path,
    names: &[String],
    assets: &mut Assets<AudioSource>,
) -> Family {
    let mut fam = Family::default();
    for name in names {
        let entry = entries.iter().find(|e| &e.name == name);
        let file = entry
            .filter(|e| !e.file.is_empty())
            .map(|e| e.file.clone())
            .unwrap_or_else(|| format!("{name}.ogg"));
        match std::fs::read(dir.join(&file)) {
            Ok(bytes) => {
                if let Some(e) = entry {
                    // `.snd` — источник реальной громкости и приоритета:
                    // скриптовая `loudness` задаёт только радиус.
                    fam.volume = e.volume;
                    fam.priority = e.priority;
                    fam.group = e.group.clone();
                }
                fam.durations
                    .push(soundcat::ogg_duration(&bytes).unwrap_or(1.0));
                fam.handles.push(assets.add(AudioSource {
                    bytes: bytes.into(),
                }));
            }
            Err(err) => warn!("звук {file} не читается: {err}"),
        }
    }
    fam
}

/// Имена файлов вида звука по каталогу.
fn cue_files(cue: Cue) -> Vec<String> {
    soundcat::library(cue.lib()).map_or_else(Vec::new, |l| l.files.names())
}

/// Имена файлов по имени семейства: из каталога, а неизвестное имя (`bld*`,
/// `upg*`) — один одноимённый файл (`_misc_PlaySound`, `misc.script:6658`).
fn named_files(name: &str) -> Vec<String> {
    soundcat::library(name).map_or_else(|| vec![name.to_string()], |l| l.files.names())
}

/// Загрузка банка на входе в матч (повторный вход перечитывает с диска — файлы
/// маленькие, хэндлы прошлого матча освобождаются перезаписью ресурса).
/// Заодно сбрасывает отслеживание выделения/достройки процессного UI-банка.
pub fn setup(
    mut commands: Commands,
    game_dir: Res<GameDirRes>,
    mut assets: ResMut<Assets<AudioSource>>,
    mut ui: ResMut<UiSoundBank>,
) {
    ui.reset_tracking();
    let mut bank = SoundBank {
        families: (0..CUES.len()).map(|_| Family::default()).collect(),
        steps: (0..footsteps::STEP_TYPES)
            .map(|_| Family::default())
            .collect(),
        ..default()
    };
    if let Some(dir) = game_dir.0.as_deref() {
        let units = dir.join("data").join("sounds").join("units");
        let entries = importer::snd::load_snd(&units.join("units.snd")).unwrap_or_default();
        for cue in CUES {
            bank.families[cue.key() as usize] =
                load_family(&entries, &units, &cue_files(cue), &mut assets);
        }
        for st in StepType::ALL {
            let files = named_files(st.prefix());
            bank.steps[st.index()] = load_family(&entries, &units, &files, &mut assets);
        }
        let combat: usize = bank.families.iter().map(|f| f.handles.len()).sum();
        let walk: usize = bank.steps.iter().map(|f| f.handles.len()).sum();
        info!("звук: загружено {combat} боевых и {walk} шаговых сэмплов из units.snd");
    }
    commands.insert_resource(bank);
}

/// Проигрывание мировых звуков: заявки в сетку каждый кадр, проход раз в такт.
pub fn play(
    mut commands: Commands,
    time: Res<Time>,
    game: Res<Game>,
    rig: Res<CamRig>,
    settings: Res<SoundSettings>,
    mut bank: ResMut<SoundBank>,
    voices: Query<(), With<SfxVoice>>,
) {
    // Звук выключен — заявок нет вовсе (`gSoundManager.bprocess`, §6).
    if !settings.world_enabled() {
        bank.grid = None;
        return;
    }
    // Сетка привязана к размеру карты; пришла/сменилась — пересоздаём.
    if game.map_w > 0.0
        && (bank.grid.is_none() || bank.map_w != game.map_w || bank.map_h != game.map_h)
    {
        bank.grid = Some(RequestGrid::new(SoundGrid::new(game.map_w, game.map_h)));
        bank.map_w = game.map_w;
        bank.map_h = game.map_h;
    }
    // В sim начало координат в углу карты, у SoundGrid — в центре
    // (misc.script:1975–1991). Сдвигаем и источники, и слушателя.
    let origin = Vec2::new(game.map_w, game.map_h) * 0.5;
    if let Some(grid) = bank.grid.as_mut() {
        for c in &game.cues {
            grid.request(c.cue.key(), c.x - origin.x, c.y - origin.y);
        }
    }

    bank.acc += time.delta_secs();
    if bank.acc < TICK {
        return;
    }
    bank.acc = 0.0;

    let listener = (rig.focus.x - origin.x, rig.focus.y - origin.y);
    let SoundBank {
        families,
        grid,
        salt,
        ..
    } = &mut *bank;
    let Some(grid) = grid.as_mut() else {
        return;
    };
    if grid.is_empty() {
        return;
    }
    let emits = grid.resolve(listener, 0.0, |k| cue_of(k).map_or(0.0, Cue::radius));
    // Лимит каналов: громкие приоритеты `.snd` держатся за канал, тихие
    // отсекаются (`sounds.md` §6, §9.9).
    let free = MAX_CHANNELS.saturating_sub(voices.iter().count());
    let emits = soundgrid::budget(
        emits,
        |k| families.get(k as usize).map_or(0.0, |f| f.priority),
        free,
    );

    let world_vol = settings.world();
    for e in emits {
        let Some(fam) = families.get(e.kind as usize) else {
            continue;
        };
        if fam.handles.is_empty() {
            continue;
        }
        let Some(cue) = cue_of(e.kind) else { continue };
        let vol = fam.volume * soundgrid::attenuation(e.dist, cue.radius()) * world_vol;
        if vol <= 0.001 {
            continue;
        }
        *salt = salt.wrapping_add(1);
        let h = fam.handles[*salt % fam.handles.len()].clone();
        commands.spawn((
            GameEnt,
            SfxVoice,
            AudioPlayer(h),
            PlaybackSettings::DESPAWN.with_volume(Volume::Linear(vol)),
        ));
    }
}

/// Обратное отображение ключа сетки в вид (порядок [`CUES`] = порядок ключей).
fn cue_of(key: u8) -> Option<Cue> {
    CUES.get(key as usize).copied()
}

/// Шаги ходьбы (`sounds.md` §3.3) — ОТДЕЛЬНЫЙ путь от сетки: раз в ~0.09 с
/// такт, каждый 3-й такт для каждого непустого счётчика играется ОДИН звук от
/// позиции слушателя, громкостью по средней дальности идущих до центра кадра.
#[allow(clippy::too_many_arguments)] // шагам нужны мир, камера, окно и настройки
pub fn footsteps(
    mut commands: Commands,
    time: Res<Time>,
    game: Res<Game>,
    windows: Query<&Window>,
    cam: Query<(&Camera, &GlobalTransform), With<Camera3d>>,
    settings: Res<SoundSettings>,
    mut bank: ResMut<SoundBank>,
    voices: Query<(), With<SfxVoice>>,
) {
    if !settings.world_enabled() {
        return;
    }
    bank.step_acc += time.delta_secs();
    if bank.step_acc < STEP_TICK {
        return;
    }
    // Такт прошёл: как оригинал, «lastprogresstime := now» и progresstick++.
    bank.step_acc = 0.0;
    bank.step_tick = bank.step_tick.wrapping_add(1);
    if !bank.step_tick.is_multiple_of(STEP_EVERY) {
        return;
    }
    // Кадр (окно/камера) нужен для круга фрустума; в headless его нет — тишина.
    let Ok(window) = windows.single() else {
        return;
    };
    let Ok((camera, cam_tf)) = cam.single() else {
        return;
    };
    let Some((center, rad)) = camera::ground_frustum(camera, cam_tf, window) else {
        return;
    };
    let counters = footsteps::footstep_counters(
        &game.units,
        |c| game.class_snd.get(c as usize).map(|s| s.step),
        (center.x, center.y),
        rad,
    );
    let mut active = voices.iter().count();
    let SoundBank {
        steps, step_salt, ..
    } = &mut *bank;
    for st in StepType::ALL {
        if active >= MAX_CHANNELS {
            break;
        }
        let (count, sum) = counters[st.index()];
        if count == 0 {
            continue;
        }
        let fam = &steps[st.index()];
        if fam.handles.is_empty() {
            continue;
        }
        // basevol·(rad−avg)/rad · громкость файла · группа эффектов.
        let vol = footsteps::footstep_volume(st.base_vol(), sum, count, rad)
            * fam.volume
            * settings.world();
        if vol <= 0.001 {
            continue;
        }
        // Вариант — по ОБЩЕМУ счётчику (не rand), инкремент на каждый звук.
        *step_salt = step_salt.wrapping_add(1);
        let h = fam.handles[*step_salt % fam.handles.len()].clone();
        commands.spawn((
            GameEnt,
            SfxVoice,
            AudioPlayer(h),
            PlaybackSettings::DESPAWN.with_volume(Volume::Linear(vol)),
        ));
        active += 1;
    }
}

/// Очередь интерфейсных звуков от КОМАНД UI: системы ввода и панели кладут
/// заявку, [`ui_queue`] её сливает. Так «проведение из команд» (`sounds.md`
/// §3.5) остаётся явным и не размазано по звуковому модулю.
#[derive(Resource, Default)]
pub struct UiSoundQueue {
    /// Индексные звуки этого кадра (`_sound_PlaySound`, без антидребезга).
    pending: Vec<&'static str>,
    /// Тревога этого кадра: звук `alarm` (`doprogress.inc:86`) и попытка уйти
    /// в боевую музыку (`:88`). Флаг, а не звук в очереди, потому что читателя
    /// два — [`ui_queue`] и `crate::music::drive`.
    alarm: bool,
}

impl UiSoundQueue {
    /// Звук постановки постройки/найма (`construct`, `onmousedown.inc:197,252`).
    pub fn construct(&mut self) {
        self.pending.push("construct");
    }
    /// Звук отмены (`cancel`, `onmousedown.inc:452,472,644`).
    pub fn cancel(&mut self) {
        self.pending.push("cancel");
    }
    /// Нажатие клетки панели (`btnclick`, `eventunitcontrol.inc:110,219,228`) —
    /// играет ПЕРВЫМ и БЕЗУСЛОВНО, до всех проверок доступности.
    pub fn click(&mut self) {
        self.pending.push("btnclick");
    }
    /// Любой индексный звук каталога по имени (`drummer`/`bagpiper`/`officer`
    /// протяжки строя, `onmousedown.inc:625-631`).
    pub fn play(&mut self, name: &'static str) {
        self.pending.push(name);
    }
    /// Тревога «на вас напали» (`doprogress.inc:86`).
    pub fn alarm(&mut self) {
        self.pending.push("alarm");
        self.alarm = true;
    }
    /// Забрать признак тревоги (читает музыка — `_sound_MusicSwitchToBattle`).
    pub fn take_alarm(&mut self) -> bool {
        std::mem::take(&mut self.alarm)
    }
}

/// 2D-звуки интерфейса — один банк на процесс (клики есть и в меню, и в партии).
///
/// Два механизма оригинала (`music.md` §4.3) живут здесь раздельно:
/// [`UiSoundBank::play_indexed`] (варианты, без антидребезга, «все заняты —
/// тишина») и [`UiSoundBank::play_named`] (один файл, антидребезг 0.3 с).
/// Кто как играет — таблица `music.md` §4.3: `bld*`/`upg*` именные, остальное
/// индексное.
#[derive(Resource, Default)]
pub struct UiSoundBank {
    /// Папка `data/sounds/interface` (None — копии игры нет, тишина).
    dir: Option<PathBuf>,
    /// Записи `interface.snd`: реальная громкость файла и группа громкости.
    entries: Vec<importer::snd::SndEntry>,
    /// Кэш семейств по базовому имени.
    cache: HashMap<String, Family>,
    /// Полифония 2D-звуков (кто из вариантов занят, антидребезг имён).
    pool: VoicePool,
    /// Здания, замеченные недостроем: по ним ловится момент достройки.
    unbuilt_seen: HashSet<BuildingId>,
}

impl UiSoundBank {
    /// Сброс отслеживания на входе в матч (банк процессный, живёт между играми).
    fn reset_tracking(&mut self) {
        self.unbuilt_seen.clear();
    }

    /// Семейство по базовому имени, с ленивой загрузкой и кэшем. Состав файлов
    /// берётся из каталога ([`soundcat::LIBRARY`]); имени, которого в каталоге
    /// нет (`bld*`, `upg*`), соответствует один одноимённый файл.
    fn family(&mut self, assets: &mut Assets<AudioSource>, name: &str) -> &Family {
        if !self.cache.contains_key(name) {
            let files = named_files(name);
            let fam = match self.dir.clone() {
                Some(dir) => load_family(&self.entries, &dir, &files, assets),
                None => Family::default(),
            };
            self.cache.insert(name.to_string(), fam);
        }
        &self.cache[name]
    }

    /// ИНДЕКСНЫЙ звук (`_sound_PlaySound`, `sound.script:494-530`): вариант
    /// берётся перебором до свободного, все заняты — тишина, антидребезга нет.
    fn play_indexed(
        &mut self,
        commands: &mut Commands,
        assets: &mut Assets<AudioSource>,
        settings: &SoundSettings,
        name: &str,
        now: f32,
    ) {
        let fam = self.family(assets, name);
        if fam.handles.is_empty() {
            return;
        }
        let count = fam.handles.len();
        let durations = fam.durations.clone();
        let (handles, volume, group) = (fam.handles.clone(), fam.volume, fam.group.clone());
        let Some(i) = self.pool.pick_indexed(name, count, now, |i| durations[i]) else {
            return; // все экземпляры звучат — оригинал тоже промолчит
        };
        self.pool.sweep(now);
        let vol = volume * settings.group(&group);
        if vol <= 0.0 {
            return;
        }
        commands.spawn((
            AudioPlayer(handles[i].clone()),
            PlaybackSettings::DESPAWN.with_volume(Volume::Linear(vol)),
        ));
    }

    /// ИМЕННОЙ звук (`_misc_PlaySound`, `misc.script:6658-6676`): вариантов
    /// нет, зато тот же звук не чаще раза в 0.3 с.
    fn play_named(
        &mut self,
        commands: &mut Commands,
        assets: &mut Assets<AudioSource>,
        settings: &SoundSettings,
        name: &str,
        now: f32,
    ) {
        if !self.pool.allow_named(name, now) {
            return;
        }
        let fam = self.family(assets, name);
        let Some(h) = fam.handles.first().cloned() else {
            return; // файла нет (`bldblg`, апгрейд без сэмпла) — тишина
        };
        let vol = fam.volume * settings.group(&fam.group);
        if vol <= 0.0 {
            return;
        }
        commands.spawn((
            AudioPlayer(h),
            PlaybackSettings::DESPAWN.with_volume(Volume::Linear(vol)),
        ));
    }
}

/// Загрузка интерфейсных звуков на старте процесса (нужны и в главном меню).
pub fn ui_setup(mut commands: Commands, game_dir: Res<GameDirRes>) {
    let mut bank = UiSoundBank::default();
    if let Some(dir) = game_dir.0.as_deref() {
        let interface = dir.join("data").join("sounds").join("interface");
        bank.entries =
            importer::snd::load_snd(&interface.join("interface.snd")).unwrap_or_default();
        bank.dir = Some(interface);
    }
    commands.insert_resource(bank);
}

/// Клик по любой кнопке интерфейса → `btnclick` (2D, мимо сетки,
/// `onmousehook.inc:15-27`).
pub fn ui_click(
    mut commands: Commands,
    time: Res<Time>,
    screen: Res<crate::settings::SettingsScreen>,
    settings: Res<SoundSettings>,
    mut assets: ResMut<Assets<AudioSource>>,
    mut bank: ResMut<UiSoundBank>,
    q: Query<&Interaction, (With<crate::ui::UiButton>, Changed<Interaction>)>,
) {
    let _s = crate::perfprobe::span("  звук: ui");
    // onmousehook.inc:9–15: захваченная линия перехватывает и события
    // обычных кнопок до ветки воспроизведения btnclick.
    if screen.drag.is_none() && q.iter().any(|i| *i == Interaction::Pressed) {
        let now = time.elapsed_secs();
        bank.play_indexed(&mut commands, &mut assets, &settings, "btnclick", now);
    }
}

/// Взводится ли заявка `gbool_gui_requestsoundonunitcontrol` на этой смене
/// выделения — ветка `LButtonUp` (`onmousedown.inc:364-442`), где мест ДВА и
/// условия у них РАЗНЫЕ:
///
/// * `:377 if (GameManagerIsSelectionMode)` -> `:389` — шла РАМКА; модификаторы
///   не спрашиваются вовсе, поэтому Shift-рамка звучит;
/// * `:440-441 if (not GetGUIShiftStateShift) and (not GetGUIShiftStateCtrl)
///   and (gint_editor_selectedunitid<=0)` — это КЛИК, и заявку даёт только
///   чистый. `:440` стоит на одном уровне с `:377`, то есть выполняется и
///   после рамки. Отсюда: рамка звучит всегда, клик — только без
///   модификаторов.
///
/// Двойного клика в самом предикате нет: он отсекается РАНЬШЕ, общим
/// `if (not bDouble)` над обеими ветками (`:375`), и гейт стоит там же, где у
/// оригинала — на месте взвода заявки ([`crate::input::select_system`]).
/// Второй клик пары молчит: заявку уже дал первый.
pub(crate) fn requests_selection_sound(by_rubber: bool, shift: bool, ctrl: bool) -> bool {
    by_rubber || (!shift && !ctrl)
}

/// Что звучит на новый набор выделенных зданий: типы для `bld<sid>` в
/// каталожном порядке индекса класса и флаг «есть недострой».
///
/// `showunitcontrol.inc:1010-1023` перебирает ВСЕ типы `gSelection[cid][j]` и
/// на каждый тип-здание, у которого есть хоть один достроенный
/// (`bbuiltexists`, `:384`), играет свой `bld` + последние 3 буквы sid
/// (`:1017-1021`) — два типа зданий дают два звука. Отдельно от них
/// `construct` (`:724-725`): он под `bunbuiltexists`, а тот набирается по
/// ВСЕМУ выделению (`:498`), поэтому «готовая казарма + фундамент» даёт И
/// `bld...`, И `construct`.
pub(crate) fn building_selection_cues(
    buildings: &[BuildingId],
    views: &[client::logic::BuildingView],
    side: u8,
) -> (Vec<u16>, bool) {
    let mut types: Vec<u16> = Vec::new();
    let mut unbuilt = false;
    for id in buildings {
        let Some(b) = views
            .get(id.index as usize)
            .filter(|b| b.alive && b.id == *id && b.owner == side)
        else {
            continue;
        };
        if b.built {
            if !types.contains(&b.class) {
                types.push(b.class);
            }
        } else {
            unbuilt = true;
        }
    }
    // Порядок — тот же ключ каталога, каким панель раскладывает список типов
    // (`:978-985` идёт по справочнику, а не по порядку кликов).
    types.sort_unstable();
    (types, unbuilt)
}

/// Звуки ВЫДЕЛЕНИЯ (`showunitcontrol.inc:1007-1028`): в наборе есть свой
/// крестьянин — `selectpeasant` (`:1024-1025`); есть свои здания — по
/// `bld<sid>` на КАЖДЫЙ тип с достроенным (`:1010-1023`) плюс `construct`,
/// если есть хоть один недострой (`:724-725`). Корабли — `selectship` (`:1026-1027`).
///
/// # Почему по фронту кнопки, а не по смене набора
///
/// Весь блок `:1007` стоит под заявкой `gbool_gui_requestsoundonunitcontrol`,
/// а взводится она РОВНО в одном событии — отпускании ЛКМ
/// (`onmousedown.inc:389` для рамки, `:440-441` для клика); гасится в конце
/// кадра (`doprogress.inc:215`) и сразу по отыгрыше (`showunitcontrol.inc:2025`).
/// Набора выделенного заявка не касается вовсе, отсюда три следствия, которых
/// «звук на смену состава» не давал:
///
/// * протяжка рамкой по ряду домов звучит ОДИН раз, на отпускании, а не на
///   каждый новый улов живого пересчёта;
/// * потеря выделенного здания (снесли, отобрали) молчит: набор сменился, а
///   кнопку никто не отпускал;
/// * повторный клик по уже выделенному звучит снова — панель перестраивается
///   принудительно (`_gui_ForceShowUnitControl(True)`, `onmousedown.inc:443`,
///   тело `lib/gui.script:3344-3358`), и заявка отыгрывается по текущему
///   набору.
///
/// Выборки с клавиатуры молчат все, кроме двух (`onshortcut.inc:532, 540` —
/// `idlepeasants` и `allpeasants`), а этих двух действий у клиента пока нет.
#[allow(clippy::too_many_arguments)] // системе нужны ввод, мир, банк и три ресурса Bevy
pub fn selection(
    mut commands: Commands,
    time: Res<Time>,
    game: Res<Game>,
    sel: Res<SelRes>,
    settings: Res<SoundSettings>,
    mut assets: ResMut<Assets<AudioSource>>,
    mut bank: ResMut<UiSoundBank>,
) {
    let _s = crate::perfprobe::span("  звук: выделение");
    // Заявку взводит [`crate::input::select_system`] (эта система стоит после
    // неё, `main.rs`), там же и гейт модификаторов — [`requests_selection_sound`].
    if !sel.sound_request {
        return;
    }
    let Some(side) = game.play_side() else {
        return;
    };
    let now = time.elapsed_secs();
    let (types, unbuilt) = building_selection_cues(&sel.buildings, &game.buildings, side);
    for class in types {
        if let Some(sid) = game.building_sids.get(class as usize) {
            // `bld*` — ИМЕННОЙ звук: один файл, антидребезг 0.3 с.
            let name = logic::building_sound_name(sid);
            bank.play_named(&mut commands, &mut assets, &settings, &name, now);
        }
    }
    if unbuilt {
        bank.play_indexed(&mut commands, &mut assets, &settings, "construct", now);
    }
    // `bpeasantexists` набирается по ВСЕМУ выделению (`showunitcontrol.inc:1024`).
    let any_peasant = sel.current.iter().any(|id| {
        game.units
            .get(id.index as usize)
            .filter(|u| u.alive && !u.hidden && u.id == *id && u.owner == side)
            .and_then(|u| game.class_snd.get(u.class as usize))
            .is_some_and(|s| s.step.is_peasant())
    });
    if sel.current.iter().any(|id| {
        game.units.get(id.index as usize).is_some_and(|u| {
            u.id == *id && u.alive && !u.hidden && u.owner == side && u.naval.is_water()
        })
    }) {
        bank.play_indexed(&mut commands, &mut assets, &settings, "selectship", now);
    }
    if any_peasant {
        bank.play_indexed(&mut commands, &mut assets, &settings, "selectpeasant", now);
    }
}

/// Звук ЗАВЕРШЕНИЯ ПОСТРОЙКИ (`building.inc/ontagstates.inc:146-152`):
/// `bld<sid>` у СВОЕГО здания в момент достройки, кроме стен (`not bwall`).
pub fn building_done(
    mut commands: Commands,
    time: Res<Time>,
    game: Res<Game>,
    settings: Res<SoundSettings>,
    mut assets: ResMut<Assets<AudioSource>>,
    mut bank: ResMut<UiSoundBank>,
) {
    let _s = crate::perfprobe::span("  звук: стройка");
    let Some(side) = game.play_side() else {
        return;
    };
    let now = time.elapsed_secs();
    for b in &game.buildings {
        if !b.alive || b.owner != side {
            continue;
        }
        if b.built {
            // Замечали недостроем и вот достроилось — озвучиваем (стены молчат).
            if bank.unbuilt_seen.remove(&b.id) && !b.is_wall {
                if let Some(sid) = game.building_sids.get(b.class as usize) {
                    let name = logic::building_sound_name(sid);
                    bank.play_named(&mut commands, &mut assets, &settings, &name, now);
                }
            }
        } else {
            bank.unbuilt_seen.insert(b.id);
        }
    }
}

/// Слив очереди интерфейсных звуков команд (`construct`/`cancel`/`btnclick`/
/// `alarm`) — все они индексные, антидребезга по времени у них нет.
pub fn ui_queue(
    mut commands: Commands,
    time: Res<Time>,
    settings: Res<SoundSettings>,
    mut queue: ResMut<UiSoundQueue>,
    mut assets: ResMut<Assets<AudioSource>>,
    mut bank: ResMut<UiSoundBank>,
) {
    let _s = crate::perfprobe::span("  звук: ui");
    if queue.pending.is_empty() {
        return;
    }
    let now = time.elapsed_secs();
    let names: Vec<&'static str> = queue.pending.drain(..).collect();
    for name in names {
        bank.play_indexed(&mut commands, &mut assets, &settings, name, now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_family() -> Family {
        Family {
            handles: vec![Handle::default()],
            durations: vec![0.1],
            volume: 1.0,
            ..default()
        }
    }

    #[test]
    fn tower_shots_and_deaths_are_audible_in_every_map_quadrant() {
        let mut app = App::new();
        let mut game = Game::new();
        game.map_w = 384.;
        game.map_h = 256.;
        app.insert_resource(game)
            .init_resource::<CamRig>()
            .insert_resource(SoundBank {
                families: CUES.iter().map(|_| test_family()).collect(),
                ..default()
            })
            .init_resource::<Time>()
            .init_resource::<SoundSettings>()
            .add_systems(Update, play);
        for (x, y) in [(4., 4.), (380., 4.), (4., 252.), (380., 252.)] {
            let w = app.world_mut();
            w.resource_mut::<CamRig>().focus = Vec2::new(x, y);
            w.resource_mut::<Time>()
                .advance_by(std::time::Duration::from_secs_f32(TICK + 0.01));
            w.resource_mut::<Game>().cues = [Cue::Cannon, Cue::DeathInf, Cue::DeathCav]
                .map(|cue| logic::WorldCue { cue, x, y })
                .to_vec();
            app.update();
            let w = app.world_mut();
            let voices: Vec<_> = w
                .query_filtered::<Entity, With<SfxVoice>>()
                .iter(w)
                .collect();
            assert_eq!(voices.len(), 3, "x={x}, y={y}");
            for entity in voices {
                w.despawn(entity);
            }
        }
    }

    #[test]
    fn fog_audio_world_sounds_keep_local_audibility() {
        use crate::fow::FowRes;
        use client::logic::fow::{Fow, Source};
        use std::time::Duration;

        for side in [0, 1] {
            let mut app = App::new();
            let mut game = Game::new();
            game.side = Some(side);
            game.map_w = 256.;
            game.map_h = 256.;
            let mut fow = FowRes::default();
            fow.fow = Fow::new(256., 256.);
            let mut rig = CamRig::default();
            rig.focus = Vec2::new(8., 8.);
            app.insert_resource(game)
                .insert_resource(fow)
                .insert_resource(rig)
                .insert_resource(SoundBank {
                    families: CUES.iter().map(|_| test_family()).collect(),
                    ..default()
                })
                .init_resource::<Time>()
                .init_resource::<SoundSettings>()
                .add_systems(Update, play);
            for x in [8., 100., 8.] {
                let w = app.world_mut();
                w.resource_mut::<FowRes>()
                    .fow
                    .recompute([Source { x, y: 8., dov: 4 }]);
                w.resource_mut::<Time>()
                    .advance_by(Duration::from_secs_f32(TICK + 0.01));
                w.resource_mut::<Game>().cues = [Cue::Musket, Cue::WorkWood, Cue::WorkConstruct]
                    .map(|cue| logic::WorldCue { cue, x: 8., y: 8. })
                    .to_vec();
                app.update();
                let w = app.world_mut();
                let voices: Vec<Entity> = w
                    .query_filtered::<Entity, With<SfxVoice>>()
                    .iter(w)
                    .collect();
                assert_eq!(voices.len(), 3);
                for entity in voices {
                    w.despawn(entity);
                }
            }
        }
    }

    #[test]
    fn fog_audio_footsteps_follow_frustum() {
        use crate::fow::FowRes;
        use bevy::camera::{CameraProjection, ComputedCameraValues, RenderTargetInfo};
        use client::logic::fow::{Fow, Source};
        use std::time::Duration;

        for side in [0, 1] {
            let mut sim = sim::World::new(1, sim::Map::open(256, 256), sim::scenario::m1_classes());
            sim.spawn(1 - side, 0, sim::Map::tile_center(32, 32));
            let mut game = Game::new();
            game.side = Some(side);
            game.units = logic::view_units(&sim);
            game.units[0].walking = true;
            game.class_snd = logic::class_sound_table(&sim);
            let mut fow = FowRes::default();
            fow.fow = Fow::new(256., 256.);
            let mut app = App::new();
            app.insert_resource(game)
                .insert_resource(fow)
                .insert_resource(SoundBank {
                    steps: StepType::ALL.iter().map(|_| test_family()).collect(),
                    ..default()
                })
                .init_resource::<Time>()
                .init_resource::<SoundSettings>()
                .add_systems(Update, footsteps);
            let w = app.world_mut();
            w.spawn(Window {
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
            let tf =
                Transform::from_xyz(32., 40., 32.).looking_at(Vec3::new(32., 0., 32.), Vec3::NEG_Z);
            let camera_tf = GlobalTransform::from(tf);
            let window = w.query::<&Window>().single(w).unwrap();
            let (center, radius) = camera::ground_frustum(&camera, &camera_tf, window).unwrap();
            w.spawn((Camera3d::default(), camera, camera_tf));
            for (sample, (x, walking)) in [
                (100., false),
                (100., true),
                (32., true),
                (100., true),
                (32., true),
            ]
            .into_iter()
            .enumerate()
            {
                let w = app.world_mut();
                w.resource_mut::<FowRes>()
                    .fow
                    .recompute([Source { x, y: 32., dov: 4 }]);
                w.resource_mut::<Game>().units[0].walking = walking;
                w.resource_mut::<SoundBank>().step_tick = STEP_EVERY - 1;
                w.resource_mut::<Time>()
                    .advance_by(Duration::from_secs_f32(STEP_TICK + 0.01));
                app.update();
                let w = app.world_mut();
                let voices: Vec<Entity> = w
                    .query_filtered::<Entity, With<SfxVoice>>()
                    .iter(w)
                    .collect();
                if sample >= 2 {
                    assert_eq!(voices.len(), 1);
                }
                let unit = &w.resource::<Game>().units[0];
                let vis = w.resource::<FowRes>().fow.at(unit.x, unit.y);
                let volume = voices.first().map_or(0., |entity| {
                    w.get::<PlaybackSettings>(*entity)
                        .unwrap()
                        .volume
                        .to_linear()
                });
                println!(
                    "steps side={side} visibility={vis:?} walking={walking} volume={volume:.6}"
                );
                for entity in voices {
                    w.despawn(entity);
                }
            }

            // Own source: exercise the distance attenuation without making
            // the policy for enemy activity in fog part of the new checks.
            let w = app.world_mut();
            w.resource_mut::<FowRes>().fow.set_enabled(false);
            let step = w.resource::<Game>().class_snd[0].step;
            let full = step.base_vol() * w.resource::<SoundSettings>().world();
            for (fraction, walking, alive, inside, expected) in [
                (0., true, true, false, Some(full)),
                (0.5, true, true, false, Some(full * 0.5)),
                (0.9, true, true, false, Some(full * 0.1)),
                (1.0, true, true, false, None),
                (1.01, true, true, false, None),
                (0., false, true, false, None),
                (0., true, false, false, None),
                (0., true, true, true, None),
                (0., true, true, false, Some(full)),
            ] {
                let w = app.world_mut();
                let unit = &mut w.resource_mut::<Game>().units[0];
                unit.owner = side;
                unit.x = center.x + radius * fraction;
                unit.y = center.y;
                unit.walking = walking;
                unit.alive = alive;
                unit.hidden = inside;
                w.resource_mut::<SoundBank>().step_tick = STEP_EVERY - 1;
                w.resource_mut::<Time>()
                    .advance_by(Duration::from_secs_f32(STEP_TICK + 0.01));
                app.update();
                let w = app.world_mut();
                let voices: Vec<_> = w
                    .query_filtered::<(Entity, &PlaybackSettings), With<SfxVoice>>()
                    .iter(w)
                    .map(|(e, p)| (e, p.volume.to_linear()))
                    .collect();
                if let Some(expected) = expected {
                    assert_eq!(voices.len(), 1);
                    assert!((voices[0].1 - expected).abs() < 1e-5);
                } else {
                    assert!(voices.is_empty());
                }
                for (entity, _) in voices {
                    w.despawn(entity);
                }
            }
        }
    }

    #[test]
    fn fog_audio_construction_completion_is_personal() {
        use std::time::Duration;
        for side in [0, 1] {
            let mut app = App::new();
            let mut game = Game::new();
            game.side = Some(side);
            game.building_sids = vec!["testfoo".into()];
            game.buildings = vec![bview(0, 0, false), bview(1, 0, false)];
            game.buildings[1].owner = 1;
            let mut bank = UiSoundBank::default();
            bank.cache.insert("bldfoo".into(), test_family());
            app.insert_resource(game)
                .insert_resource(bank)
                .init_resource::<Time>()
                .init_resource::<Assets<AudioSource>>()
                .init_resource::<SoundSettings>()
                .add_systems(Update, building_done);
            app.update();
            for owner in [1 - side, side] {
                let w = app.world_mut();
                w.resource_mut::<Time>().advance_by(Duration::from_secs(1));
                w.resource_mut::<Game>().buildings[owner as usize].built = true;
                app.update();
                let w = app.world_mut();
                assert_eq!(
                    w.query::<&AudioPlayer>().iter(w).count(),
                    usize::from(owner == side)
                );
            }
        }
    }

    #[test]
    fn slider_capture_mutes_ui_button() {
        use crate::settings::{SettingsScreen, Slider};
        let mut app = App::new();
        app.init_resource::<SettingsScreen>()
            .init_resource::<Time>()
            .init_resource::<SoundSettings>()
            .init_resource::<Assets<AudioSource>>()
            .init_resource::<UiSoundBank>()
            .add_systems(Update, ui_click);
        // Обращение к звуку наполняет кэш даже при отсутствии файла.
        for drag in [Some(Slider::Master), None] {
            app.world_mut().resource_mut::<SettingsScreen>().drag = drag;
            app.world_mut()
                .spawn((crate::ui::UiButton, Interaction::Pressed));
            app.update();
            assert_eq!(
                app.world()
                    .resource::<UiSoundBank>()
                    .cache
                    .contains_key("btnclick"),
                drag.is_none()
            );
        }
    }

    fn bview(index: u32, class: u16, built: bool) -> client::logic::BuildingView {
        client::logic::BuildingView {
            inside: Vec::new(),
            absorb_free: false,
            id: BuildingId {
                index,
                generation: 0,
            },
            alive: true,
            owner: 0,
            class,
            x: 0.0,
            y: 0.0,
            min_x: 0.0,
            min_y: 0.0,
            max_x: 1.0,
            max_y: 1.0,
            hp: 100,
            maxhp: 100,
            built,
            progress: 1.0,
            variation: 0,
            rally: (0.0, 0.0),
            rally_set: false,
            can_rally: false,
            is_wall: false,
            gate_pick_box: None,
            pick_box: None,
        }
    }

    fn bid(index: u32) -> BuildingId {
        BuildingId {
            index,
            generation: 0,
        }
    }

    /// Хор `showunitcontrol.inc:1010-1023`: звук на КАЖДЫЙ тип-здание, у
    /// которого есть достроенный. Два типа — два `bld*`, и порядок каталожный
    /// (по индексу класса, `:978-985`), а не по порядку кликов.
    #[test]
    fn two_building_types_sound_twice_in_catalogue_order() {
        let views = [bview(0, 3, true), bview(1, 1, true), bview(2, 3, true)];
        let (types, unbuilt) = building_selection_cues(&[bid(0), bid(1), bid(2)], &views, 0);
        assert_eq!(types, vec![1, 3], "по звуку на тип, порядок по каталогу");
        assert!(!unbuilt, "недостроев в наборе нет");
        // Перевёрнутый набор звучит так же — порядок кликов ни при чём.
        let (back, _) = building_selection_cues(&[bid(2), bid(1), bid(0)], &views, 0);
        assert_eq!(back, types);
        // Один тип — ровно один звук, сколько бы зданий ни выделили.
        let (one, _) = building_selection_cues(&[bid(0), bid(2)], &views, 0);
        assert_eq!(one, vec![3]);
    }

    /// `construct` живёт отдельно от `bld*` (`:724-725` под `bunbuiltexists`,
    /// который набирается по ВСЕМУ выделению, `:498`): «готовая казарма +
    /// фундамент» даёт И то, И другое, а одни недострои — только `construct`.
    #[test]
    fn an_unbuilt_one_adds_construct_next_to_the_named_sound() {
        let views = [bview(0, 3, true), bview(1, 3, false)];
        let (types, unbuilt) = building_selection_cues(&[bid(0), bid(1)], &views, 0);
        assert_eq!(types, vec![3], "достроенная казарма даёт свой bld*");
        assert!(unbuilt, "и вдобавок construct за фундамент");
        let (only_site, unbuilt) = building_selection_cues(&[bid(1)], &views, 0);
        assert!(only_site.is_empty(), "у недостроя bld* нет (bbuiltexists)");
        assert!(unbuilt);
    }

    #[test]
    fn captured_buildings_do_not_play_selection_cues() {
        let mut views = [bview(0, 3, true), bview(1, 4, false)];
        for view in &mut views {
            view.owner = 1;
        }
        assert_eq!(
            building_selection_cues(&[bid(0), bid(1)], &views, 0),
            (vec![], false)
        );
    }

    /// Гейт заявки — два разных места ветки `LButtonUp`: рамка звучит всегда
    /// (`onmousedown.inc:377, 389` модификаторов не спрашивает), клик — только
    /// чистый (`:440-441`). Значит Ctrl+ЛКМ по казарме и Shift+ЛКМ по зданию
    /// молчат, а Shift-рамка — звучит.
    #[test]
    fn modifiers_mute_the_click_but_never_the_rubber_band() {
        assert!(requests_selection_sound(false, false, false), "чистый клик");
        assert!(
            !requests_selection_sound(false, true, false),
            "Shift+ЛКМ молчит"
        );
        assert!(
            !requests_selection_sound(false, false, true),
            "Ctrl+ЛКМ молчит"
        );
        assert!(!requests_selection_sound(false, true, true));
        assert!(
            requests_selection_sound(true, false, false),
            "обычная рамка"
        );
        assert!(
            requests_selection_sound(true, true, false),
            "Shift-рамка звучит"
        );
        assert!(requests_selection_sound(true, false, true));
    }

    /// Звук выделения идёт от ЗАЯВКИ, а не от смены набора: система читает
    /// `SelRes::sound_request` (его ставит отпускание ЛКМ,
    /// `onmousedown.inc:389, 440-441`) и не сравнивает выделение с прошлым
    /// кадром — иначе снос выделенного здания звучал бы, а протяжка звучала бы
    /// на каждый улов живого пересчёта. И порядок: заявка живёт один кадр
    /// (`doprogress.inc:215`), поэтому в `main.rs` система стоит ПОСЛЕ ввода.
    #[test]
    fn selection_sound_is_driven_by_the_request_not_by_the_set() {
        let src = include_str!("sound.rs").replace("\r\n", "\n");
        let body = src
            .split("pub fn selection(")
            .nth(1)
            .expect("система звука выделения")
            .split("\n}\n")
            .next()
            .expect("система закрыта");
        assert!(
            body.contains("if !sel.sound_request {"),
            "первым делом — гейт заявки"
        );
        for gone in ["prev_buildings", "prev_units", "grew"] {
            assert!(
                !body.contains(gone),
                "сравнения с прошлым набором в системе больше нет: {gone}"
            );
        }
        let main = include_str!("main.rs").replace("\r\n", "\n");
        assert!(
            main.contains("sound::selection.after(input::select_system)"),
            "звук выделения читает заявку тем же кадром, после ввода"
        );
    }

    #[test]
    fn key_roundtrip_covers_all_cues() {
        for (i, cue) in CUES.iter().enumerate() {
            assert_eq!(cue.key() as usize, i, "ключ = позиция в CUES");
            assert_eq!(cue_of(i as u8), Some(*cue));
        }
    }

    /// Каждый вид звука обязан находить своё семейство в каталоге — иначе он
    /// молча не загрузится и «пропадёт» уже в рантайме.
    #[test]
    fn every_cue_has_files_in_catalogue() {
        for cue in CUES {
            let lib = soundcat::library(cue.lib())
                .unwrap_or_else(|| panic!("{cue:?}: нет записи каталога {}", cue.lib()));
            assert!(!lib.files.names().is_empty(), "{cue:?}: пустое семейство");
            assert!(lib.live, "{cue:?}: заявок на этот звук в игре нет");
        }
        // Семейства шагов — из того же каталога.
        for st in StepType::ALL {
            assert!(
                soundcat::library(st.prefix()).is_some(),
                "{st:?}: нет записи каталога"
            );
        }
    }

    /// Громкости профиля (`profile.script:11-16`, `music.md` §3.7): мировые
    /// звуки идут через `svgSFX`, интерфейс — через `svgInterface`, реплики
    /// крестьянина — тоже через эффекты (у них `VolumeGroup = svgSFX`).
    #[test]
    fn settings_multiply_group_by_master() {
        let s = SoundSettings::default();
        assert!((s.world() - 0.5625).abs() < 1e-6, "0.75×0.75");
        assert!((s.music() - 0.5625).abs() < 1e-6);
        assert!((s.group("svgInterface") - 0.375).abs() < 1e-6, "0.75×0.5");
        assert!((s.group("svgSFX") - 0.5625).abs() < 1e-6);
        assert!((s.group("svgAmbient") - 0.5625).abs() < 1e-6);
        // «Сброс настроек» отличается только интерфейсом: 0.33.
        let r = SoundSettings::after_reset();
        assert!((r.group("svgInterface") - 0.2475).abs() < 1e-6, "0.75×0.33");
        // mute гасит всё разом, включая музыку.
        let m = SoundSettings {
            mute: true,
            ..SoundSettings::default()
        };
        assert_eq!(m.world(), 0.0);
        assert_eq!(m.music(), 0.0);
        assert!(!m.world_enabled());
    }

    /// `gSoundManager.bprocess` (`doinitialize.inc:255`): мировой звук выключен
    /// при mute, нулевом мастере ИЛИ нулевых эффектах; музыки это не касается.
    #[test]
    fn world_processing_gate() {
        let ok = SoundSettings::default();
        assert!(ok.world_enabled());
        let no_fx = SoundSettings { fx: 0.0, ..ok };
        assert!(!no_fx.world_enabled());
        assert!(no_fx.music() > 0.0, "музыка играет при sndfx = 0");
        let no_master = SoundSettings { master: 0.0, ..ok };
        assert!(!no_master.world_enabled());
    }
}
#[cfg(test)]
mod udp_ambient_tests;
