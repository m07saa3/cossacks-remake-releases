use bevy::{
    ecs::system::NonSendMarker,
    prelude::*,
    window::{PrimaryWindow, RawHandleWrapper, WindowMode},
};
use std::time::{Duration, Instant};

/// Доступность точки указателя для взаимодействия и всего окна для clip/edge-scroll.
#[derive(Resource, Default)]
pub struct PointerAvailability {
    allowed: bool,
    unobstructed: bool,
    #[cfg(windows)]
    cache: Option<OverlapCache>,
}

impl PointerAvailability {
    pub fn allowed(&self) -> bool {
        self.allowed
    }

    pub fn confinement_allowed(&self) -> bool {
        self.allowed && self.unobstructed
    }

    #[cfg(test)]
    pub(crate) fn fake(allowed: bool) -> Self {
        Self::fake_visibility(allowed, allowed)
    }

    #[cfg(test)]
    pub(crate) fn fake_visibility(allowed: bool, unobstructed: bool) -> Self {
        Self {
            allowed,
            unobstructed,
            ..default()
        }
    }

    pub fn invalidate(&mut self) {
        self.allowed = false;
        self.unobstructed = false;
        #[cfg(windows)]
        {
            self.cache = None;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ScreenRect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

impl ScreenRect {
    fn valid(self) -> bool {
        self.left < self.right && self.top < self.bottom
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
}

#[derive(Clone, Copy)]
enum WindowSnapshot {
    Ignored,
    Visible(ScreenRect),
    Unknown,
}

const MAX_ABOVE: usize = 256;

/// Проверяется только цепочка окон выше нашего top-level HWND.
fn above_overlaps(
    primary: usize,
    client: ScreenRect,
    mut previous: impl FnMut(usize) -> Result<Option<usize>, ()>,
    mut snapshot: impl FnMut(usize) -> WindowSnapshot,
) -> bool {
    let mut seen = [0; MAX_ABOVE];
    let mut current = primary;
    for i in 0..MAX_ABOVE {
        let next = match previous(current) {
            Ok(Some(next)) => next,
            Ok(None) => return false,
            Err(()) => return true,
        };
        if next == primary || seen[..i].contains(&next) {
            return true;
        }
        seen[i] = next;
        match snapshot(next) {
            WindowSnapshot::Ignored => {}
            WindowSnapshot::Visible(bounds) if bounds.valid() => {
                if client.overlaps(bounds) {
                    return true;
                }
            }
            _ => return true,
        }
        current = next;
    }
    // Неопределённый хвост цепочки — до следующего измерения не захватываем.
    true
}

#[derive(Clone, Copy, PartialEq)]
struct CacheKey {
    hwnd: usize,
    client: ScreenRect,
    scale: f32,
    mode: WindowMode,
}

struct OverlapCache {
    key: CacheKey,
    until: Instant,
    blocked: bool,
}

fn cached_overlap(
    cache: &mut Option<OverlapCache>,
    key: CacheKey,
    now: Instant,
    scan: impl FnOnce() -> bool,
) -> bool {
    if let Some(cached) = cache.as_ref().filter(|c| c.key == key && now < c.until) {
        return cached.blocked;
    }
    let blocked = scan();
    *cache = Some(OverlapCache {
        key,
        until: now + Duration::from_millis(75),
        blocked,
    });
    blocked
}

pub fn update(
    _main_thread: NonSendMarker,
    windows: Query<(&Window, Option<&RawHandleWrapper>), With<PrimaryWindow>>,
    mut pointer: ResMut<PointerAvailability>,
) {
    let Ok((window, raw)) = windows.single() else {
        pointer.invalidate();
        return;
    };
    #[cfg(windows)]
    {
        let (allowed, unobstructed) = native::availability(window, raw, &mut pointer.cache);
        pointer.allowed = allowed;
        pointer.unobstructed = unobstructed;
    }
    #[cfg(not(windows))]
    {
        let _ = raw;
        pointer.allowed = window.focused && window.cursor_position().is_some();
        pointer.unobstructed = pointer.allowed;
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
        if style & WS_EX_LAYERED != 0 {
            if style & WS_EX_TRANSPARENT != 0 {
                return WindowSnapshot::Ignored;
            }
            let mut alpha = 255;
            let mut flags = 0;
            if unsafe {
                GetLayeredWindowAttributes(hwnd, std::ptr::null_mut(), &mut alpha, &mut flags)
            } != 0
                && flags & LWA_ALPHA != 0
                && alpha == 0
            {
                return WindowSnapshot::Ignored;
            }
        }
        let mut bounds = RECT::default();
        // Winit использует Per-Monitor DPI awareness. ClientToScreen и
        // GetWindowRect в его UI-thread используют экранные физические px.
        if !unsafe { dwm_attribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS as u32, &mut bounds) }
            && unsafe { GetWindowRect(hwnd, &mut bounds) } == 0
        {
            return WindowSnapshot::Unknown;
        }
        WindowSnapshot::Visible(screen_rect(bounds))
    }

    pub(super) fn availability(
        window: &Window,
        raw: Option<&RawHandleWrapper>,
        cache: &mut Option<OverlapCache>,
    ) -> (bool, bool) {
        // RawHandleWrapper удерживает окно; update выполняется на UI-thread.
        let Some(RawWindowHandle::Win32(handle)) = raw.map(RawHandleWrapper::get_window_handle)
        else {
            *cache = None;
            return (false, false);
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
            *cache = None;
            return (false, false);
        };
        let key = CacheKey {
            hwnd: hwnd as usize,
            client,
            scale: window.scale_factor(),
            mode: window.mode,
        };
        let overlap = cached_overlap(cache, key, Instant::now(), || {
            above_overlaps(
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
        let inside = unsafe {
            GetCursorPos(&mut point) != 0
                && client.contains(point.x, point.y)
                && GetAncestor(WindowFromPoint(point), GA_ROOT) == hwnd
        };
        // После очистки Bevy-координат ждём настоящего движения курсора.
        (inside && window.cursor_position().is_some(), !overlap)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(above_overlaps(
            1,
            CLIENT,
            |id| Ok((id < 3).then_some(id + 1)),
            |id| {
                if id == 2 {
                    WindowSnapshot::Ignored
                } else {
                    WindowSnapshot::Visible(COVER)
                }
            }
        ));
        assert!(!above_overlaps(
            1,
            CLIENT,
            |id| Ok((id < 3).then_some(id + 1)),
            |id| {
                if id == 2 {
                    WindowSnapshot::Ignored
                } else {
                    WindowSnapshot::Visible(OUTSIDE)
                }
            }
        ));
        assert!(!above_overlaps(
            1,
            CLIENT,
            |_| Ok(None),
            |_| panic!("окно за primary")
        ));
    }

    #[test]
    fn pointer_occlusion_uncertain_chain_is_blocked() {
        assert!(above_overlaps(
            1,
            CLIENT,
            |_| Ok(Some(2)),
            |_| WindowSnapshot::Ignored
        ));
        assert!(above_overlaps(
            1,
            CLIENT,
            |id| Ok(Some(id + 1)),
            |_| WindowSnapshot::Ignored
        ));
        assert!(above_overlaps(
            1,
            CLIENT,
            |_| Ok(Some(2)),
            |_| WindowSnapshot::Unknown
        ));
        assert!(above_overlaps(
            1,
            CLIENT,
            |_| Err(()),
            |_| WindowSnapshot::Ignored
        ));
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
        assert!(cached_overlap(&mut cache, key, now, || true));
        assert!(cached_overlap(
            &mut cache,
            key,
            now + Duration::from_millis(50),
            || panic!("cache")
        ));
        assert!(!cached_overlap(
            &mut cache,
            key,
            now + Duration::from_millis(75),
            || false
        ));
        let dpi = CacheKey { scale: 1.5, ..key };
        assert!(cached_overlap(&mut cache, dpi, now, || true));
        let moved = CacheKey {
            client: COVER,
            ..dpi
        };
        assert!(!cached_overlap(&mut cache, moved, now, || false));
        assert!(cached_overlap(
            &mut cache,
            CacheKey { hwnd: 2, ..moved },
            now,
            || true
        ));
    }
}
