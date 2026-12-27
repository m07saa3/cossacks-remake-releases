use bevy::{
    ecs::system::NonSendMarker,
    prelude::*,
    window::{PrimaryWindow, RawHandleWrapper, WindowMode},
};
#[cfg(any(windows, test))]
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Access {
    #[default]
    Denied,
    #[cfg(any(windows, test))]
    Unknown,
    Covered,
    Clear,
}

/// Точка для ввода, край для прокрутки и всё окно для захвата.
#[derive(Resource, Default)]
pub struct PointerAvailability {
    access: Access,
    physical: Option<Vec2>,
    #[cfg(windows)]
    awaiting_motion: bool,
    #[cfg(windows)]
    cache: Option<OverlapCache>,
}

impl PointerAvailability {
    pub fn allowed(&self) -> bool {
        self.access != Access::Denied
    }

    pub fn confinement_allowed(&self) -> bool {
        self.access == Access::Clear
    }

    pub fn edge_position(&self, window: &Window) -> Option<Vec2> {
        let borderless = matches!(window.mode, WindowMode::BorderlessFullscreen(_));
        if self.confinement_allowed() || (borderless && self.access == Access::Covered) {
            // На Windows используем свежую точку GetCursorPos. Bevy остаётся
            // источником для остальных платформ и подставных окон в тестах.
            self.physical.or_else(|| window.physical_cursor_position())
        } else {
            None
        }
    }

    #[cfg(test)]
    pub(crate) fn fake(allowed: bool) -> Self {
        Self::fake_visibility(allowed, allowed)
    }

    #[cfg(test)]
    pub(crate) fn fake_visibility(allowed: bool, unobstructed: bool) -> Self {
        Self {
            access: if !allowed {
                Access::Denied
            } else if unobstructed {
                Access::Clear
            } else {
                Access::Covered
            },
            ..default()
        }
    }

    pub fn invalidate(&mut self) {
        self.access = Access::Denied;
        self.physical = None;
        #[cfg(windows)]
        {
            self.cache = None;
            self.awaiting_motion = true;
        }
    }

    #[cfg(windows)]
    fn geometry_ready(&mut self, key: CacheKey, size: UVec2, moved: bool) -> bool {
        if key.client.size() != size {
            self.invalidate();
            return false;
        }
        // При переходе между режимами и после рассинхронизации размеров
        // старое положение Bevy нельзя считать новым движением.
        if self.cache.as_ref().is_some_and(|c| {
            c.key.hwnd != key.hwnd || c.key.mode != key.mode || c.key.client.size() != size
        }) {
            self.awaiting_motion = true;
        }
        self.awaiting_motion &= !moved;
        !self.awaiting_motion
    }
}

#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ScreenRect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[cfg(any(windows, test))]
impl ScreenRect {
    fn valid(self) -> bool {
        self.left < self.right && self.top < self.bottom
    }

    fn inverted(self) -> bool {
        self.left > self.right || self.top > self.bottom
    }

    fn overlaps(self, other: Self) -> bool {
        self.left < other.right
            && other.left < self.right
            && self.top < other.bottom
            && other.top < self.bottom
    }

    fn contains(self, x: i32, y: i32) -> bool {
        self.left <= x && x < self.right && self.top <= y && y < self.bottom
    }

    fn size(self) -> UVec2 {
        UVec2::new(
            self.right.abs_diff(self.left),
            self.bottom.abs_diff(self.top),
        )
    }
}

#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WindowSnapshot {
    Ignored,
    Visible(ScreenRect),
    Unknown,
}

#[cfg(any(windows, test))]
const MAX_ABOVE: usize = 256;

#[cfg(any(windows, test))]
#[derive(Debug, Default, PartialEq, Eq)]
struct Occlusion {
    covers: Vec<ScreenRect>,
    complete: bool,
}

/// Проверяется только цепочка окон выше нашего top-level HWND.
#[cfg(any(windows, test))]
fn scan_above(
    primary: usize,
    client: ScreenRect,
    mut previous: impl FnMut(usize) -> Result<Option<usize>, ()>,
    mut snapshot: impl FnMut(usize) -> WindowSnapshot,
) -> Occlusion {
    let mut seen = [0; MAX_ABOVE];
    let mut current = primary;
    let mut result = Occlusion::default();
    for i in 0..MAX_ABOVE {
        let next = match previous(current) {
            Ok(Some(next)) => next,
            Ok(None) => {
                result.complete = true;
                return result;
            }
            Err(()) => return result,
        };
        if next == primary || seen[..i].contains(&next) {
            return result;
        }
        seen[i] = next;
        match snapshot(next) {
            WindowSnapshot::Ignored => {}
            WindowSnapshot::Visible(bounds) if bounds.valid() => {
                if client.overlaps(bounds) {
                    result.covers.push(bounds);
                }
            }
            _ => return result,
        }
        current = next;
    }
    // Неопределённый хвост цепочки — до следующего измерения не захватываем.
    result
}

#[cfg(any(windows, test))]
#[derive(Clone, Copy, PartialEq)]
struct CacheKey {
    hwnd: usize,
    client: ScreenRect,
    scale: f32,
    mode: WindowMode,
}

#[cfg(any(windows, test))]
struct OverlapCache {
    key: CacheKey,
    until: Instant,
    occlusion: Occlusion,
}

#[cfg(any(windows, test))]
fn cached_overlap(
    cache: &mut Option<OverlapCache>,
    key: CacheKey,
    now: Instant,
    scan: impl FnOnce() -> Occlusion,
) -> &Occlusion {
    if !cache
        .as_ref()
        .is_some_and(|c| c.key == key && now < c.until)
    {
        *cache = Some(OverlapCache {
            key,
            until: now + Duration::from_millis(75),
            occlusion: scan(),
        });
    }
    &cache.as_ref().unwrap().occlusion
}

#[cfg(any(windows, test))]
fn assess_point(
    window: &Window,
    client: ScreenRect,
    point: IVec2,
    self_root: bool,
    occlusion: &Occlusion,
) -> (Access, Option<Vec2>) {
    if !window.focused
        || !self_root
        || !client.contains(point.x, point.y)
        || client.size() != window.physical_size()
        || window.physical_cursor_position().is_none()
    {
        return (Access::Denied, None);
    }
    if occlusion
        .covers
        .iter()
        .any(|r| r.contains(point.x, point.y))
    {
        return (Access::Denied, None);
    }
    let access = if !occlusion.complete {
        Access::Unknown
    } else if occlusion.covers.is_empty() {
        Access::Clear
    } else {
        Access::Covered
    };
    let local = Vec2::new(
        point.x.abs_diff(client.left) as f32,
        point.y.abs_diff(client.top) as f32,
    );
    (access, Some(local))
}

pub fn update(
    _main_thread: NonSendMarker,
    windows: Query<(Entity, &Window, Option<&RawHandleWrapper>), With<PrimaryWindow>>,
    mut movements: MessageReader<bevy::window::CursorMoved>,
    mut pointer: ResMut<PointerAvailability>,
) {
    let Ok((entity, window, raw)) = windows.single() else {
        movements.clear();
        pointer.invalidate();
        return;
    };
    let moved = movements.read().any(|event| event.window == entity);
    movements.clear();
    #[cfg(windows)]
    {
        native::availability(window, raw, moved, &mut pointer);
    }
    #[cfg(not(windows))]
    {
        let _ = (raw, moved);
        pointer.access = if window.focused && window.physical_cursor_position().is_some() {
            Access::Clear
        } else {
            Access::Denied
        };
        pointer.physical = None;
    }
}

#[cfg(windows)]
mod native {
    use super::*;
    use raw_window_handle::RawWindowHandle;
    use std::mem::size_of;
    use windows_sys::Win32::{
        Foundation::{GetLastError, SetLastError, HWND, POINT, RECT},
        Graphics::{
            Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS},
            Gdi::ClientToScreen,
        },
        UI::WindowsAndMessaging::*,
    };

    fn screen_rect(rect: RECT) -> ScreenRect {
        ScreenRect {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        }
    }

    unsafe fn client_rect(hwnd: HWND) -> Option<ScreenRect> {
        let mut rect = RECT::default();
        if unsafe { GetClientRect(hwnd, &mut rect) } == 0 {
            return None;
        }
        let mut start = POINT {
            x: rect.left,
            y: rect.top,
        };
        let mut end = POINT {
            x: rect.right,
            y: rect.bottom,
        };
        if unsafe { ClientToScreen(hwnd, &mut start) } == 0
            || unsafe { ClientToScreen(hwnd, &mut end) } == 0
        {
            return None;
        }
        let rect = ScreenRect {
            left: start.x,
            top: start.y,
            right: end.x,
            bottom: end.y,
        };
        rect.valid().then_some(rect)
    }

    unsafe fn dwm_attribute<T>(hwnd: HWND, attribute: u32, value: &mut T) -> bool {
        unsafe {
            DwmGetWindowAttribute(
                hwnd,
                attribute,
                (value as *mut T).cast(),
                size_of::<T>() as u32,
            ) >= 0
        }
    }

    fn frame(
        style: u32,
        alpha: Option<u8>,
        dwm: impl FnOnce() -> Option<ScreenRect>,
        fallback: impl FnOnce() -> Option<ScreenRect>,
    ) -> WindowSnapshot {
        if style & WS_EX_LAYERED != 0 && (style & WS_EX_TRANSPARENT != 0 || alpha == Some(0)) {
            return WindowSnapshot::Ignored;
        }
        // DWM может успешно вернуть пустую рамку для видимого HWND.
        // Только GetWindowRect подтверждает, что окно не занимает пикселей.
        match dwm() {
            Some(bounds) if bounds.valid() => return WindowSnapshot::Visible(bounds),
            Some(bounds) if bounds.inverted() => return WindowSnapshot::Unknown,
            _ => {}
        }
        match fallback() {
            Some(bounds) if bounds.valid() => WindowSnapshot::Visible(bounds),
            Some(bounds) if !bounds.inverted() => WindowSnapshot::Ignored,
            _ => WindowSnapshot::Unknown,
        }
    }

    unsafe fn snapshot(hwnd: HWND) -> WindowSnapshot {
        if unsafe { IsWindow(hwnd) } == 0 {
            return WindowSnapshot::Unknown;
        }
        if unsafe { IsWindowVisible(hwnd) } == 0 || unsafe { IsIconic(hwnd) } != 0 {
            return WindowSnapshot::Ignored;
        }
        let mut cloaked = 0u32;
        if !unsafe { dwm_attribute(hwnd, DWMWA_CLOAKED as u32, &mut cloaked) } {
            return WindowSnapshot::Unknown;
        }
        if cloaked != 0 {
            return WindowSnapshot::Ignored;
        }
        unsafe { SetLastError(0) };
        let style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
        if style == 0 && unsafe { GetLastError() } != 0 {
            return WindowSnapshot::Unknown;
        }
        let alpha = if style & WS_EX_LAYERED != 0 && style & WS_EX_TRANSPARENT == 0 {
            let mut alpha = 255;
            let mut flags = 0;
            let known = unsafe {
                GetLayeredWindowAttributes(hwnd, std::ptr::null_mut(), &mut alpha, &mut flags)
            } != 0
                && flags & LWA_ALPHA != 0;
            known.then_some(alpha)
        } else {
            None
        };
        // Winit использует Per-Monitor DPI awareness. ClientToScreen и
        // GetWindowRect в его UI-thread используют экранные физические px.
        frame(
            style,
            alpha,
            || {
                let mut bounds = RECT::default();
                unsafe { dwm_attribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS as u32, &mut bounds) }
                    .then(|| screen_rect(bounds))
            },
            || {
                let mut bounds = RECT::default();
                (unsafe { GetWindowRect(hwnd, &mut bounds) } != 0).then(|| screen_rect(bounds))
            },
        )
    }

    #[test]
    fn pointer_occlusion_transparency_and_dwm_fallback() {
        let ignored = || panic!("не нужен прямоугольник");
        assert_eq!(
            frame(WS_EX_LAYERED | WS_EX_TRANSPARENT, None, ignored, ignored),
            WindowSnapshot::Ignored
        );
        assert_eq!(
            frame(WS_EX_LAYERED, Some(0), ignored, ignored),
            WindowSnapshot::Ignored
        );
        let rect = ScreenRect {
            left: -5120,
            top: 100,
            right: -5100,
            bottom: 120,
        };
        assert_eq!(
            frame(WS_EX_LAYERED, None, || Some(rect), ignored),
            WindowSnapshot::Visible(rect)
        );
        assert_eq!(
            frame(0, None, || None, || Some(rect)),
            WindowSnapshot::Visible(rect)
        );
        assert_eq!(frame(0, None, || None, || None), WindowSnapshot::Unknown);
    }

    #[test]
    fn pointer_occlusion_empty_dwm_requires_confirmed_window_bounds() {
        let empty = screen_rect(RECT::default());
        let client = ScreenRect {
            left: -5120,
            top: 100,
            right: 0,
            bottom: 1540,
        };
        let cover = ScreenRect {
            right: -5100,
            bottom: 120,
            ..client
        };
        let inverted = ScreenRect {
            right: client.left - 1,
            ..client
        };
        let scan = |fallback| {
            scan_above(
                1,
                client,
                |id| Ok((id == 1).then_some(2)),
                |_| frame(0, None, || Some(empty), || fallback),
            )
        };
        let clear = scan(Some(empty));
        assert!(clear.complete && clear.covers.is_empty());
        let blocked = scan(Some(cover));
        assert!(blocked.complete);
        assert_eq!(blocked.covers, [cover]);
        assert!(!scan(None).complete);
        assert!(!scan(Some(inverted)).complete);
        assert_eq!(
            frame(0, None, || Some(inverted), || Some(cover)),
            WindowSnapshot::Unknown
        );
        for zero in [
            ScreenRect {
                right: cover.left,
                ..cover
            },
            ScreenRect {
                bottom: cover.top,
                ..cover
            },
        ] {
            assert_eq!(
                frame(0, None, || Some(zero), || Some(cover)),
                WindowSnapshot::Visible(cover)
            );
            assert_eq!(
                frame(0, None, || Some(empty), || Some(zero)),
                WindowSnapshot::Ignored
            );
        }
        let mut window = Window {
            resolution: (5120, 1440).into(),
            ..default()
        };
        window.set_cursor_position(Some(Vec2::ZERO));
        for mode in [
            WindowMode::Windowed,
            WindowMode::BorderlessFullscreen(bevy::window::MonitorSelection::Current),
        ] {
            window.mode = mode;
            for point in [IVec2::new(-5120, 100), IVec2::new(-1, 100)] {
                let (access, physical) = assess_point(&window, client, point, true, &clear);
                let pointer = PointerAvailability {
                    access,
                    physical,
                    ..default()
                };
                assert!(pointer.confinement_allowed());
                assert_eq!(
                    pointer.edge_position(&window),
                    Some(Vec2::new((point.x - client.left) as f32, 0.))
                );
                assert!(
                    assess_point(&window, client, point, true, &scan(None)).0 == Access::Unknown
                );
                window.focused = false;
                assert!(assess_point(&window, client, point, true, &clear).0 == Access::Denied);
                window.focused = true;
            }
            assert!(
                assess_point(&window, client, IVec2::new(-5120, 100), true, &blocked).0
                    == Access::Denied
            );
        }
    }

    pub(super) fn availability(
        window: &Window,
        raw: Option<&RawHandleWrapper>,
        moved: bool,
        pointer: &mut PointerAvailability,
    ) {
        // RawHandleWrapper удерживает окно; update выполняется на UI-thread.
        let Some(RawWindowHandle::Win32(handle)) = raw.map(RawHandleWrapper::get_window_handle)
        else {
            pointer.invalidate();
            return;
        };
        let hwnd = handle.hwnd.get() as HWND;
        let geometry = unsafe {
            if window.focused
                && GetForegroundWindow() == hwnd
                && IsWindowVisible(hwnd) != 0
                && IsIconic(hwnd) == 0
            {
                client_rect(hwnd)
            } else {
                None
            }
        };
        let Some(client) = geometry else {
            pointer.invalidate();
            return;
        };
        let key = CacheKey {
            hwnd: hwnd as usize,
            client,
            scale: window.scale_factor(),
            mode: window.mode,
        };
        if !pointer.geometry_ready(key, window.physical_size(), moved) {
            pointer.access = Access::Denied;
            pointer.physical = None;
            return;
        }
        let overlap = cached_overlap(&mut pointer.cache, key, Instant::now(), || {
            scan_above(
                hwnd as usize,
                client,
                |current| unsafe {
                    SetLastError(0);
                    let next = GetWindow(current as HWND, GW_HWNDPREV);
                    if !next.is_null() {
                        Ok(Some(next as usize))
                    } else if GetLastError() == 0 {
                        Ok(None)
                    } else {
                        Err(())
                    }
                },
                |next| unsafe { snapshot(next as HWND) },
            )
        });
        let mut point = POINT::default();
        let self_root = unsafe {
            GetCursorPos(&mut point) != 0
                && client.contains(point.x, point.y)
                && GetAncestor(WindowFromPoint(point), GA_ROOT) == hwnd
        };
        (pointer.access, pointer.physical) = assess_point(
            window,
            client,
            IVec2::new(point.x, point.y),
            self_root,
            overlap,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLEAR: Occlusion = Occlusion {
        covers: Vec::new(),
        complete: true,
    };
    const UNKNOWN: Occlusion = Occlusion {
        covers: Vec::new(),
        complete: false,
    };
    fn covered() -> Occlusion {
        Occlusion {
            covers: vec![COVER],
            complete: true,
        }
    }

    const CLIENT: ScreenRect = ScreenRect {
        left: -1600,
        top: 100,
        right: -400,
        bottom: 1000,
    };
    const COVER: ScreenRect = ScreenRect {
        left: -500,
        top: 100,
        right: -300,
        bottom: 300,
    };
    const OUTSIDE: ScreenRect = ScreenRect {
        left: -400,
        top: 100,
        right: -300,
        bottom: 300,
    };

    #[test]
    fn pointer_occlusion_checks_entire_client_in_signed_physical_pixels() {
        assert!(CLIENT.contains(-1599, 500));
        assert!(!CLIENT.contains(-400, 500));
        assert!(!COVER.contains(-1599, 500));
        let scan = |bounds| {
            scan_above(
                1,
                CLIENT,
                |id| Ok((id < 3).then_some(id + 1)),
                |id| {
                    if id == 2 {
                        WindowSnapshot::Ignored
                    } else {
                        WindowSnapshot::Visible(bounds)
                    }
                },
            )
        };
        assert_eq!(scan(COVER), covered());
        assert_eq!(scan(OUTSIDE), CLEAR);
        assert_eq!(
            scan_above(1, CLIENT, |_| Ok(None), |_| panic!("окно за primary")),
            CLEAR
        );
    }

    #[test]
    fn pointer_occlusion_uncertain_chain_is_blocked() {
        let ignored = |_| WindowSnapshot::Ignored;
        assert_eq!(scan_above(1, CLIENT, |_| Ok(Some(2)), ignored), UNKNOWN);
        assert_eq!(
            scan_above(1, CLIENT, |id| Ok(Some(id + 1)), ignored),
            UNKNOWN
        );
        assert_eq!(scan_above(1, CLIENT, |_| Err(()), ignored), UNKNOWN);
        // Первое пересечение не доказывает, что остальная цепочка известна.
        assert_eq!(
            scan_above(
                1,
                CLIENT,
                |id| Ok(Some(id + 1)),
                |id| {
                    if id == 2 {
                        WindowSnapshot::Visible(COVER)
                    } else {
                        WindowSnapshot::Unknown
                    }
                }
            ),
            Occlusion {
                covers: vec![COVER],
                complete: false
            }
        );
    }

    #[test]
    fn pointer_occlusion_cache_refreshes_on_geometry_dpi_mode_and_time() {
        let key = CacheKey {
            hwnd: 1,
            client: CLIENT,
            scale: 1.25,
            mode: WindowMode::Windowed,
        };
        let now = Instant::now();
        let mut cache = None;
        let cover = || covered();
        assert_eq!(cached_overlap(&mut cache, key, now, cover), &cover());
        assert_eq!(
            cached_overlap(&mut cache, key, now + Duration::from_millis(74), || panic!(
                "cache"
            )),
            &cover()
        );
        assert_eq!(
            cached_overlap(&mut cache, key, now + Duration::from_millis(75), || {
                UNKNOWN
            }),
            &UNKNOWN
        );
        for changed in [
            CacheKey { scale: 1.5, ..key },
            CacheKey {
                client: COVER,
                ..key
            },
            CacheKey { hwnd: 2, ..key },
            CacheKey {
                mode: WindowMode::BorderlessFullscreen(bevy::window::MonitorSelection::Current),
                ..key
            },
        ] {
            assert_eq!(cached_overlap(&mut cache, changed, now, || CLEAR), &CLEAR);
            assert_eq!(cached_overlap(&mut cache, key, now, cover), &cover());
        }
    }

    #[cfg(windows)]
    #[test]
    fn pointer_occlusion_transition_requires_matching_size_and_fresh_motion() {
        let mut p = PointerAvailability::default();
        let windowed = CacheKey {
            hwnd: 1,
            client: CLIENT,
            scale: 1.25,
            mode: WindowMode::Windowed,
        };
        let full = CacheKey {
            client: ScreenRect {
                left: -5120,
                top: 100,
                right: 0,
                bottom: 1540,
            },
            mode: WindowMode::BorderlessFullscreen(bevy::window::MonitorSelection::Current),
            ..windowed
        };
        for (old, new) in [(windowed, full), (full, windowed)] {
            cached_overlap(&mut p.cache, old, Instant::now(), || CLEAR);
            assert!(!p.geometry_ready(new, old.client.size(), true));
            assert!(p.cache.is_none());
            assert!(!p.geometry_ready(new, new.client.size(), false));
            assert!(p.geometry_ready(new, new.client.size(), true));
            cached_overlap(&mut p.cache, new, Instant::now(), || CLEAR);
            assert!(p.geometry_ready(new, new.client.size(), false));
            p.invalidate();
            assert!(!p.geometry_ready(new, new.client.size(), false));
            assert!(p.geometry_ready(new, new.client.size(), true));
        }
    }

    #[test]
    fn pointer_occlusion_borderless_checks_live_point_and_size() {
        let client = ScreenRect {
            left: -5120,
            top: 100,
            right: 0,
            bottom: 1540,
        };
        let mut window = Window {
            mode: WindowMode::BorderlessFullscreen(bevy::window::MonitorSelection::Current),
            resolution: (5120, 1440).into(),
            ..default()
        };
        // Позиция Bevy подтверждает движение, координаты для края берём у ОС.
        window.set_cursor_position(Some(Vec2::new(2559., 720.)));
        let sample = |window: &Window, x, y, root, occlusion: &Occlusion| {
            let (access, physical) =
                assess_point(window, client, IVec2::new(x, y), root, occlusion);
            PointerAvailability {
                access,
                physical,
                #[cfg(windows)]
                awaiting_motion: false,
                #[cfg(windows)]
                cache: None,
            }
        };
        let last =
            |window: &Window, occlusion: &Occlusion| sample(window, -1, 1539, true, occlusion);
        let covered = covered();
        let incomplete = Occlusion {
            covers: vec![COVER],
            complete: false,
        };
        assert!(!sample(&window, -500, 100, true, &incomplete).allowed());
        assert_eq!(last(&window, &incomplete).edge_position(&window), None);
        let p = last(&window, &covered);
        assert!(p.allowed());
        assert!(!p.confinement_allowed());
        assert_eq!(p.edge_position(&window), Some(Vec2::new(5119., 1439.)));
        assert!(last(&window, &CLEAR).confinement_allowed());
        let unknown = last(&window, &UNKNOWN);
        assert!(unknown.allowed());
        assert!(!unknown.confinement_allowed());
        assert_eq!(unknown.edge_position(&window), None);
        for (x, y, root) in [
            (-1, 1539, false),
            (0, 1539, true),
            (-1, 1540, true),
            (-500, 100, true),
        ] {
            let p = sample(&window, x, y, root, &covered);
            assert!(!p.allowed());
            assert!(!p.confinement_allowed());
            assert_eq!(p.edge_position(&window), None);
        }
        window.mode = WindowMode::Windowed;
        assert_eq!(last(&window, &covered).edge_position(&window), None);
        window.focused = false;
        assert!(!last(&window, &CLEAR).allowed());
        window.focused = true;
        for width in [0, 2560] {
            window.resolution.set_physical_resolution(width, 1440);
            assert!(!last(&window, &CLEAR).allowed());
        }
        window.set_cursor_position(None);
        window.resolution.set_physical_resolution(5120, 1440);
        assert!(!last(&window, &CLEAR).allowed());
        window.set_cursor_position(Some(Vec2::new(5119., 1439.)));
        assert!(last(&window, &CLEAR).allowed());
    }
}
