//! «Резинка» стены: ломаная сегментов под курсором с вердиктом ядра на
//! каждую клетку.

use super::*;

// Плиток-вердиктов под клетками стены здесь БОЛЬШЕ НЕТ (баг Б1, пакет П2):
// оригинал под превью стены не рисует на земле ничего — ни подсветки клеток,
// ни квадратов (`docs/spec/editor-parity.md` §7.1, `buildings.rs` шапка). Серые
// плиты, которые владелец видел под основаниями башен
// (`asset-cache/reference/owner-bug1-tower-gray-base.png`), — это они и были.
// Вердикт клетки виден по ТОНУ призрака сегмента: разрешённая мигает серым
// `gc_gui_blinkmode_canbuild`, отклонённая — красным `cannotbuild`.

/// Любая сущность «резинки» стены — отдельный фильтр, чтобы не мешать пулу
/// обычного превью.
#[derive(Component)]
pub struct WallPreviewEnt;

/// Клетка «резинки»: тайл, номер вариации (меш) и вердикт ядра.
pub(super) struct WallCellPlan {
    pub(super) pos: Vec3,
    pub(super) variation: u8,
    pub(super) ok: bool,
}

/// Разбор кадра режима стены.
///
/// Клетки и вариации считает ЯДРО (`wall::line_cells` + `wall::sprites`),
/// вердикт каждой — `World::can_place_building`.
///
/// **Отличие от вердикта, который вынесет команда**: `build_wall` проверяет
/// клетку, ВИДЯ призраков всего кластера (`check_site_wall(.., cells,
/// sprites)`) — так шаг 4 блока стен разрешает примыкание к соседней клетке
/// той же ломаной. Публичного вызова с этим списком у ядра нет
/// (`check_site_wall` — `pub(crate)`), поэтому превью спрашивает без него и в
/// одном углу строже команды: клетка, которую спасает только сосед по этой же
/// ломаной, покажется красной, а построится. Расхождение записано долгом
/// (`docs/design/client-wiring.md` §7).
pub(super) fn wall_plan(
    draft: &client::logic::walls::WallDraft,
    world: &sim::World,
    side: u8,
    cursor: Option<(i32, i32)>,
    terrain: &crate::camera::Terrain,
) -> Vec<WallCellPlan> {
    client::logic::walls::preview(&draft.line(cursor), &world.map)
        .into_iter()
        .map(|(tile, sprite)| {
            let pos = sim::wall::cell_center(tile);
            // Цена сегмента не списывается (`wall::SEGMENT_PRICE_CHARGED`),
            // поэтому «нет ресурсов» — не приговор клетке: вход в режим
            // проверяется один раз и уже случился ([`place_ok`]).
            let ok = place_ok(world, side, draft.class, pos);
            WallCellPlan {
                pos: preview_anchor(pos, terrain),
                variation: sim::wall::variation(sprite),
                ok,
            }
        })
        .collect()
}

/// «Резинка» стены: клетки будущего кластера мешами своих вариаций. Ничего,
/// кроме призраков сегментов, на землю не кладётся — как в оригинале.
#[allow(clippy::too_many_arguments, clippy::type_complexity)] // превью читает ввод, мир и три Assets
pub fn sync_wall_preview(
    mut commands: Commands,
    time: Res<Time>,
    panel: Res<crate::unitpanel::PanelRes>,
    hover: Res<crate::resbar::UiHover>,
    pause: Res<crate::pause::PauseRes>,
    game: Res<Game>,
    net: Option<Res<NetRes>>,
    game_dir: Res<GameDirRes>,
    windows: Query<&Window>,
    cam: Query<(&Camera, &GlobalTransform), With<Camera3d>>,
    mut res: ResMut<BuildingRes>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<TintedMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut q: Query<(&mut Transform, &mut Visibility), With<WallPreviewEnt>>,
) {
    let world = net.as_deref().and_then(|n| n.world());
    let plan = match (panel.wall.as_ref(), world, game.play_side()) {
        (Some(draft), Some(world), Some(side)) if !pause.open => {
            // Курсор над панелью — ломаная замирает на зафиксированных
            // вершинах (клик уходит кнопке, а не земле).
            let cursor = (!hover.over)
                .then(|| {
                    let c = windows.single().ok().and_then(|w| w.cursor_position())?;
                    let (camera, tf) = cam.single().ok()?;
                    let at = game
                        .terrain
                        .wall_cursor(camera, tf, c, (game.map_w, game.map_h))?;
                    Some(client::logic::walls::cursor_tile(at))
                })
                .flatten();
            wall_plan(draft, world, side, cursor, &game.terrain)
        }
        _ => Vec::new(),
    };
    if plan.is_empty() {
        let ents: Vec<Entity> = res.preview.wall_cells.iter().map(|(e, _)| *e).collect();
        for e in ents {
            if let Ok((_, mut vis)) = q.get_mut(e) {
                if *vis != Visibility::Hidden {
                    *vis = Visibility::Hidden;
                }
            }
        }
        return;
    }
    let Some(world) = world else { return };
    let class = panel.wall.as_ref().map(|d| d.class).unwrap_or_default();
    let color = game.play_side().map(|s| game.color_of(s)).unwrap_or(0);

    // Призраки сегментов: меш своей вариации в центре тайла, развёрнутый тем же
    // `wall_variation_roll`, что и поставленный сегмент, — иначе призрак стоял
    // бы иначе, чем встанет стена. Материал — тот же призрачный, что у здания:
    // каждая клетка кластера получает своё мигание с тем же `bUseColor = False`
    // (`miscext2.script:1076-1078`), то есть текстуру и масть сохраняет, а
    // вердикт клетки виден по «свету запрета».
    for (i, cell) in plan.iter().enumerate() {
        let Some(assets) = model(
            &mut res,
            class,
            cell.variation,
            world,
            &game_dir,
            &mut meshes,
            &mut images,
        ) else {
            continue;
        };
        let mat = ghost_material(
            &mut res,
            &mut materials,
            assets.texture.clone(),
            assets.surface,
            color,
            !cell.ok,
        );
        let rot = wall_variation_rotation(cell.variation);
        let want = (cell.variation, cell.ok);
        match res.preview.wall_cells.get_mut(i) {
            Some((e, was)) => {
                if let Ok((mut tf, mut vis)) = q.get_mut(*e) {
                    tf.translation = cell.pos;
                    tf.rotation = rot;
                    *vis = Visibility::Visible;
                }
                if *was != want {
                    *was = want;
                    commands
                        .entity(*e)
                        .insert((Mesh3d(assets.mesh.clone()), MeshMaterial3d(mat)));
                }
            }
            None => {
                let e = commands
                    .spawn((
                        GameEnt,
                        WallPreviewEnt,
                        Mesh3d(assets.mesh.clone()),
                        MeshMaterial3d(mat),
                        Transform::from_translation(cell.pos).with_rotation(rot),
                    ))
                    .id();
                res.preview.wall_cells.push((e, want));
            }
        }
    }
    refresh_ghost_mats(&res, &mut materials, time.elapsed_secs());
    for (e, _) in res.preview.wall_cells.iter().skip(plan.len()) {
        if let Ok((_, mut vis)) = q.get_mut(*e) {
            if *vis != Visibility::Hidden {
                *vis = Visibility::Hidden;
            }
        }
    }
}

/// Спрятать призрака (режим стройки сброшен, пауза, курсор над панелью).
pub(super) fn hide_preview(
    preview: &Preview,
    q: &mut Query<(&mut Transform, &mut Visibility), With<BuildPreviewEnt>>,
) {
    if let Some((_, e)) = preview.ghost {
        if let Ok((_, mut vis)) = q.get_mut(e) {
            if *vis != Visibility::Hidden {
                *vis = Visibility::Hidden;
            }
        }
    }
}
