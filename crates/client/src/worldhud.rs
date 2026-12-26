//! Мировой HUD (`TXGroupHUDCollection` оригинала): полоска здоровья над
//! ПОВРЕЖДЁННЫМ зданием и значки месторождений над залежами.
//!
//! Спека — `docs/spec/worldhud.md`, разбор — `docs/design/client-worldhud.md`;
//! вся арифметика (геометрия, цвета, правила показа) лежит в
//! [`client::logic::worldhud`] и покрыта тестами, здесь — только проекция
//! мира в экран и пул UI-узлов.
//!
//! Почему UI-узлы, а не квады в мире: у оригинала полоска задана В ПИКСЕЛЯХ
//! (высота 8, отступ 1, чёрные пиксели углов), а её ширина и подъём считаются
//! из ЭКРАННОЙ проекции габарита. Плоский квад в мире дал бы ту же картинку
//! только при одном зуме.
//!
//! Чего здесь нет и не должно быть (спека §5): полосок hp у ЮНИТОВ, номеров
//! отрядов, прогресса стройки и найма, счётчика крестьян в шахте — всё это в
//! оригинале либо не рисуется вовсе, либо живёт в нижней панели.

use crate::fow::FowRes;
use crate::game::Game;
use crate::hudatlas::HudAtlasRes;
use crate::{GameDirRes, GameEnt};
use bevy::prelude::*;
use client::logic::worldhud::{
    self as hud, Aabb, BarMetrics, IconVis, BAR_RECTS, ENVHUD_TERRAIN_OFFSET, METER_HEIGHT,
};
use std::collections::HashMap;

#[cfg(test)]
mod terrain_tests;

/// Мировой HUD рисуется ПОД панелями оригинала (полоса ресурсов, панель
/// выделения, меню паузы): у нас все они — корневые UI-узлы с индексом 0.
const WORLD_HUD_Z: i32 = -1;

/// Полоска целиком за пределами кадра — пропускаем (аналог
/// `GetGameObjectIsVolumeClippedByHandle`, `doprogress.inc:420`).
///
/// Это НИЖНЯЯ граница запаса: полоска висит на `lift` пикселей ВЫШЕ привязки
/// (у казармы при близкой камере это больше сотни), и постоянным запасом
/// здание за нижней кромкой теряло бы свою полоску, которая ещё в кадре.
/// Поэтому реальный запас — `max(OFFSCREEN_MARGIN_PX, lift)`, а константа
/// остаётся для случаев, когда подъём мал (стена, шахта).
const OFFSCREEN_MARGIN_PX: f32 = 64.0;

/// Узел мирового HUD (общий фильтр запроса).
#[derive(Component)]
pub struct WorldHudEnt;

/// Полоска: корень (рамка) + 10 детей в порядке рисования.
struct BarEnt {
    ents: [Entity; BAR_RECTS],
}

/// Значок месторождения: узел-картинка + материал, которым он заполнен.
/// Ключ пула — слот `World::nodes`, а не порядковый номер в плане: значок
/// живёт своей жизнью (гаснет 0.5 с после ухода залежи в туман), и
/// переиспользование чужого слота сбило бы фейд.
struct IconEnt {
    ent: Entity,
    material: String,
    /// Поколение слота — залежь сменилась, фейд начинается заново.
    generation: u32,
    /// Доля фейда 0..1 (`_gui_FadeElement`): растёт за 0.75 с, падает за 0.5 с.
    fade: f32,
    /// `userBlend` — ставится СРАЗУ, без фейда (`gui.script:3517`).
    blend: f32,
}

#[derive(Resource, Default)]
pub struct WorldHudRes {
    bars: Vec<BarEnt>,
    icons: HashMap<u32, IconEnt>,
    /// Габарит и разворот класса зданий из `.prop` (грузится один раз).
    shapes: HashMap<u16, (Aabb, f32)>,
}

impl WorldHudRes {
    /// Габарит класса: `CustomBoundingAABBMin/Max` + `DefaultRollAngle` из
    /// `.prop` игрока; без копии игры — куб ±0.5 шаблона
    /// (`ref/refbuilding.prop:85-94`).
    fn shape(&mut self, class: u16, game: &Game, dir: Option<&std::path::Path>) -> (Aabb, f32) {
        if let Some(s) = self.shapes.get(&class) {
            return *s;
        }
        let sid = game.building_sids.get(class as usize).cloned();
        let loaded = match (dir, &sid) {
            (Some(dir), Some(sid)) => importer::load_shape(dir, importer::RACE_BUILDINGS, sid)
                .map_err(|e| debug!("worldhud: габарит {sid} не прочитан ({e:#}) — куб ±0.5"))
                .ok(),
            _ => None,
        };
        let shape = match loaded {
            Some(s) => (
                Aabb {
                    min: s.aabb_min,
                    max: s.aabb_max,
                },
                s.roll_deg,
            ),
            None => (Aabb::default(), 0.0),
        };
        self.shapes.insert(class, shape);
        shape
    }
}

/// Пиксели на тайл по горизонтали на экранной строке `ay` — `1/scale`
/// оригинала (`showhud.inc:104-108`): два ray-cast'а по краям экрана на этой
/// строке и расстояние между их точками на земле.
///
/// Якорь уже спроецирован с рельефа. Для масштаба сохраняем плоский
/// расчёт на полученной строке, в том числе у границ карты (§8.5).
fn px_per_tile(camera: &Camera, cam_tf: &GlobalTransform, view_w: f32, ay: f32) -> Option<f32> {
    let left = crate::camera::cursor_ground(camera, cam_tf, Vec2::new(1.0, ay))?;
    let right = crate::camera::cursor_ground(camera, cam_tf, Vec2::new(view_w - 1.0, ay))?;
    let persp_width = (right.0 - left.0).hypot(right.1 - left.1);
    (persp_width > 1e-3).then(|| view_w / persp_width)
}

/// План кадра: одна полоска.
struct BarPlan {
    origin: (f32, f32),
    metrics: BarMetrics,
    fill: f32,
    color: [f32; 3],
}

fn node_rect(x: f32, y: f32, w: f32, h: f32) -> Node {
    Node {
        position_type: PositionType::Absolute,
        left: Val::Px(x),
        top: Val::Px(y),
        width: Val::Px(w),
        height: Val::Px(h),
        ..default()
    }
}

fn set_rect(node: &mut Node, x: f32, y: f32, w: f32, h: f32) {
    node.left = Val::Px(x);
    node.top = Val::Px(y);
    node.width = Val::Px(w.max(0.0));
    node.height = Val::Px(h.max(0.0));
}

/// Полоски здоровья повреждённых зданий. Пересчитываются каждый кадр:
/// полоска — чистая функция состояния, а период оригинала (каждый третий
/// GUI-тик, `doprogress.inc:386`) в кадре не наблюдаем (спека §8.1).
#[allow(clippy::too_many_arguments)] // системе нужны камера, туман и узлы
pub fn sync_hp_bars(
    mut commands: Commands,
    game: Res<Game>,
    game_dir: Res<GameDirRes>,
    fow: Res<FowRes>,
    cam: Query<(&Camera, &GlobalTransform), With<Camera3d>>,
    mut res: ResMut<WorldHudRes>,
    mut nodes: Query<(&mut Node, &mut BackgroundColor)>,
    mut vis: Query<&mut Visibility>,
) {
    let mut plans: Vec<BarPlan> = Vec::new();
    if let Ok((camera, cam_tf)) = cam.single() {
        if let Some(view) = camera.logical_viewport_size() {
            let dir = game_dir.0.clone();
            for b in game.buildings.iter() {
                if !hud::shows_bar(b.alive, b.built, b.hp, b.maxhp) {
                    continue;
                }
                // Полоска здания в тумане не рисуется (`doprogress.inc:422`:
                // `bVisible = (not GetFOWEnable) or (GetFOWLOSData(x,z)>0)`).
                // ВЛАДЕЛЕЦ у оригинала не проверяется вовсе — обход идёт по
                // всем игрокам (`:402`), и повреждённое здание ВРАГА под
                // обзором тоже с полоской. Мы спрашиваем `shows(owner, …)`,
                // то есть своим и союзным зданиям полоску даём без вопроса к
                // решётке: полоска обязана совпадать с видимостью самого
                // здания (`buildings.rs:345`), иначе она повиснет над пустым
                // местом или пропадёт над видимым домом. Наблюдаемо это то же
                // самое: своё здание всегда светит себе обзором.
                if !fow.shows(b.owner, b.x, b.y) {
                    continue;
                }
                // Точка привязки — позиция объекта на земле: TerrainOffset
                // контейнера `hud` равен 0.0 (`inithud.inc:32`).
                let Ok(anchor) =
                    camera.world_to_viewport(cam_tf, game.terrain.anchor(b.x, b.y, 0.0))
                else {
                    continue;
                };
                let Some(k) = px_per_tile(camera, cam_tf, view.x, anchor.y) else {
                    continue;
                };
                let (aabb, roll) = res.shape(b.class, &game, dir.as_deref());
                let metrics = hud::bar_metrics(&aabb, roll, k);
                if metrics.size_x < 1.0 {
                    continue;
                }
                // Отсечение — ПОСЛЕ метрики: запас берётся от подъёма полоски
                // (см. [`OFFSCREEN_MARGIN_PX`]), иначе здание, ушедшее за
                // нижнюю кромку на 80 px, теряло бы полоску, которая ещё
                // видна. Цена — два ray-cast'а на здание за кадром.
                let margin = OFFSCREEN_MARGIN_PX.max(metrics.lift);
                if !hud::on_screen((anchor.x, anchor.y), (view.x, view.y), margin) {
                    continue;
                }
                plans.push(BarPlan {
                    origin: hud::bar_origin((anchor.x, anchor.y), &metrics),
                    fill: hud::fill_width(b.hp, b.maxhp, metrics.size_x),
                    color: hud::bar_color(b.hp, b.maxhp),
                    metrics,
                });
            }
        }
    }

    for (i, plan) in plans.iter().enumerate() {
        let rects = hud::bar_rects(plan.metrics.size_x, plan.fill, plan.color);
        if res.bars.len() <= i {
            let ents = spawn_bar(&mut commands, plan, &rects);
            res.bars.push(BarEnt { ents });
            continue;
        }
        let bar = &res.bars[i];
        for (k, r) in rects.iter().enumerate() {
            let Ok((mut node, mut bg)) = nodes.get_mut(bar.ents[k]) else {
                continue;
            };
            // Корень стоит в абсолютных экранных координатах, дети — в
            // координатах рамки (родителем не обрезаются: Overflow::visible).
            let (x, y) = if k == 0 { plan.origin } else { (r.x, r.y) };
            set_rect(&mut node, x, y, r.w, r.h);
            let want = Color::srgb(r.color[0], r.color[1], r.color[2]);
            if bg.0 != want {
                bg.0 = want;
            }
        }
        if let Ok(mut v) = vis.get_mut(bar.ents[0]) {
            if *v != Visibility::Inherited {
                *v = Visibility::Inherited;
            }
        }
    }
    for bar in res.bars.iter().skip(plans.len()) {
        if let Ok(mut v) = vis.get_mut(bar.ents[0]) {
            if *v != Visibility::Hidden {
                *v = Visibility::Hidden;
            }
        }
    }
}

fn spawn_bar(
    commands: &mut Commands,
    plan: &BarPlan,
    rects: &[hud::BarRect; BAR_RECTS],
) -> [Entity; BAR_RECTS] {
    let color = |c: [f32; 3]| BackgroundColor(Color::srgb(c[0], c[1], c[2]));
    let root = commands
        .spawn((
            GameEnt,
            WorldHudEnt,
            GlobalZIndex(WORLD_HUD_Z),
            node_rect(plan.origin.0, plan.origin.1, rects[0].w, METER_HEIGHT),
            color(rects[0].color),
        ))
        .id();
    let mut ents = [root; BAR_RECTS];
    for (k, r) in rects.iter().enumerate().skip(1) {
        let e = commands
            .spawn((
                WorldHudEnt,
                node_rect(r.x, r.y, r.w, r.h),
                color(r.color),
                ChildOf(root),
            ))
            .id();
        ents[k] = e;
    }
    ents
}

/// План значка на кадр: куда, каким материалом и с какой видимостью.
struct IconPlan {
    /// Слот `World::nodes` — ключ пула.
    key: u32,
    generation: u32,
    material: String,
    pos: Vec2,
    /// Показ и `userBlend` по правилу `gui.script:3478-3491`.
    vis: IconVis,
}

/// Значки месторождений (`envhud`): золото, железо и уголь, центр значка на
/// два тайла выше залежи (`inithud.inc:57`).
///
/// Правило показа — `gui.script:3478-3491` дословно:
///
/// ```text
/// bNotInFOW := (not GetFOWEnable) or (GetFOWLOSData(x, z) > 0);
/// bVisible  := gPlayer[pl].bgeology or bNotInFOW;
/// blend     := if bVisible and (not bNotInFOW) then 0.5 else 1;
/// показать  → _gui_FadeElement(elm, 0.75, True)
/// спрятать  → _gui_FadeElement(elm, 0.5,  False)
/// ```
///
/// То есть залежь в тумане исчезает за 0.5 с, а у игрока с «геологией»
/// остаётся висеть полупрозрачной. Фейд исчезновения наблюдаем только
/// вместе с туманом — до этой записи он числился долгом `client.worldhud`.
///
/// Бленд и фейд — РАЗНЫЕ ручки и складываются умножением: `userBlend`
/// ставится мгновенно (`SetGUIElementUserBlend`, `:3517`), а фейд едет
/// секундами. Залежь, уходящая в туман при «геологии», поэтому не тает
/// плавно в половину — она тускнеет в тот же кадр и висит дальше.
///
/// МИКРО-ДОЛГ: у оригинала фейд исчезновения идёт с `FadeAutoDestroy = True`
/// (`gui.script:502-503`) — элемент умирает, и следующее появление стартует
/// строго с нуля. Мы разворачиваем тот же счётчик с текущего значения, то
/// есть залежь, мигающая на кромке обзора, у нас возвращается быстрее, чем в
/// оригинале (0.75 с от достигнутой доли, а не от нуля). Наблюдаемо только на
/// мигании; ради полного совпадения пришлось бы сносить узел и ждать
/// пересоздания следующим кадром.
#[allow(clippy::too_many_arguments)] // системе нужны атлас, картинки и камера
pub fn sync_deposit_icons(
    mut commands: Commands,
    time: Res<Time>,
    game: Res<Game>,
    fow: Res<FowRes>,
    cam: Query<(&Camera, &GlobalTransform), With<Camera3d>>,
    mut atlas: ResMut<HudAtlasRes>,
    mut images: ResMut<Assets<Image>>,
    mut res: ResMut<WorldHudRes>,
    mut nodes: Query<(&mut Node, &mut ImageNode)>,
    mut vis: Query<&mut Visibility>,
) {
    let mut plans: Vec<IconPlan> = Vec::new();
    // Сторона значка с DPI-масштабом интерфейса: `envhud` — единственный
    // контейнер, который его получает (`inithud.inc:47`), полоски hp нет.
    let mut icon_px = hud::envhud_icon_px(1.0);
    if let Ok((camera, cam_tf)) = cam.single() {
        if let Some(view) = camera.logical_viewport_size() {
            icon_px = hud::envhud_icon_px(crate::widgets::dpi_scale(view.y));
            for n in game.nodes.iter().filter(|n| n.alive && n.deposit) {
                let Some(material) = hud::deposit_material(n.kind) else {
                    continue;
                };
                let world = game.terrain.anchor(n.x, n.y, ENVHUD_TERRAIN_OFFSET);
                let Ok(p) = camera.world_to_viewport(cam_tf, world) else {
                    continue;
                };
                if !hud::on_screen((p.x, p.y), (view.x, view.y), icon_px) {
                    continue;
                }
                plans.push(IconPlan {
                    key: n.id.index,
                    generation: n.id.generation,
                    material,
                    pos: p,
                    // `bNotInFOW` — точка залежи под обзором СЕЙЧАС; владельца
                    // у залежи нет (игрок `gc_playerind_env`), поэтому вопрос
                    // к решётке прямой.
                    vis: hud::icon_vis(game.geology, fow.shows_world(n.x, n.y)),
                });
            }
        }
    }

    let dt = time.delta_secs();
    let mut alive: std::collections::HashSet<u32> = std::collections::HashSet::new();
    for plan in &plans {
        alive.insert(plan.key);
        // `halParentMiddle/valParentMiddle` — центр значка в точке привязки
        // (`showhud.inc:38`).
        let half = icon_px / 2.0;
        let (x, y) = (plan.pos.x - half, plan.pos.y - half);
        let fresh = match res.icons.get(&plan.key) {
            Some(icon) => icon.material != plan.material || icon.generation != plan.generation,
            None => true,
        };
        if fresh {
            let image = atlas.image(&plan.material, &mut images);
            let node = ImageNode {
                color: Color::srgba(1.0, 1.0, 1.0, 0.0),
                ..match image {
                    Some(h) => ImageNode::new(h),
                    None => ImageNode::solid_color(Color::NONE),
                }
            };
            match res.icons.get_mut(&plan.key) {
                Some(icon) => {
                    icon.material = plan.material.clone();
                    icon.generation = plan.generation;
                    icon.fade = 0.0;
                    icon.blend = plan.vis.blend;
                    if let Ok((_, mut img)) = nodes.get_mut(icon.ent) {
                        *img = node;
                    }
                }
                None => {
                    let ent = commands
                        .spawn((
                            GameEnt,
                            WorldHudEnt,
                            GlobalZIndex(WORLD_HUD_Z),
                            node_rect(x, y, icon_px, icon_px),
                            node,
                        ))
                        .id();
                    res.icons.insert(
                        plan.key,
                        IconEnt {
                            ent,
                            material: plan.material.clone(),
                            generation: plan.generation,
                            fade: 0.0,
                            blend: plan.vis.blend,
                        },
                    );
                }
            }
        }
        let Some(icon) = res.icons.get_mut(&plan.key) else {
            continue;
        };
        // Бленд — ступенькой, фейд — секундами; на экране видно произведение.
        icon.blend = plan.vis.blend;
        icon.fade = hud::fade_step(icon.fade, plan.vis.show, dt);
        let (ent, alpha) = (icon.ent, hud::icon_alpha(icon.fade, icon.blend));
        if let Ok((mut node, mut img)) = nodes.get_mut(ent) {
            set_rect(&mut node, x, y, icon_px, icon_px);
            img.color.set_alpha(alpha);
        }
        set_vis(&mut vis, ent, alpha > 0.0);
    }
    // Залежь исчезла из плана (кончилась или ушла за край экрана) — значок
    // гаснет тем же фейдом 0.5 с и только потом снимается.
    res.icons.retain(|key, icon| {
        if alive.contains(key) {
            return true;
        }
        icon.fade = hud::fade_step(icon.fade, false, dt);
        if icon.fade <= 0.0 {
            commands.entity(icon.ent).despawn();
            return false;
        }
        if let Ok((_, mut img)) = nodes.get_mut(icon.ent) {
            img.color.set_alpha(hud::icon_alpha(icon.fade, icon.blend));
        }
        true
    });
}

fn set_vis(vis: &mut Query<&mut Visibility>, ent: Entity, shown: bool) {
    if let Ok(mut v) = vis.get_mut(ent) {
        let want = if shown {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if *v != want {
            *v = want;
        }
    }
}
