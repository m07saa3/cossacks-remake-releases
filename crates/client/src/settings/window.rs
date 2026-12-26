//! Оконный размер задаётся физическими пикселями один раз на выбор.
//! В полноэкранных режимах размером управляет только платформа.
use super::{DisplayMode, VideoOptions};
use bevy::prelude::*;
use bevy::window::WindowMode;
use bevy::winit::WINIT_WINDOWS;
use std::time::{Duration, Instant};
use winit::dpi::PhysicalSize;

type Size = (u32, u32);

// Windows возвращает None из request_inner_size даже при отказе без Resized.
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(1);

#[derive(Clone, Copy)]
struct Request {
    size: Size,
    /// Только явный выбор меняет черновик после ответа ОС.
    choice: bool,
}

#[derive(Clone, Copy)]
struct Sent {
    request: Request,
    previous: Size,
    started: Instant,
}

#[derive(Default)]
pub(super) struct Control {
    initialized: bool,
    before: Option<Size>,
    pending: Option<Request>,
    sent: Option<Sent>,
    /// После выхода из fullscreen пропускаем промежуточную геометрию.
    returning: bool,
    /// На смене DPI даём winit завершить обновление кэша и клиентской области.
    scale: Option<f64>,
}

impl Control {
    pub fn enter(&mut self) {
        self.before = None;
    }

    pub fn choose(&mut self, size: Size) {
        if self.sent.is_some_and(|sent| sent.request.size == size) {
            return;
        }
        self.pending = Some(Request { size, choice: true });
        self.sent = None;
    }

    pub fn change_mode(&mut self) {
        self.pending = None;
        self.sent = None;
    }

    pub fn accept(&mut self) {
        self.before = None;
    }

    pub fn cancel(&mut self) {
        self.change_mode();
        self.pending = self.before.take().map(|size| Request {
            size,
            choice: false,
        });
    }

    pub fn waiting(&self) -> bool {
        self.pending
            .or(self.sent.map(|sent| sent.request))
            .is_some_and(|r| r.choice)
    }

    /// На UI-потоке видим реальное окно даже при совпадении запроса с кэшем
    /// Bevy. Не записываем запрос в WindowResolution одновременно с winit.
    pub fn apply(
        &mut self,
        entity: Entity,
        window: &mut Window,
        video: VideoOptions,
        open: bool,
        overridden: bool,
    ) -> Option<Size> {
        WINIT_WINDOWS.with_borrow(|windows| {
            let live = windows.get_window(entity);
            let actual = live.map_or(window.physical_size(), |w| {
                let size = w.inner_size();
                UVec2::new(size.width, size.height)
            });
            let fullscreen = live.is_some_and(|w| w.fullscreen().is_some());
            let maximized = live.is_some_and(|w| w.is_maximized());
            if let Some(live) = live {
                let scale = live.scale_factor();
                if self
                    .scale
                    .replace(scale)
                    .is_some_and(|previous| previous != scale)
                {
                    self.returning = true;
                }
            }
            let request = self.step(
                video,
                open,
                overridden,
                window.mode == WindowMode::Windowed && !fullscreen,
                actual,
                window.physical_size(),
                maximized,
            );
            match request {
                Action::Send((width, height)) => {
                    if let Some(live) = live {
                        if maximized {
                            live.set_maximized(false);
                        }
                        let _ = live.request_inner_size(PhysicalSize::new(width, height));
                    } else {
                        // Модель окна для headless-проверок, без WinitPlugin.
                        window.resolution.set_physical_resolution(width, height);
                    }
                    None
                }
                Action::Commit(size) => Some(size),
                Action::Idle => None,
            }
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn step(
        &mut self,
        video: VideoOptions,
        open: bool,
        overridden: bool,
        windowed: bool,
        actual: UVec2,
        cached: UVec2,
        maximized: bool,
    ) -> Action {
        let want_window = video.display_mode == DisplayMode::Window;
        if !self.initialized {
            self.initialized = true;
            if want_window && !overridden && self.pending.is_none() {
                self.pending = video.window_resolution.map(|size| Request {
                    size,
                    choice: false,
                });
            }
        }
        if overridden || !want_window {
            if !overridden && open && windowed && actual.min_element() > 0 {
                self.before.get_or_insert((actual.x, actual.y));
            }
            self.change_mode();
            self.returning = false;
            return Action::Idle;
        }
        if !windowed {
            self.returning = true;
            return Action::Idle;
        }
        let expired = self
            .sent
            .is_some_and(|sent| sent.started.elapsed() >= RESPONSE_TIMEOUT);
        if actual.min_element() == 0
            || (actual != cached && (self.returning || self.pending.is_none()))
        {
            if expired {
                self.sent = None;
            }
            return Action::Idle;
        }
        if self.returning {
            self.returning = false;
            return Action::Idle;
        }
        let size = (actual.x, actual.y);
        if let Some(sent) = self.sent {
            // Старая согласованная геометрия может пережить несколько кадров.
            // Новый согласованный размер завершает запрос, включая округление.
            if size == sent.previous && (size != sent.request.size || maximized) && !expired {
                return Action::Idle;
            }
            self.sent = None;
            return if sent.request.choice && sent.request.size == size && !maximized {
                Action::Commit(size)
            } else {
                Action::Idle
            };
        }
        let Some(request) = self.pending.take() else {
            return Action::Idle;
        };
        if size == request.size && !maximized {
            return if request.choice {
                Action::Commit(size)
            } else {
                Action::Idle
            };
        }
        if request.choice {
            self.before.get_or_insert(size);
        }
        self.sent = Some(Sent {
            request,
            previous: size,
            started: Instant::now(),
        });
        Action::Send(request.size)
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Action {
    Idle,
    Send(Size),
    Commit(Size),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{apply_video, from_ron, to_ron, SettingsScreen, SettingsStore};
    use bevy::window::PrimaryWindow;

    fn windowed() -> VideoOptions {
        VideoOptions {
            display_mode: DisplayMode::Window,
            ..default()
        }
    }

    #[test]
    fn requests_are_one_shot_and_wait_for_the_window_and_the_actual_size() {
        let mut state = Control::default();
        let video = windowed();
        let target = UVec2::new(2560, 1440);
        let old = UVec2::new(1173, 821);
        state.choose(target.into());
        let step = |state: &mut Control, windowed, real, cached| {
            state.step(video, true, false, windowed, real, cached, false)
        };
        assert_eq!(step(&mut state, false, target, target), Action::Idle);
        assert_eq!(step(&mut state, true, UVec2::ZERO, target), Action::Idle);
        assert_eq!(step(&mut state, true, old, target), Action::Idle);
        assert_eq!(step(&mut state, true, old, old), Action::Idle);
        assert_eq!(
            step(&mut state, true, old, old),
            Action::Send(target.into())
        );
        assert_eq!(step(&mut state, true, target, old), Action::Idle);
        assert_eq!(
            step(&mut state, true, target, target),
            Action::Commit(target.into())
        );
        state.choose(target.into());
        assert_eq!(
            step(&mut state, true, target, target),
            Action::Commit(target.into())
        );
        state.choose((1920, 1080));
        assert_eq!(
            step(&mut state, true, target, target),
            Action::Send((1920, 1080))
        );
        // Отказ или округление: исходный выбор остаётся, повторов нет.
        for size in [target, old, old] {
            assert_eq!(step(&mut state, true, size, size), Action::Idle);
        }
        assert!(!state.waiting());
        state.cancel();
        assert_eq!(
            step(&mut state, true, target, target),
            Action::Send(old.into())
        );
        assert_eq!(step(&mut state, true, old, old), Action::Idle);
    }

    #[test]
    fn delayed_response_blocks_accept_until_the_choice_can_be_saved() {
        let mut store = SettingsStore {
            video: windowed(),
            ..default()
        };
        let mut screen = SettingsScreen::default();
        screen.enter(&store, false);
        let old = UVec2::new(1173, 821);
        let target = UVec2::new(2560, 1440);
        screen.pick_resolution(Some(target.into()), 0.);
        let step = |screen: &mut SettingsScreen, size| {
            screen
                .window
                .step(windowed(), true, false, true, size, size, false)
        };
        assert_eq!(step(&mut screen, old), Action::Send(target.into()));
        for _ in 0..3 {
            assert_eq!(step(&mut screen, old), Action::Idle);
            assert!(screen.window.waiting());
            super::super::accept_and_save(&mut screen, &mut store);
            assert!(screen.open);
            assert_eq!(store.video.window_resolution, None);
        }
        let Action::Commit(size) = step(&mut screen, target) else {
            panic!("поздний ответ ОС потерян");
        };
        assert_eq!(size, target.into());
        screen.draft.video.window_resolution = Some(size);
        assert!(!screen.window.waiting());
        assert_eq!(step(&mut screen, target), Action::Idle);
        screen.accept(&mut store);
        assert_eq!(
            from_ron(&to_ron(&store).unwrap()).video.window_resolution,
            Some(size)
        );
    }

    #[test]
    fn silent_refusal_releases_accept_without_retry_or_commit() {
        let mut state = Control::default();
        let old = UVec2::new(1173, 821);
        let target = (2560, 1440);
        state.choose(target);
        let step = |state: &mut Control| state.step(windowed(), true, false, true, old, old, false);
        assert_eq!(step(&mut state), Action::Send(target));
        assert_eq!(step(&mut state), Action::Idle);
        assert!(state.waiting());
        state.sent.as_mut().unwrap().started -= RESPONSE_TIMEOUT;
        assert_eq!(step(&mut state), Action::Idle);
        assert!(!state.waiting());
        assert_eq!(step(&mut state), Action::Idle);
    }

    #[test]
    fn cached_match_is_not_an_actual_match_and_maximized_windows_restore() {
        let size = UVec2::new(2560, 1440);
        for (actual, maximized) in [(UVec2::new(1280, 720), false), (size, true)] {
            let mut state = Control::default();
            state.choose(size.into());
            assert_eq!(
                state.step(windowed(), true, false, true, actual, size, maximized),
                Action::Send(size.into())
            );
        }
    }

    fn app_with_window(store: SettingsStore, dpi: f32) -> (App, Entity) {
        let mut app = App::new();
        let window = app
            .world_mut()
            .spawn((
                Window {
                    mode: store.video.display_mode.window_mode(),
                    resolution: bevy::window::WindowResolution::new(1173, 821)
                        .with_scale_factor_override(dpi),
                    ..default()
                },
                PrimaryWindow,
            ))
            .id();
        app.insert_resource(store)
            .init_resource::<SettingsScreen>()
            .add_systems(Update, apply_video);
        (app, window)
    }

    #[test]
    fn window_size_at_four_scales_accept_cancel_restart_and_external_resize() {
        let size = (2560, 1440);
        for dpi in [1., 1.25, 1.5, 2.] {
            let store = SettingsStore {
                video: windowed(),
                ..default()
            };
            let (mut app, entity) = app_with_window(store.clone(), dpi);
            app.update();
            let mut screen = app.world_mut().resource_mut::<SettingsScreen>();
            screen.enter(&store, false);
            screen.pick_resolution(Some(size), 0.);
            app.update();
            app.update();
            let window = app.world().get::<Window>(entity).unwrap();
            assert_eq!(window.physical_size(), UVec2::from(size));
            assert_eq!(window.scale_factor(), dpi);
            assert_eq!(window.width(), 2560. / dpi);
            assert_eq!(window.height(), 1440. / dpi);
            let screen = app.world().resource::<SettingsScreen>();
            assert_eq!(screen.draft.video.window_resolution, Some(size));
            assert!(screen.resolution_confirm.is_none());
            app.world_mut()
                .resource_mut::<SettingsScreen>()
                .cancel(&store);
            app.update();
            assert_eq!(
                app.world().get::<Window>(entity).unwrap().physical_size(),
                UVec2::new(1173, 821)
            );
            let mut screen = app.world_mut().resource_mut::<SettingsScreen>();
            screen.enter(&store, false);
            screen.pick_resolution(Some(size), 1.);
            app.update();
            app.update();
            let mut saved = store.clone();
            app.world_mut()
                .resource_mut::<SettingsScreen>()
                .accept(&mut saved);
            let saved = from_ron(&to_ron(&saved).unwrap());
            assert_eq!(saved.video.window_resolution, Some(size));
            let (mut app, entity) = app_with_window(saved, dpi);
            app.update();
            assert_eq!(
                app.world().get::<Window>(entity).unwrap().physical_size(),
                UVec2::from(size)
            );
            app.world_mut()
                .get_mut::<Window>(entity)
                .unwrap()
                .resolution
                .set_physical_resolution(1680, 945);
            for _ in 0..3 {
                app.update();
                assert_eq!(
                    app.world().get::<Window>(entity).unwrap().physical_size(),
                    UVec2::new(1680, 945)
                );
            }
        }
    }

    #[test]
    fn old_profiles_keep_only_their_intended_mode() {
        let old = |mode: &str, confirmed| {
            from_ron(&format!("(video: (display_mode: {mode}, resolution: Some((2560,1440)), fullscreen_confirmed: {confirmed}))")).video
        };
        let size = Some((2560, 1440));
        assert_eq!(old("Window", false).window_resolution, size);
        assert_eq!(old("Window", false).resolution, None);
        assert_eq!(old("Window", true).resolution, size);
        assert_eq!(old("Fullscreen", false).resolution, size);
        let mut video = old("WindowedFullscreen", false);
        assert_eq!(video.resolution, None);
        video.window_resolution = size;
        let (mut app, entity) = app_with_window(SettingsStore { video, ..default() }, 1.25);
        app.world_mut()
            .get_mut::<Window>(entity)
            .unwrap()
            .resolution
            .set_physical_resolution(5120, 1440);
        app.update();
        assert_eq!(
            app.world().get::<Window>(entity).unwrap().physical_size(),
            UVec2::new(5120, 1440)
        );
    }

    #[test]
    #[ignore = "GPU и локальные материалы интерфейса"]
    fn window_video_checkboxes_offscreen() {
        use super::super::{buttons, sync, Check, SettingsClick};
        use crate::statistics::tests::{swap_target, FocusTarget};
        use bevy::{
            camera::RenderTarget,
            input::{mouse::MouseButtonInput, ButtonState},
            render::{
                render_resource::{TextureFormat, TextureUsages},
                view::screenshot::{save_to_disk, Screenshot},
            },
            ui::{IsDefaultUiCamera, UiSystems},
            window::{WindowPlugin, WindowRef},
        };
        let mut app = App::new();
        app.add_plugins(
            DefaultPlugins
                .set(WindowPlugin {
                    primary_window: None,
                    exit_condition: bevy::window::ExitCondition::DontExit,
                    ..default()
                })
                .disable::<bevy::winit::WinitPlugin>()
                .disable::<bevy::audio::AudioPlugin>(),
        );
        let game_dir = importer::find_game_dir(None).unwrap();
        crate::bitfont::insert_fonts(&mut app, Some(&game_dir));
        let mut store = SettingsStore {
            video: windowed(),
            ..default()
        };
        store.video.vsync = true;
        let mut screen = SettingsScreen::default();
        screen.enter(&store, false);
        app.insert_resource(crate::hudatlas::HudAtlasRes::load(Some(&game_dir)))
            .insert_resource(store.clone())
            .insert_resource(screen)
            .add_systems(
                PreUpdate,
                (
                    swap_target.before(UiSystems::Focus),
                    swap_target.after(UiSystems::Focus),
                ),
            )
            .add_systems(
                Update,
                (
                    sync,
                    buttons,
                    crate::widgets::checkbox_toggle,
                    apply_video,
                    crate::bitfont::rebuild,
                )
                    .chain(),
            );
        while app.plugins_state() == bevy::app::PluginsState::Adding {
            bevy::tasks::tick_global_task_pools_on_main_thread();
        }
        app.finish();
        app.cleanup();
        let world = app.world_mut();
        let window = world
            .spawn((
                Window {
                    resolution: (1280, 720).into(),
                    ..default()
                },
                PrimaryWindow,
            ))
            .id();
        let mut image = Image::new_target_texture(1280, 720, TextureFormat::Rgba8UnormSrgb, None);
        image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
        let target = world.resource_mut::<Assets<Image>>().add(image);
        world.spawn((
            Camera2d,
            IsDefaultUiCamera,
            RenderTarget::Image(target.clone().into()),
            FocusTarget(RenderTarget::Window(WindowRef::Entity(window))),
        ));
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../asset-cache/reference");
        std::fs::create_dir_all(&dir).unwrap();
        let capture = |app: &mut App, name: &str| {
            for _ in 0..30 {
                app.update();
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            app.world_mut()
                .spawn(Screenshot::image(target.clone()))
                .observe(save_to_disk(dir.join(format!("_window.ui.{name}.png"))));
            for _ in 0..20 {
                app.update();
            }
        };
        capture(&mut app, "enabled");
        let world = app.world_mut();
        let mut rows = world.query::<(
            &SettingsClick,
            &ComputedNode,
            &UiGlobalTransform,
            &crate::hint::GuiHint,
        )>();
        let mut positions = Vec::new();
        for check in [Check::ShadowEnabled, Check::Ssao, Check::Fxaa] {
            let (_, node, tf, hint) = rows
                .iter(world)
                .find(|(click, ..)| **click == SettingsClick::Check(check))
                .unwrap();
            let crate::hint::GuiHint::Explicit(label) = hint else {
                unreachable!()
            };
            assert!(node.size().x > 36.);
            let top = tf.transform_point2(-node.size() / 2.);
            println!("{label}: {top}");
            positions.push(top);
        }
        assert_eq!(positions[1] - positions[0], Vec2::new(0., 32.));
        assert_eq!(positions[2] - positions[1], Vec2::new(0., 32.));
        let cursor = positions[1] + Vec2::new(36., 10.);
        world
            .get_mut::<Window>(window)
            .unwrap()
            .set_physical_cursor_position(Some(cursor.as_dvec2()));
        app.update();
        let press = |app: &mut App, state| {
            app.world_mut().write_message(MouseButtonInput {
                window,
                state,
                button: MouseButton::Left,
            });
            app.update();
        };
        press(&mut app, ButtonState::Pressed);
        for _ in 0..4 {
            app.update();
            assert!(
                !app.world()
                    .resource::<SettingsScreen>()
                    .draft
                    .video
                    .post
                    .ssao
            );
        }
        press(&mut app, ButtonState::Released);
        capture(&mut app, "changed");
        store.video.post.dof = false;
        app.world_mut()
            .resource_mut::<SettingsScreen>()
            .enter(&store, false);
        capture(&mut app, "disabled");
        let world = app.world_mut();
        assert!(!world
            .query::<&SettingsClick>()
            .iter(world)
            .any(|click| matches!(click, SettingsClick::Check(Check::Ssao | Check::Fxaa))));
        press(&mut app, ButtonState::Pressed);
        press(&mut app, ButtonState::Released);
        assert_eq!(
            app.world().resource::<SettingsScreen>().draft.video.post,
            store.video.post
        );
    }
}
