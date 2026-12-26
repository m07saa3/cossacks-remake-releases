//! Счёт игроков и время над миникартой, столбы перемирия `ptborder` в мире
//! (спека `docs/spec/match-options.md` §2.3, §2.5, §2.6).
//!
//! Чистые правила — [`client::logic::peacetime`] (там же разбор оригинала и
//! тесты на живом `sim::World`); здесь только показ.
//!
//! # Столбы
//!
//! `SetupBorderObjects` (`common.inc/dogenerate.inc:1430-1527`) расставляет
//! объекты `misc/ptborder` (на воде — `ptborderwater`, :1467-1471) вдоль рёбер
//! между ячейками скан-сетки с разными владельцами, шагом 1 тайл, при
//! генерации карты и ТОЛЬКО если включено перемирие (:2065). В ядре их нет —
//! это декорация без коллизии (вердикт N-K9), поэтому клиент считает точки сам
//! по `World::territory()`.
//!
//! Исчезают они в момент истечения: глобальный прогресс собирает все объекты
//! игрока `misc` со `StringTag = 100` и уничтожает их
//! (`progress/progress.inc/nothing.inc:658-689`). У нас — снос сущностей, как
//! только `World::peace_mode()` стал ложным.
//!
//! # Блок над миникартой
//!
//! `showeditorinfo.inc:524-535, 558`: текстовый блок с якорями
//! `halRightWidth`/`valBottomHeight` в `(−10, −minimap − round(33·dpiscale))`,
//! шрифт `gc_font_default = 'sans12'` (`lib/classes.script:4540, 4708`), белый
//! без тени (`:121-125`; тень только зимой, `:541-546`). Сверху вниз:
//!
//! * цвет, имя и счёт каждого участника;
//! * «Длительность <время партии>» (`gui|minimap.info.time`, :524-526);
//! * «Осталось мира <остаток>» (`gui|minimap.info.peacetime`, :527-535) —
//!   только под `gbool_peacemode`.
//!
//! Блок прижат НИЗОМ, поэтому строка перемирия всегда последняя, а всё
//! остальное растёт вверх. Верх блока у оригинала занимают счёт игроков
//! (`:130-521`, отладочная часть — `menu-screens.md` §10.1) и «Режим мира»
//! редакторского флага (`:288-289`); счёт добавляется выше строк времени.
//!
//! ДОЛГ: зимняя ветка блока рисуется с чёрной тенью (`:541-546`) — времён года
//! у клиента пока нет; DPI-масштаб ×2 (`_gui_GetAbsScaleByDPI`) здесь тоже не
//! применён, как и в [`crate::logmsg`].

use crate::bitfont::{BitFonts, BitText};
use crate::hudatlas::HudAtlasRes;
use crate::{GameDirRes, GameEnt};
use bevy::asset::RenderAssetUsages;
use bevy::image::{CompressedImageFormats, ImageSampler, ImageType};
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use client::logic::peacetime as logic;
use client::vat::to_world;

/// `gc_font_default` = `sans12` (`lib/classes.script:4540, 4708`).
const FONT: &str = "sans12";

/// Высота миникарты, px: `SetGUIMiniMapHeight(cMinimapSize)` при
/// `cMinimapSize = 240` (`initminimap.inc:5, 32`). У нас тело миникарты той же
/// стороны ([`crate::minimap::SIZE`]).
const MINIMAP_H: f32 = crate::minimap::SIZE;

/// Отступы блока: `x = −10`, `y = −minimap − round(33·dpiscale)`
/// (`showeditorinfo.inc:558`).
const RIGHT_PX: f32 = 10.0;
const GAP_PX: f32 = 33.0;

/// Слой блока: над миром, под миникартой (пересечься они не могут — блок
/// стоит выше её верхнего края).
const INFO_Z: i32 = 2;

/// Общий узел счёта и времени над миникартой.
#[derive(Component)]
pub struct PeaceInfo;

#[derive(Component)]
pub struct ScoreColor(u8);

#[derive(Component)]
pub struct ScoreLabel;

/// Столб границы в мире: по нему туман гасит их каждый кадр.
#[derive(Component)]
pub struct BorderPost;

/// Готовые ассеты одного вида столба.
#[derive(Clone)]
struct PostAssets {
    mesh: Handle<Mesh>,
    material: Handle<StandardMaterial>,
}

#[derive(Resource, Default)]
pub struct PeaceRes {
    /// Сетка, по которой стоят живые столбы: сменилась — это другая карта.
    dims: Option<(u16, u16)>,
    /// `[ptborder, ptborderwater]`; `None` — модель не нашлась.
    models: [Option<PostAssets>; 2],
    /// Модели уже пробовали грузить (без копии игры второй раз не пытаемся).
    tried: bool,
    live: Vec<Entity>,
}

/// Вход в матч: блок над миникартой (пустой и скрытый до первого мира).
pub fn setup(mut commands: Commands) {
    commands
        .spawn((
            GameEnt,
            PeaceInfo,
            Node {
                position_type: PositionType::Absolute,
                right: Val::Px(RIGHT_PX),
                bottom: Val::Px(MINIMAP_H + GAP_PX),
                ..default()
            },
            GlobalZIndex(INFO_Z),
            Visibility::Hidden,
        ))
        .with_children(|parent| {
            parent.spawn((
                ScoreLabel,
                BitText::new(FONT, String::new(), Color::WHITE),
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(0.0),
                    top: Val::Px(0.0),
                    ..default()
                },
            ));
            for side in 0..sim::player::MERCENARY {
                parent.spawn((
                    ScoreColor(side),
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(0.0),
                        width: Val::Px(10.0),
                        height: Val::Px(10.0),
                        border: UiRect::all(Val::Px(1.0)),
                        ..default()
                    },
                    BackgroundColor(Color::WHITE),
                    BorderColor::all(Color::BLACK),
                    Visibility::Hidden,
                ));
            }
        });
}

/// Слоты активных и выбывших участников, сначала команды, затем одиночки.
/// `showeditorinfo.inc:346–456`: команда считается группой при двух участниках.
fn score_players(world: &sim::World) -> Vec<(u8, u8)> {
    let players: Vec<_> = (0..sim::player::MERCENARY)
        .filter(|&side| {
            let p = world.player(side);
            p.present() && (p.in_game() || p.left() || p.victory() != sim::Victory::None)
        })
        .collect();
    let mut rows: Vec<_> = players
        .iter()
        .map(|&side| {
            let team = world.player(side).team();
            let grouped = team != 0
                && players
                    .iter()
                    .filter(|&&other| world.player(other).team() == team)
                    .count()
                    > 1;
            (side, if grouped { team } else { 0 })
        })
        .collect();
    rows.sort_by_key(|&(side, team)| (team == 0, team, side));
    rows
}

/// `counter.scores / 100` (`showeditorinfo.inc:395–408, 466–479`).
fn score_text(scores: i64) -> String {
    format!("{}.{:02}", scores / 100, scores % 100)
}

/// Счёт игроков, длительность партии и остаток перемирия.
///
/// Видимость блока — та же, что у миникарты: `SetGUIElementVisible(elmParent,
/// (gInterface.gamemode <> gc_gamemode_mainmenu) and GetGUIMiniMapVisible)`
/// (`showeditorinfo.inc:559`). Первый конъюнкт у нас выполнен состоянием
/// `AppState::Game`, второй читается ровно там же, где его читает
/// [`crate::minimap::visibility`]: тумблер `Alt+M` и маска открытого меню
/// матча (`showmenu.inc:134-135`).
#[allow(clippy::too_many_arguments)] // видимость блока = видимость миникарты
#[allow(clippy::type_complexity)] // корень, надпись и цветные метки независимы
pub fn sync_info(
    game: Res<crate::game::Game>,
    net: Res<crate::game::NetRes>,
    atlas: Res<HudAtlasRes>,
    fonts: Res<BitFonts>,
    mm: Res<crate::minimap::MinimapRes>,
    pause: Res<crate::pause::PauseRes>,
    mut q: Query<(&mut Node, &mut Visibility), (With<PeaceInfo>, Without<ScoreColor>)>,
    mut labels: Query<&mut BitText, With<ScoreLabel>>,
    mut markers: Query<
        (
            &ScoreColor,
            &mut Node,
            &mut BackgroundColor,
            &mut Visibility,
        ),
        Without<PeaceInfo>,
    >,
) {
    let Ok((mut node, mut vis)) = q.single_mut() else {
        return;
    };
    let Ok(mut text) = labels.single_mut() else {
        return;
    };
    let Some(tick) = game.tick else {
        *vis = Visibility::Hidden;
        return;
    };
    if !mm.visible || pause.open {
        *vis = Visibility::Hidden;
        return;
    }
    let mut lines = String::new();
    let mut positions = [None; sim::MAX_PLAYERS];
    if let Some(world) = net.world() {
        let rows = score_players(world);
        let has_teams = rows.iter().any(|&(_, team)| team > 0);
        let mut previous_team = None;
        for (side, team) in rows {
            let player = world.player(side);
            if team > 0 && previous_team != Some(team) {
                lines.push_str("%style(spacer1)%\n\n\n\n\n%style(normal)%");
            } else if team == 0 && previous_team.is_some_and(|t| t > 0) {
                lines.push_str("%style(spacer1)%\n\n\n%style(normal)%");
                lines.push_str(&atlas.new_text("minimap.info.teamffa", "Без команды"));
                lines.push('\n');
            }
            previous_team = Some(team);
            let name = game
                .player_name(side)
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    if game.play_side() == Some(side) && !net.name.is_empty() {
                        net.name.clone()
                    } else if player.is_bot() {
                        atlas.gui_text(
                            &format!("difficulty.{}", player.difficulty() + 1),
                            "Компьютер",
                        )
                    } else {
                        format!("{} {}", atlas.new_text("mods.unknown", "Игрок"), side + 1)
                    }
                });
            let defeated = player.left() || player.victory() == sim::Victory::Lose;
            let y = fonts.measure(FONT, &lines).1 - fonts.line_step(FONT);
            positions[side as usize] = Some((y, defeated));
            if defeated {
                lines.push_str("%color(A0A0A0)%");
            }
            lines.push_str(&format!(
                "    {} : {}",
                name.replace(['\r', '\n'], " "),
                score_text(player.scores())
            ));
            if defeated {
                lines.push_str("%color(default)%");
            }
            lines.push('\n');
        }
        if has_teams {
            lines.push_str("%style(spacer1)%\n\n%style(normal)%");
        }
    }
    for (marker, mut marker_node, mut color, mut marker_vis) in &mut markers {
        let want = if let Some((y, defeated)) = positions[marker.0 as usize] {
            let rgb = crate::minimap::palette_color(game.color_of(marker.0));
            let col =
                Color::srgb_u8(rgb.0, rgb.1, rgb.2).with_alpha(if defeated { 0.5 } else { 1.0 });
            if color.0 != col {
                color.0 = col;
            }
            let top = Val::Px(y + 6.0);
            if marker_node.top != top {
                marker_node.top = top;
            }
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if *marker_vis != want {
            *marker_vis = want;
        }
    }
    // «Длительность <t>»: `_misc_TimeToStr(GetGameTime, True)` (:524-526).
    lines.push_str(&format!(
        "{} {}",
        atlas.gui_text("minimap.info.time", "Длительность"),
        logic::time_to_str(tick as i64 / sim::TICK_RATE as i64)
    ));
    // «Осталось мира <t>» — строка живёт ровно столько, сколько перемирие.
    if let Some(peace) = logic::peace_line_of(
        game.peace_mode,
        game.peace_left_secs,
        &atlas.gui_text("minimap.info.peacetime", "Осталось мира"),
    ) {
        lines.push('\n');
        lines.push_str(&peace);
    }
    if text.text != lines {
        text.text = lines;
    }
    // Якорь `halRightWidth`/`valBottomHeight`: правый-нижний угол блока
    // закреплён, поэтому размер узла должен равняться размеру текста —
    // иначе строки поедут вниз, на миникарту.
    let (w_px, h_px) = fonts.measure(FONT, &text.text);
    if node.width != Val::Px(w_px) || node.height != Val::Px(h_px) {
        node.width = Val::Px(w_px);
        node.height = Val::Px(h_px);
    }
    *vis = Visibility::Visible;
}

/// Столбы границ: считаются один раз по сетке владения, живут пока идёт
/// перемирие, гаснут под туманом.
///
/// Туман у нас — пелена ПЛЮС явное скрытие объектов (`fog-of-war.md` §6.2):
/// столб торчит над пеленой (габарит по Y до 0.25 тайла, `ptborder.prop:26`),
/// поэтому без гейта он был бы виден в неразведанной черноте. Правило то же,
/// что у декора окружения ([`crate::envnodes::fog_visibility`]) и зданий.
#[allow(clippy::too_many_arguments)] // системе нужны три Assets и папка игры
pub fn sync_borders(
    mut commands: Commands,
    game: Res<crate::game::Game>,
    game_dir: Res<GameDirRes>,
    fow: Res<crate::fow::FowRes>,
    mut res: ResMut<PeaceRes>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut posts: Query<(&Transform, &mut Visibility), With<BorderPost>>,
) {
    // Сетка приходит один раз (`FillOwnerMap` при подъёме партии) и больше не
    // меняется; сменилась размерность — это другая карта, столбы заново.
    if res.dims != Some(game.territory_dims) {
        res.dims = Some(game.territory_dims);
        despawn_posts(&mut commands, &mut res);
    }
    if !game.peace_mode {
        // `nothing.inc:666-689`: с концом перемирия столбы уничтожаются все.
        despawn_posts(&mut commands, &mut res);
        return;
    }
    if !res.live.is_empty() {
        // Столбы стоят — остаётся туман: он меняется каждый кадр, и объект
        // под неразведанным гасится целиком (`fog-of-war.md` §6.2).
        for (tf, mut vis) in &mut posts {
            let want = crate::envnodes::fog_visibility(fow.at(tf.translation.x, tf.translation.z));
            if *vis != want {
                *vis = want;
            }
        }
        return;
    }
    if game.border_posts.is_empty() {
        return;
    }
    if !res.tried {
        res.tried = true;
        if let Some(dir) = game_dir.0.as_deref() {
            for (i, sid) in ["ptborder", "ptborderwater"].into_iter().enumerate() {
                res.models[i] = load_post(sid, dir, &mut meshes, &mut materials, &mut images);
            }
        }
    }
    let (land, water) = (res.models[0].clone(), res.models[1].clone());
    if land.is_none() && water.is_none() {
        return;
    }
    for (x, z, wet) in &game.border_posts {
        // Водяной вариант, если он есть; иначе обычный (у обоих один материал
        // `ptborder`, `materials/misc/misc.mat:39-40`).
        let assets = match wet {
            true => water.as_ref().or(land.as_ref()),
            false => land.as_ref().or(water.as_ref()),
        };
        let Some(assets) = assets else {
            continue;
        };
        // `RandomRollAngle = True` (`ptborder.prop:64-66`) — разброс вокруг
        // вертикали делает движок, а смысл `DeltaRollAngle = 1` из скриптов
        // не выводится (`object-direction.md` §6 п. 4). У нас случайность
        // недопустима (узлы разойдутся), поэтому угол берётся хэшем
        // координат — тем же, что у декора окружения.
        let yaw = (crate::envnodes::env_hash(*x, *z) >> 20 & 0xffff) as f32 / 65535.0
            * std::f32::consts::TAU;
        // Высота — 0: посадки объектов на рельеф у клиента нет ни у кого
        // (`envnodes`, `buildings`, маркеры — все на нуле), хотя земля уже
        // не плоскость ([`crate::render::water::HeightField`]). Для водяного
        // варианта оригинал ставит `OffsetCollideOption = ocoTerrainWater`
        // (`ptborderwater.prop:69-71`) — посадку по уровню воды (−0.5); это
        // тот же общий долг клиента, а не свойство столба.
        let e = commands
            .spawn((
                GameEnt,
                BorderPost,
                Mesh3d(assets.mesh.clone()),
                MeshMaterial3d(assets.material.clone()),
                Transform::from_xyz(*x, 0.0, *z).with_rotation(Quat::from_rotation_y(yaw)),
                crate::envnodes::fog_visibility(fow.at(*x, *z)),
            ))
            .id();
        res.live.push(e);
    }
}

fn despawn_posts(commands: &mut Commands, res: &mut PeaceRes) {
    for e in res.live.drain(..) {
        commands.entity(e).despawn();
    }
}

/// Модель столба из копии игры: один кадр меша в масштабе `.prop`
/// (`DefaultScale = 0.325`, `ptborder.prop:58-62`) и материал `ptborder`.
fn load_post(
    sid: &str,
    dir: &std::path::Path,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> Option<PostAssets> {
    let model = importer::load_model(dir, importer::RACE_MISC, sid)
        .map_err(|e| warn!("столб {sid} не загрузился ({e:#}) — границы мира не видно"))
        .ok()?;
    let frame = model.frames.first()?;
    let positions: Vec<[f32; 3]> = frame
        .iter()
        .map(|p| to_world(*p, model.scale.xyz))
        .collect();
    let normals = importer::smooth_normals(&positions, &model.indices);
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, model.uvs.clone());
    mesh.insert_indices(Indices::U32(model.indices.clone()));
    let texture = model.texture_path.as_ref().and_then(|path| {
        let bytes = std::fs::read(path)
            .map_err(|e| warn!("{sid}: текстура {} не читается: {e}", path.display()))
            .ok()?;
        let image = Image::from_buffer(
            &bytes,
            ImageType::Extension("dds"),
            CompressedImageFormats::all(),
            true,
            ImageSampler::Default,
            RenderAssetUsages::RENDER_WORLD,
        )
        .map_err(|e| warn!("{sid}: текстура не декодируется: {e}"))
        .ok()?;
        Some(images.add(image))
    });
    Some(PostAssets {
        mesh: meshes.add(mesh),
        material: materials.add(StandardMaterial {
            base_color_texture: texture,
            perceptual_roughness: 1.0,
            metallic: 0.0,
            // Материал `ptborder` (`materials/misc/misc.mat:38-41`) своих
            // ключей смешивания не задаёт и берёт шаблонные из
            // `materials/ref/refbase.mat:17-18`: `BlendingMode = bmAlphaTest50`
            // и `FaceCulling = fcNoCull` — альфа-вырезка по половине и обе
            // стороны граней.
            double_sided: true,
            cull_mode: None,
            alpha_mode: AlphaMode::Mask(0.5),
            ..default()
        }),
    })
}

#[cfg(test)]
mod score_tests {
    use super::*;

    #[test]
    fn team_scores_include_both_sides_and_omit_empty_slots() {
        let mut world = sim::World::new(1, sim::Map::open(64, 64), Vec::new());
        world.set_teams(&[1, 2, 1, 2, 0]);
        world.start_match(&[0, 1, 2, 3, 4]);
        let rows = score_players(&world);
        assert_eq!(
            rows.iter().map(|row| row.0).collect::<Vec<_>>(),
            [0, 2, 1, 3, 4]
        );
        assert_eq!(rows[0].1, rows[1].1);
        assert_eq!(rows[2].1, rows[3].1);
        assert_ne!(rows[0].1, rows[2].1);
        assert_eq!(rows[4].1, 0);
        assert_eq!(score_text(0), "0.00");
        assert_eq!(score_text(12345), "123.45");
        assert_eq!(score_text(105), "1.05");
    }

    #[test]
    fn score_block_stays_above_minimap_on_ultrawide() {
        let mut class = sim::scenario::m1_classes().remove(0);
        class.score = 125;
        let mut sim = sim::World::new(1, sim::Map::open(64, 64), vec![class]);
        sim.spawn(0, 0, sim::Map::tile_center(4, 4));
        sim.spawn(1, 0, sim::Map::tile_center(10, 10));
        sim.spawn(1, 0, sim::Map::tile_center(11, 10));
        sim.start_match(&[0, 1]);
        let mut game = crate::game::Game::new();
        game.tick = Some(1);
        game.side = Some(0);
        let fonts = BitFonts::metrics_only(vec![importer::font::FontDef {
            name: FONT.into(),
            char_height: 15,
            vspace: 1,
            hspace: 0,
            max_char: 256,
            font_file: None,
            glyphs: vec![
                importer::font::Glyph {
                    width: 5,
                    ..default()
                };
                256
            ],
        }]);
        let mut app = App::new();
        app.insert_resource(game)
            .insert_resource(crate::game::NetRes::for_test_world(sim))
            .init_resource::<HudAtlasRes>()
            .insert_resource(fonts)
            .init_resource::<crate::pause::PauseRes>()
            .init_resource::<crate::minimap::MinimapRes>()
            .add_systems(Startup, setup)
            .add_systems(Update, sync_info);
        app.update();
        let world = app.world_mut();
        let label = world
            .query_filtered::<&BitText, With<ScoreLabel>>()
            .single(world)
            .unwrap();
        assert!(label.text.contains("test : 1.25"), "{}", label.text);
        assert!(label.text.contains("2.50"), "{}", label.text);
        assert!(label.text.contains("Длительность"));
        let node = world
            .query_filtered::<&Node, With<PeaceInfo>>()
            .single(world)
            .unwrap();
        assert_eq!(node.position_type, PositionType::Absolute);
        assert_eq!(node.right, Val::Px(10.0));
        assert_eq!(node.bottom, Val::Px(273.0));
        assert_eq!(node.height, Val::Px(48.0));
        assert!(matches!(node.width, Val::Px(w) if w > 0.0));
        // Якорь на правом краю остаётся тем же при 1920 и 5120 px.
        let marker_count = world.query::<&ScoreColor>().iter(world).count();
        assert_eq!(marker_count, sim::player::MERCENARY as usize);
        let mut visible_markers = world
            .query::<(&ScoreColor, &Node, &Visibility)>()
            .iter(world)
            .filter(|(_, _, vis)| **vis == Visibility::Inherited)
            .map(|(marker, node, _)| (marker.0, node.top))
            .collect::<Vec<_>>();
        visible_markers.sort_by_key(|(side, _)| *side);
        assert_eq!(visible_markers, [(0, Val::Px(6.0)), (1, Val::Px(22.0))]);
        world.resource_mut::<crate::minimap::MinimapRes>().visible = false;
        app.update();
        let world = app.world_mut();
        assert_eq!(
            *world
                .query_filtered::<&Visibility, With<PeaceInfo>>()
                .single(world)
                .unwrap(),
            Visibility::Hidden
        );
    }
}
