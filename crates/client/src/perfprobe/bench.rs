//! Опциональный сценарий замера. Не синтезирует системный ввод.
//! visible — число доступных по FOW точек посадки моделей в кадре.
//! Перекрытия геометрией или HUD и частичная прозрачность пелены
//! не измеряются. Это не счётчик пикселей и не размер теневого прохода.

#[cfg(all(test, feature = "frame-series"))]
mod series;

use super::FrameProbe;
use crate::camera::{self, CamRig, HEIGHT_MAX};
use crate::fow::FowRes;
use crate::game::Game;
use crate::input::{self, FiredShortcuts, SelRes};
use crate::loading::LoadingRes;
use crate::scene::ReliefRes;
use crate::AppState;
use bevy::prelude::*;
use bevy::window::{PresentMode, PrimaryWindow, WindowMode};
use client::logic::hotkeys::Action;
use client::logic::UnitView;
use std::time::Instant;

#[derive(Clone, Copy, PartialEq)]
enum Scene {
    Static,
    Pan,
    Select,
    Battle,
}

pub(super) fn install(app: &mut App, name: &str) {
    let scene = match name.trim() {
        "static" => Scene::Static,
        "pan" => Scene::Pan,
        "select" => Scene::Select,
        "battle" => Scene::Battle,
        _ => {
            warn!("CR_PERF_SCENE={name:?}: ожидается static, pan, select или battle");
            return;
        }
    };
    {
        let mut p = app.world_mut().resource_mut::<FrameProbe>();
        if !p.on() {
            p.threshold_ms = 25.0;
            super::PROBE_ON.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        p.bench = Some(Box::new(Bench::new(scene)));
    }
    // restart идёт после mark_units и снятия заставки. В этом кадре
    // select_once ещё видит loading.shown, а restart закроет кадр до sample.
    if scene == Scene::Select {
        app.add_systems(
            Update,
            select_once
                .before(input::select_system)
                .run_if(in_state(AppState::Game)),
        );
    }
    app.add_systems(
        Update,
        drive
            .after(crate::editor::camera_start)
            .before(super::mark_camera)
            .run_if(in_state(AppState::Game)),
    )
    // Здесь уже обновлены и матрица проекции, и GlobalTransform камеры.
    .add_systems(
        Last,
        sample.before(super::end).run_if(in_state(AppState::Game)),
    );
}

pub(super) struct Bench {
    scene: Scene,
    anchor: Option<Vec2>,
    sent: bool,
    stats: Stats,
}

#[derive(Debug, PartialEq)]
struct Output {
    entity: Entity,
    size: UVec2,
    mode: WindowMode,
    present: PresentMode,
}

#[derive(Default)]
struct Stats {
    samples: u64,
    tick_first: u64,
    tick_last: u64,
    display_tick_first: u64,
    display_tick_last: u64,
    alpha_first: f32,
    output: Option<Output>,
    units: usize,
    visible: usize,
    visible_min: usize,
    visible_max: usize,
    visible_sum: u64,
    contact_ticks: u64,
    selected: usize,
    selected_max: usize,
    focus: Vec2,
    height: f32,
    distance: f32,
    probe_ms: f64,
}

impl Bench {
    pub(super) fn is_battle(&self) -> bool {
        self.scene == Scene::Battle
    }

    fn new(scene: Scene) -> Self {
        Self {
            scene,
            anchor: None,
            sent: false,
            stats: Stats::default(),
        }
    }

    pub(super) fn reset(&mut self) {
        *self = Self::new(self.scene);
    }

    pub(super) fn summary(&self, p: &FrameProbe, frame_ms: f64, p95: f32, p99: f32) {
        let s = &self.stats;
        // Не выдаём ни заставку, ни неполные данные за замер сцены.
        if p.intervals == 0 || s.samples != p.frames {
            return;
        }
        let Some(output) = &s.output else { return };
        let mode = match output.mode {
            WindowMode::Windowed => "Windowed",
            WindowMode::BorderlessFullscreen(_) => "BorderlessFullscreen",
            WindowMode::Fullscreen(..) => "Fullscreen",
        };
        let scene = match self.scene {
            Scene::Static => "static",
            Scene::Pan => "pan",
            Scene::Select => "select",
            Scene::Battle => "battle",
        };
        // mode и present читаются с компонента Bevy Window. Реальный
        // режим драйвера/композитора может отличаться.
        info!(
            concat!(
                r#"CR_PERF_SUMMARY {{"scene":"{}","frames":{},"intervals":{},"tick_first":{},"tick_last":{},"#,
                r#""display_tick_first":{},"display_tick_last":{},"#,
                r#""width":{},"height":{},"mode":"{}","present":"{:?}","#,
                r#""visible":{},"visible_min":{},"visible_max":{},"visible_avg":{:.3},"#,
                r#""selected":{},"selected_max":{},"units":{},"models":{},"unit_casters":{},"#,
                r#""camera_x":{:.3},"camera_y":{:.3},"camera_height":{:.3},"camera_distance":{:.3},"probe_ms":{:.6},"#,
                r#""contact_ticks":{},"frame_ms_raw":{},"p95_raw":{},"p99_raw":{}}}"#
            ),
            scene,
            p.frames,
            p.intervals,
            s.tick_first,
            s.tick_last,
            s.display_tick_first,
            s.display_tick_last,
            output.size.x,
            output.size.y,
            mode,
            output.present,
            s.visible,
            s.visible_min,
            s.visible_max,
            s.visible_sum as f64 / s.samples as f64,
            s.selected,
            s.selected_max,
            s.units,
            p.units, // модели из sync_unit_shadows на display_tick_last
            p.unit_casters,
            s.focus.x,
            s.focus.y,
            s.height,
            s.distance,
            s.probe_ms / s.samples as f64,
            s.contact_ticks,
            frame_ms,
            p95,
            p99
        );
    }
}

fn has_troops(game: &Game, units: &[UnitView]) -> bool {
    game.play_side().is_some_and(|side| {
        units
            .iter()
            .any(|u| u.owner == side && u.alive && !u.hidden)
    })
}

fn select_once(
    loading: Res<LoadingRes>,
    game: Res<Game>,
    mut p: ResMut<FrameProbe>,
    mut fired: ResMut<FiredShortcuts>,
) {
    if !p.open || loading.shown {
        return;
    }
    let bench = p.bench.as_mut().unwrap();
    if !bench.sent
        && game.tick.is_some()
        && has_troops(&game, &game.units)
        && has_troops(&game, &game.interp.curr)
    {
        fired.emulate(Action::SelectAll { military: false });
        bench.sent = true;
    }
}

// 80 показанных тиков на плечо, при штатных 20 Гц это 12 тайлов/с.
// От стартовой точки едем к более далёкой границе и обратно.
fn pan(anchor: Vec2, map: Vec2, ticks: u64, alpha: f32) -> Vec2 {
    let sign = if anchor.x <= map.x * 0.5 { 1.0 } else { -1.0 };
    let target = camera::clamp_focus(anchor + Vec2::X * (48.0 * sign), HEIGHT_MAX, map);
    let phase = ((ticks % 160) as f32 + alpha).rem_euclid(160.0) / 80.0;
    anchor.lerp(target, 1.0 - (phase - 1.0).abs())
}

// Нулевой снимок может прийти до появления войск. Если взять первый
// rig.focus, камера рискует остаться между армиями или зависеть от курсора.
fn army_center(game: &Game) -> Option<Vec2> {
    let side = game.play_side()?;
    let mut points = game
        .units
        .iter()
        .filter(|u| u.owner == side && u.alive && !u.hidden)
        .map(|u| Vec2::new(u.x, u.y));
    let first = points.next()?;
    let (lo, hi) = points.fold((first, first), |(lo, hi), p| (lo.min(p), hi.max(p)));
    Some(((lo + hi) * 0.5).round())
}

fn drive(
    mut p: ResMut<FrameProbe>,
    game: Res<Game>,
    mut rig: ResMut<CamRig>,
    mut camera: Query<&mut Transform, With<Camera3d>>,
) {
    if game.map_w <= 0.0 || game.map_h <= 0.0 {
        return;
    }
    let bench = p.bench.as_mut().unwrap();
    let map = Vec2::new(game.map_w, game.map_h);
    // Земля может загрузиться до Spawn. Ждём свою расстановку, даже
    // если штатная камера уже смотрит на центр пустой карты.
    if bench.anchor.is_none() && game.tick.is_some() {
        bench.anchor = if bench.is_battle() {
            Some(map * 0.5)
        } else {
            army_center(&game).map(|p| camera::clamp_focus(p, HEIGHT_MAX, map))
        };
    }
    let Some(anchor) = bench.anchor else { return };
    rig.height = HEIGHT_MAX;
    rig.cancel_glide();
    let s = &bench.stats;
    rig.focus = if bench.scene == Scene::Pan && s.samples > 0 {
        // Первый кадр всегда в центре отряда, независимо от тиков прогрева.
        let ticks = game
            .craters
            .display_tick()
            .saturating_sub(s.display_tick_first);
        pan(anchor, map, ticks, game.alpha - s.alpha_first)
    } else {
        anchor
    };
    // Камера уже обработала клавиатуру и скролл у края окна. Возвращаем
    // и rig для теней, и позу камеры для кадра, как в camera::rig.
    if let Ok(mut tf) = camera.single_mut() {
        let target = Vec3::new(rig.focus.x, 0.0, rig.focus.y);
        let eye = target + Vec3::new(0.0, rig.height, camera::ground_offset(rig.height));
        *tf = Transform::from_translation(eye).looking_at(target, Vec3::Y);
    }
}

#[cfg(test)]
fn visible_units(game: &Game, fow: &FowRes, relief: &ReliefRes, clip: Mat4) -> usize {
    projected(game, fow, relief, clip, false).0
}

// Учитываем только состоявшиеся удары, без штрафов cooldown и смены поколения слота.
// Проверка идёт в уже имеющемся обходе, один раз на смену показанного тика.
fn projected(
    game: &Game,
    fow: &FowRes,
    relief: &ReliefRes,
    clip: Mat4,
    check_contact: bool,
) -> (usize, bool) {
    let mut count = 0;
    let mut sides = [false; 2];
    let mut strike = false;
    for (i, unit) in game.interp.curr.iter().enumerate() {
        // Ровно та же выборка живых, не скрытых внутри здания слотов
        // и та же постановка на землю, что в scene::sync_units.
        let Some((x, y)) = game.interp.pos(i, game.alpha) else {
            continue;
        };
        let pos = clip * Vec4::new(x, relief.y(x, y), y, 1.0);
        // world_to_viewport без пересчёта инверсии для каждого слота.
        if pos.w > 0.0
            && pos.x.abs() <= pos.w
            && pos.y.abs() <= pos.w
            && pos.z >= 0.0
            && pos.z <= pos.w
            && fow.shows(unit.owner, x, y)
        {
            count += 1;
            if check_contact && unit.owner < 2 {
                sides[unit.owner as usize] = true;
                strike |= game
                    .interp
                    .prev
                    .get(i)
                    .is_some_and(|old| old.id == unit.id && old.strike_seq != unit.strike_seq);
            }
        }
    }
    (count, count >= 200 && sides == [true, true] && strike)
}

#[allow(clippy::too_many_arguments)] // только чтение кадра и запись зонда
fn sample(
    mut p: ResMut<FrameProbe>,
    loading: Res<LoadingRes>,
    game: Res<Game>,
    fow: Res<FowRes>,
    relief: Res<ReliefRes>,
    sel: Res<SelRes>,
    rig: Res<CamRig>,
    camera: Query<(&Camera, &GlobalTransform), With<Camera3d>>,
    window: Query<(Entity, &Window), With<PrimaryWindow>>,
) {
    if !p.open || loading.shown {
        return;
    }
    let start = Instant::now();
    let bench = p.bench.as_ref().unwrap();
    let view = (camera.single(), window.single(), game.tick);
    // Снимок для ввода может опережать отображение, а select_once идёт
    // до pump. До первого полного кадра исключаем и кадр, и интервал до
    // следующего First. После старта ничего не фильтруем, даже пустой кадр.
    if bench.stats.samples == 0
        && (bench.anchor.is_none()
            || !matches!(view, (Ok(_), Ok(_), Some(_)))
            || (bench.scene == Scene::Select && !bench.sent)
            || (bench.is_battle() && game.craters.display_tick() < 1250)
            || !has_troops(&game, &game.interp.curr))
    {
        p.open = false;
        p.prev_begin = None;
        return;
    }
    let (Ok((cam, tf)), Ok((entity, window)), Some(tick)) = view else {
        return;
    };
    let clip = cam.clip_from_view() * Mat4::from(tf.affine().inverse());
    let battle = bench.is_battle();
    let s = &mut p.bench.as_mut().unwrap().stats;
    let output = Output {
        entity,
        size: window.physical_size(),
        mode: window.mode,
        present: window.present_mode,
    };
    // game.units относится к снимку мира для HUD, который может опережать
    // interp.curr. Скрытые в зданиях юниты тоже живы.
    if s.samples == 0 || s.tick_last != tick {
        s.units = game.units.iter().filter(|unit| unit.alive).count();
    }
    let (count, contact) = projected(
        &game,
        &fow,
        &relief,
        clip,
        battle && game.craters.display_tick() > s.display_tick_last,
    );
    s.visible = count;
    s.contact_ticks += u64::from(contact);
    if s.samples == 0 {
        s.output = Some(output);
        s.tick_first = tick;
        s.display_tick_first = game.craters.display_tick();
        s.alpha_first = game.alpha;
        s.visible_min = s.visible;
    } else {
        // Даже однокадровая смена окна делает всю серию несопоставимой.
        if s.output.as_ref().is_some_and(|first| *first != output) {
            warn!(
                "CR_PERF: окно изменилось с {:?} на {output:?}, серия отклонена",
                s.output
            );
            s.output = None;
        }
        s.distance += s.focus.distance(rig.focus);
    }
    s.samples += 1;
    s.tick_last = tick;
    s.display_tick_last = game.craters.display_tick();
    s.visible_min = s.visible_min.min(s.visible);
    s.visible_max = s.visible_max.max(s.visible);
    s.visible_sum += s.visible as u64;
    s.selected = sel.current.len();
    s.selected_max = s.selected_max.max(s.selected);
    s.focus = rig.focus;
    s.height = rig.height;
    s.probe_ms += start.elapsed().as_secs_f64() * 1000.0;
}

#[cfg(test)]
mod tests;
