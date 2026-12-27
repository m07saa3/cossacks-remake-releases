//! Туман войны, Bevy-слой: пелена над землёй и «чьими глазами смотрим».
//!
//! Чистая часть (радиусы обзора, решётка, правило включения) —
//! [`client::logic::fow`]; разбор — `docs/design/client-fow.md`, спека —
//! `docs/spec/perception.md` §8. Решение владельца 2026-08-07: туман целиком
//! клиентский, ядро видимость не ведёт (`coverage/improvements.ron`,
//! `fog-of-war-client-side`).
//!
//! Пелена — одно полотно над землёй с текстурой маски видимости: канал
//! альфы = «насколько черно». Маска мельче решётки в
//! [`client::logic::fow::FOG_SUBDIV`] раз и сглажена по обеим осям времени и
//! пространства, как у движка:
//!
//! * **пространство** — `SetFOWSmooth(pcfsmooth, pcffactor, …)`: PCF-окно,
//!   тот же приём, что у теней игры (`data/shaders/obj/hf.pvl.smx9.frag`),
//!   см. [`client::logic::fow::FOG_PCF_RADIUS`];
//! * **время** — `SetFOWLerpFactor`: альфа не прыгает на пересчёте, а
//!   перетекает к цели, см. [`client::logic::fow::FOG_LERP_SECS`].
//!
//! Обе процедуры есть в таблице импортов `cossacks.exe`, но ни один скрипт и
//! ни один конфиг игры их не зовёт (спека §8.1), поэтому у нас ядро
//! скопировано, а числа сняты с кадра оригинала.
//!
//! Состояний ровно **два** — видно и чёрное (решение владельца 2026-08-14,
//! `docs/spec/fog-of-war.md` §5; разбор — [`client::logic::fow::Vis`]). Слоя
//! «память разведанного» нет: ни половинной альфы у пелены, ни тона у
//! запомненной постройки, ни памяти на миникарте.
//!
//! Живое (чужие юниты, трупы, снаряды) в невидимой зоне не рисуется — этим
//! занимаются `scene.rs`, `projectiles.rs` и `buildings.rs`, читая [`FowRes`].

use crate::game::Game;
use crate::GameEnt;
use bevy::asset::RenderAssetUsages;
use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::light::{NotShadowCaster, NotShadowReceiver};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use client::logic::fow::{self, FogMask, Fow, Source, Vis, VisionTable, RECOMPUTE_SECS};

/// Затемнение НЕразведанного. ЗАМЕР кадра оригинала
/// (`asset-cache/fowref/fog-03-zoomout.png`, колонка x=900): неразведанная
/// земля — ровно `0,0,0`. Ширина ската — не отсюда: её задают
/// [`client::logic::fow::FOG_PCF_RADIUS`] и билинейная фильтрация.
pub const UNKNOWN_ALPHA: f32 = 1.0;
/// Высота пелены над землёй: выше подсветки клеток стройки (0.03) и колец
/// выделения (0.02) из `scene.rs`, ниже голов юнитов.
const Y_FOG: f32 = 0.06;

mod surface;
pub(crate) use surface::relief_mesh;

/// Состояние тумана наблюдателя на этом клиенте.
#[derive(Resource, Default)]
pub struct FowRes {
    pub fow: Fow,
    /// Маска пелены: цель после PCF и то, что доехало до экрана.
    pub mask: FogMask,
    /// Слоты, чьими глазами смотрим: свой плюс команда (`AddFOWPlayers`).
    eyes: Vec<u8>,
    /// Обзор класса юнита и здания по индексу класса (кэш `VisionTable`).
    unit_dov: Vec<i32>,
    bld_dov: Vec<i32>,
    vision: VisionTable,
    specs_read: bool,
    /// Секунд с последнего пересчёта.
    since: f32,
    /// Размер решётки, под который построены текстура и плоскость.
    dims: (i32, i32),
    image: Option<Handle<Image>>,
    plane: Option<Entity>,
    surface: Option<AssetId<Mesh>>,
    /// `gbool_editor_fogofwar` — переключатель Ctrl+F
    /// (`onshortcut.inc:1186-1197`): в матче туман включён, в редакторе
    /// выключен (расставлять юнитов в темноте невозможно), и Ctrl+F меняет
    /// это в обе стороны — как у оригинала, где горячая клавиша доступна
    /// редактору, спектатору и читеру. `None` — ещё не решали.
    pub switch: Option<bool>,
}

/// Пускает ли `Ctrl+F` к переключателю тумана (`onshortcut.inc:1187`):
///
/// ```text
/// if (gbool_gui_bspectator) or (gProfile.bCheatNoFogOfWar)
///    or (gInterface.gamemode = gc_gamemode_editor) then
/// ```
///
/// У нас из трёх сущностей есть только редактор (решение владельца 04.09,
/// вариант A): в обычной партии клавиша не делает НИЧЕГО
/// (`docs/spec/fog-of-war.md:523`).
pub fn fog_toggle_allowed(editor: bool) -> bool {
    editor
}

impl FowRes {
    /// Тот же набор источников для LOS и маски. Визуальный шаг вперёд
    /// не открывает соседние клетки до прихода снимка.
    pub(crate) fn recompute(&mut self, game: &Game) {
        let units = game
            .units
            .iter()
            .filter(|u| u.alive && !u.hidden && self.eyes.contains(&u.owner))
            .map(|u| {
                let (x, y) = game.interp.unpredicted(u, game.alpha);
                Source {
                    x,
                    y,
                    dov: self.unit_dov.get(u.class as usize).copied().unwrap_or(0),
                }
            });
        let blds = game
            .buildings
            .iter()
            .filter(|b| b.alive && b.built && self.eyes.contains(&b.owner))
            .map(|b| Source {
                x: b.x,
                y: b.y,
                dov: self.bld_dov.get(b.class as usize).copied().unwrap_or(0),
            });
        let sources: Vec<Source> = units.chain(blds).collect();
        self.fow.recompute(sources.iter().copied());
        self.mask.rebuild(&sources);
    }

    #[cfg(test)]
    pub(crate) fn for_input_test(side: u8, width: f32, height: f32) -> Self {
        Self {
            fow: Fow::new(width, height),
            eyes: vec![side],
            ..default()
        }
    }

    /// Объект нашей команды: виден всегда, чей бы туман ни лежал сверху.
    pub fn ours(&self, owner: u8) -> bool {
        self.eyes.contains(&owner)
    }

    /// Состояние точки глазами наблюдателя (`Visible`, если туман выключен).
    pub fn at(&self, x: f32, y: f32) -> Vis {
        self.fow.at(x, y)
    }

    /// Показывать ли ЖИВОЙ объект владельца `owner` в точке: свои — всегда,
    /// чужие — только под обзором (`GetFOWLOSData > 0`).
    pub fn shows(&self, owner: u8, x: f32, y: f32) -> bool {
        self.ours(owner) || self.fow.is_visible(x, y)
    }

    /// Показывать ли объект БЕЗ владельца (труп, снаряд, значок залежи).
    pub fn shows_world(&self, x: f32, y: f32) -> bool {
        self.fow.is_visible(x, y)
    }

    /// Точка глубоко в темноте — объект окружения там уже чёрен целиком и его
    /// можно снять со сцены ([`client::logic::fow::Fow::deep_dark`]).
    /// `margin` — досягаемость объекта: его собственный вылет плюс тень.
    pub fn deep_dark(&self, x: f32, y: f32, margin: f32) -> bool {
        self.fow.deep_dark(x, y, margin)
    }
}

/// Таблица обзора из тех же `extracted/*.ron`, которыми хост поднимает классы
/// (их кладёт `editor::ensure_specs` или экстрактор). Файлов нет — у всех
/// обзор 20 тайлов, то есть значение по умолчанию оригинала.
fn read_specs(res: &mut FowRes) {
    res.specs_read = true;
    match sim::classgen::SpecDb::load(std::path::Path::new("extracted/units.ron")) {
        Ok(db) => res.vision.add_units(&db),
        Err(e) => warn!("туман: units.ron не прочитан ({e:#}) — обзор 20 тайлов у всех"),
    }
    match sim::classgen::BuildingDb::load(std::path::Path::new("extracted/buildings.ron")) {
        Ok(db) => res.vision.add_buildings(&db),
        Err(e) => warn!("туман: buildings.ron не прочитан ({e:#}) — обзор зданий 20 тайлов"),
    }
    info!("туман: обзор известен у {} классов", res.vision.len());
}

/// Пересчёт решётки и обновление пелены. Идёт ПОСЛЕ `game::pump` (свежий
/// снимок мира) и ДО рендер-систем, которые прячут по нему объекты.
#[allow(clippy::too_many_arguments)] // системе нужны ввод, мир и три хранилища
pub fn update(
    mut commands: Commands,
    time: Res<Time>,
    fired: Res<crate::input::FiredShortcuts>,
    hover: Res<crate::resbar::UiHover>,
    game: Res<Game>,
    scene: Res<crate::scene::SceneRes>,
    relief: Res<crate::scene::ReliefRes>,
    editor: Option<Res<crate::editor::EditorRes>>,
    mut res: ResMut<FowRes>,
    mut veil: ResMut<crate::render::FogVeilRes>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut vis: Query<&mut Visibility>,
) {
    // `gbool_editor_fogofwar`: в матче туман есть, в редакторе-песочнице
    // нет; Ctrl+F переключает (`onshortcut.inc:1186-1197`). Клавиша — зашитый
    // шорткат `registershortcuts.inc:177` с фильтром `'Shift+Ctrl+Alt'`, и
    // разбирает её машинка сличения (`hotkeys::BUILTINS`): `Ctrl+Shift+F` и
    // `Ctrl+Alt+F` туман НЕ трогают, как у оригинала. Модальный экран
    // (меню матча, настройки) шорткат съедает — как `onshortcut.inc:157-191`
    // и `gbool_gui_ignoreonshortcut` (`eventsettings.inc:14`).
    let switch = *res.switch.get_or_insert(editor.is_none());
    // Условие самого действия — `onshortcut.inc:1187`: редактор, спектатор
    // или чит профиля; у нас только редактор ([`fog_toggle_allowed`]).
    let toggled = fired
        .iter()
        .any(|a| a == client::logic::hotkeys::Action::FogOfWar)
        && fog_toggle_allowed(editor.is_some());
    if toggled && !hover.modal {
        res.switch = Some(!switch);
        info!(
            "туман: {}",
            if switch {
                "выключен"
            } else {
                "включён"
            }
        );
    }
    let switch = res.switch.unwrap_or(true);
    if !res.specs_read {
        read_specs(&mut res);
    }
    if game.map_w <= 0.0 || game.map_h <= 0.0 {
        return;
    }

    // Мир приехал (или сменился) — новая решётка, текстура и плоскость.
    let want = fow::grid_size(game.map_w, game.map_h);
    let side = game.play_side();
    let eyes = side
        .map(|s| fow::eyes_of(&game.teams, s))
        .unwrap_or_default();
    // При смене игрока прежние видимые клетки и интерполяция маски
    // не должны открывать чужой обзор даже на первом кадре.
    let surface = scene.fog_surface.as_ref();
    let surface_id = surface.map(Handle::id);
    let spawn = res.dims != want || res.eyes != eyes || relief.is_changed();
    if spawn {
        res.dims = want;
        res.fow = Fow::new(game.map_w, game.map_h);
        res.mask = FogMask::new(want.0, want.1);
        res.since = RECOMPUTE_SECS; // пересчитать в этом же кадре
        let (mw, mh) = res.mask.size();
        let image = images.add(fog_image(mw, mh));
        if let Some(e) = res.plane.take() {
            commands.entity(e).despawn();
        }
        let (ex, ey) = res.fow.extent_tiles();
        let material = materials.add(StandardMaterial {
            base_color: Color::BLACK,
            base_color_texture: Some(image.clone()),
            alpha_mode: AlphaMode::Blend,
            unlit: true,
            // Полотно пелены рисуется ПОСЛЕДНИМ среди прозрачных.
            //
            // У оригинала туман — поверхность на своей высоте
            // (`SetFOWElevation`), и всё, что лежит НИЖЕ неё, ею перекрыто:
            // наземные пятна зданий, кисти под юнитами, диски, трупы. У нас
            // они лежат на 0.004…0.05 при `Y_FOG` = 0.06, но прозрачную фазу
            // Bevy сортирует по расстоянию до ЦЕНТРА меша, а центр нашего
            // полотна — середина карты: кисть у камеры оказывалась «позже»
            // пелены и ложилась поверх черноты. Замер до правки
            // (`client.fogenemy.on.png`, камера прыжком по миникарте на
            // чужой отряд в тумане): 36 176 пикселей красных колец сквозь
            // сплошную черноту.
            //
            // `depth_bias` прибавляется к ключу сортировки
            // (`bevy_core_pipeline::core_3d::TransparentSortingInfo3d`), а
            // БОЛЬШЕЕ значение рисуется ПОЗЖЕ — тем же рычагом кисти
            // расставлены по ролям (`brushes::DEPTH_BIAS_STEP`, шаг 1.0).
            // Тысяча заведомо больше любого их слоя. Глубину это не двигает:
            // непрозрачная геометрия перед пеленой (корпус здания)
            // по-прежнему её закрывает, а сама она в буфер глубины не пишет.
            depth_bias: 1000.0,
            ..default()
        });
        res.plane = Some(
            commands
                .spawn((
                    GameEnt,
                    NotShadowCaster,
                    NotShadowReceiver,
                    Mesh3d(
                        surface
                            .cloned()
                            .unwrap_or_else(|| meshes.add(Plane3d::default().mesh().size(ex, ey))),
                    ),
                    MeshMaterial3d(material),
                    Transform::from_xyz(ex / 2.0, Y_FOG, ey / 2.0),
                ))
                .id(),
        );
        // Та же маска — объектам окружения: у оригинала пелена перекрывает
        // объекты, а не только землю (`docs/spec/fog-of-war.md` §6.2), и
        // дерево у границы гаснет ею, а не пропадает целиком.
        veil.mask = Some(image.clone());
        veil.extent = Vec2::new(ex, ey);
        res.image = Some(image);
    } else if res.surface != surface_id {
        // Асинхронная заливка рельефа: заменить только геометрию в кадре,
        // когда появился грунт. Состояние PCF и перехода альфы не сбрасывать.
        if let (Some(e), Some(mesh)) = (res.plane, surface) {
            commands.entity(e).insert(Mesh3d(mesh.clone()));
        }
    }
    res.surface = surface_id;

    // Обзор классов кэшируется по индексу: справочник классов за матч не
    // меняется, а искать sid в HashMap на каждого юнита каждый пересчёт
    // дороже самого штампа.
    if res.unit_dov.len() != game.class_sids.len() {
        res.unit_dov = game
            .class_sids
            .iter()
            .map(|sid| res.vision.unit_dov(sid))
            .collect();
    }
    if res.bld_dov.len() != game.building_sids.len() {
        res.bld_dov = game
            .building_sids
            .iter()
            .map(|sid| res.vision.building_dov(sid))
            .collect();
    }

    // «Чьими глазами» и «включён ли» — `_player_UpdateFOW` целиком.
    res.eyes = eyes;
    // Монгольфьер (`gPlayer[i].bballoon`, апгрейд типа
    // `gc_upg_type_balloon = 21`): исследован — тумана нет вовсе
    // (`_player_UpdateFOW`, player.script:456-457). Флаги приезжают из мира
    // ([`Game::balloon`]), опция карты «с шаром» отдельного входа не требует:
    // `balloon::WITH` выдаёт апгрейд каждому на старте (`sim::start`), то
    // есть приходит теми же флагами.
    let enabled = fow::fog_enabled(
        side,
        &game.teams,
        &game.balloon,
        game.match_over,
        false,
        switch,
    );
    res.fow.set_enabled(enabled);
    // Выключенный туман снимает пелену и С ОБЪЕКТОВ: маска остаётся лежать
    // такой, какой была (мы её не гасим — вернётся вместе с туманом), поэтому
    // выключатель едет материалам отдельным полем.
    veil.enabled = enabled;
    // Сезон карты — той же раздачей: тон тени всей сцены задаёт таблица
    // палитры, которую выбирает `GetSeasonType` (`dogenerate.inc:2075-2077`,
    // `render::sync_fog_veil`). До прихода мира `Game::winter` = лето.
    veil.winter = game.winter;
    if let Some(e) = res.plane {
        let want = if enabled {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if spawn {
            // Сущности из Commands ещё нет в Query в первом кадре.
            commands.entity(e).insert(want);
        } else if let Ok(mut v) = vis.get_mut(e) {
            if *v != want {
                *v = want;
            }
        }
    }
    if !enabled {
        return;
    }

    let dt = time.delta_secs();
    res.since += dt;
    if res.since >= RECOMPUTE_SECS {
        res.since = 0.0;

        // Источники обзора: живые юниты команды вне зданий и ДОСТРОЕННЫЕ
        // здания команды. Недострой и сидящий внутри дают 0
        // (`unit.script:11590-11600`).
        // Решётка — игровой ответ `GetFOWLOSData > 0` (клетка в тайл),
        // маска — картинка пелены (четверть тайла плюс PCF).
        res.recompute(&game);
    }

    // Перетекание идёт КАЖДЫЙ кадр, а не раз в пересчёт: иначе край тумана
    // прыгал бы ступенями по 0.1 с (`SetFOWLerpFactor`). Пока альфа доехала
    // до цели, текстуру не трогаем вовсе — иначе Bevy гнал бы её на видеокарту
    // каждый кадр.
    if !res.mask.settled() {
        if let Some(handle) = res.image.clone() {
            advance_texture(&mut images, &handle, &mut res.mask, dt);
        }
    }
}

/// Текстура пелены: RGB чёрный, альфа = затемнение текселя маски. Размер —
/// в [`client::logic::fow::FOG_SUBDIV`] раз мельче решётки видимости;
/// фильтрация линейная, она добавляет к PCF-скату ещё полтексель с каждой
/// стороны. Стартовая альфа — сплошная чернота, ровно как у свежей
/// [`FogMask`]: первый кадр не мигает.
fn fog_image(w: i32, h: i32) -> Image {
    let size = (w.max(1) as usize) * (h.max(1) as usize);
    let mut image = Image::new(
        Extent3d {
            width: w.max(1) as u32,
            height: h.max(1) as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        vec![[0u8, 0, 0, alpha_byte(UNKNOWN_ALPHA)]; size].concat(),
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        address_mode_u: ImageAddressMode::ClampToEdge,
        address_mode_v: ImageAddressMode::ClampToEdge,
        ..default()
    });
    image
}

fn alpha_byte(a: f32) -> u8 {
    (a.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Шаг перетекания альфы в текстуру: правятся только те байты, которые
/// сдвинулись, — на устоявшемся крае это ноль записей, на едущем — узкая
/// каёмка вокруг пятна обзора.
fn advance_texture(
    images: &mut Assets<Image>,
    handle: &Handle<Image>,
    mask: &mut FogMask,
    dt: f32,
) {
    let Some(mut image) = images.get_mut(handle) else {
        return;
    };
    let Some(data) = image.data.as_mut() else {
        return;
    };
    mask.advance(dt, |i, a| {
        if let Some(px) = data.get_mut(i * 4 + 3) {
            *px = a;
        }
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn pacing_visibility_and_orders_follow_confirmed_step() {
        use super::*;
        use client::logic::{orders::WorldPick, pick::Ray, select, view_units};
        use sim::{scenario, Command, Map, World};

        let mut world = World::new(17, Map::open(64, 64), scenario::m1_classes());
        let scout = world.spawn(0, 0, Map::tile_center(8, 8));
        let enemy = world.spawn(1, 0, Map::tile_center(29, 8));
        world.start_match(&[0, 1]);
        world.step(&[Command::Move {
            units: vec![scout],
            goal: Map::tile_center(40, 8),
            attack: false,
            dir: sim::V2::new(sim::Fx::ONE, sim::Fx::ZERO),
        }]);
        let mut game = Game::new();
        game.alpha = 1.0;
        game.units = view_units(&world);
        game.units[0].walking = true;
        game.units[0].x = 8.1;
        game.interp.resync(game.units.clone());
        game.units[0].x = 8.5;
        game.interp.push_paced(game.units.clone(), Some(&world));
        let mut fog = FowRes::for_input_test(0, 64.0, 64.0);
        fog.mask = FogMask::new(64, 64);
        fog.unit_dov = vec![20];
        fog.recompute(&game);
        let before = fog.mask.target().to_vec();
        game.interp
            .continue_walk(Some(&world), Some(&fog.fow), Some(0), 3.0, 1.0, 0.4);
        let shown = game.interp.pos(0, 1.0).unwrap();
        assert!(shown.0 > 9.0);
        game.units[0].x = shown.0;
        fog.recompute(&game);
        assert_eq!(before, fog.mask.target());
        assert_eq!(
            select::click_pick_own(&game.units, 0, Ray::vertical(shown)),
            Some(scout)
        );
        let ray = Ray::vertical((29.5, 8.5));
        let selected = [scout];
        let kill = client::logic::kill_table(&world);
        let order = |game: &Game, fog: &FowRes| {
            let mut pick = WorldPick::new(
                &selected,
                &game.units,
                &[],
                &[],
                &[0, 1],
                0,
                ray,
                fog,
                &kill,
                &[],
                &[],
                &[],
            );
            pick.units(|_, _| 0.0);
            pick.finish().command(&selected, &[], 0)
        };
        assert!(!fog.shows_world(29.5, 8.5));
        assert_eq!(select::click_pick_enemy(&game.units, 0, ray, &fog), None);
        assert_eq!(order(&game, &fog), None);

        game.units[0].x = 9.1;
        game.interp.push_paced(game.units.clone(), Some(&world));
        game.interp
            .continue_walk(Some(&world), Some(&fog.fow), Some(0), 0.0, 1.0, 0.4);
        game.units[0].x = game.interp.pos(0, 1.0).unwrap().0;
        fog.recompute(&game);
        assert_ne!(before, fog.mask.target());
        assert!(fog.shows_world(29.5, 8.5));
        assert_eq!(
            select::click_pick_enemy(&game.units, 0, ray, &fog),
            Some(enemy)
        );
        assert!(
            matches!(order(&game, &fog), Some(Command::Attack { target: sim::Target::Unit(id), .. }) if id == enemy)
        );
    }

    /// Кирпич N-C84b: условие действия `Ctrl+F` — `onshortcut.inc:1187`.
    /// В обычной партии клавиша не делает ничего, в редакторе — пускает.
    #[test]
    fn ctrl_f_touches_the_fog_only_in_the_editor() {
        assert!(
            !super::fog_toggle_allowed(false),
            "обычная партия: `Ctrl+F` молчит"
        );
        assert!(
            super::fog_toggle_allowed(true),
            "редактор: переключатель доступен"
        );
    }

    /// N-R1-g: исследованный монгольфьер обязан СНИМАТЬ туман, а для этого
    /// флаги игроков должны доехать из мира до [`fow::fog_enabled`]
    /// (`_player_UpdateFOW`, player.script:456-457). Само правило проверено
    /// в `logic::fow` без Bevy; здесь сторожим ПРОВОДКУ: система долго
    /// передавала литерал `[false; MAX_PLAYERS]`, и тест на правило был
    /// зелёным при мёртвой ветке.
    #[test]
    fn balloon_flags_reach_the_fog_switch() {
        let src = include_str!("fow.rs").replace(
            "
", "
",
        );
        let body = src
            .split("pub fn update(")
            .nth(1)
            .expect("система тумана")
            .split(
                "
}
",
            )
            .next()
            .expect("система закрыта");
        assert!(
            body.contains("&game.balloon"),
            "флаги шара обязаны приходить из мира"
        );
        assert!(
            !body.contains("[false; sim::MAX_PLAYERS]"),
            "литерал-заглушка вернулась — шар снова не снимает туман"
        );
    }
}
