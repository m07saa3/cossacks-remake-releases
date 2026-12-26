//! Только явное копирование и вставка. В системный буфер передаётся одна строка.
use bevy::window::RawHandleWrapper;
use std::io;

#[cfg(windows)]
mod windows {
    use super::*;
    use raw_window_handle::RawWindowHandle;
    use windows_sys::Win32::{
        Foundation::{GlobalFree, HWND},
        System::{DataExchange::*, Memory::*, Ole::CF_UNICODETEXT},
    };

    struct Clipboard;

    impl Clipboard {
        fn open(hwnd: HWND) -> io::Result<Self> {
            // SAFETY: HWND принадлежит окну клиента, для чтения допустим NULL.
            if unsafe { OpenClipboard(hwnd) } == 0 {
                return Err(io::Error::other("Буфер обмена занят. Повторите попытку"));
            }
            Ok(Self)
        }
    }

    impl Drop for Clipboard {
        fn drop(&mut self) {
            // SAFETY: вызывается на том же потоке после успешного OpenClipboard.
            unsafe { CloseClipboard() };
        }
    }

    pub fn read() -> io::Result<String> {
        let _clipboard = Clipboard::open(std::ptr::null_mut())?;
        let invalid = || io::Error::other("В буфере обмена нет подходящего текста");
        // SAFETY: буфер открыт. Память принадлежит системе до CloseClipboard.
        unsafe {
            let handle = GetClipboardData(CF_UNICODETEXT.into());
            if handle.is_null() {
                return Err(invalid());
            }
            let len = GlobalSize(handle) / size_of::<u16>();
            let ptr = GlobalLock(handle).cast::<u16>();
            if ptr.is_null() {
                return Err(invalid());
            }
            // Не читаем дальше конца выделенной памяти и не копируем большие данные.
            let units = std::slice::from_raw_parts(ptr, len.min(1024));
            let text = units
                .iter()
                .position(|&c| c == 0)
                .and_then(|n| String::from_utf16(&units[..n]).ok());
            GlobalUnlock(handle);
            text.ok_or_else(invalid)
        }
    }

    pub fn copy(window: Option<&RawHandleWrapper>, code: &str) -> io::Result<()> {
        let failed = || io::Error::other("Не удалось скопировать приглашение");
        let Some(RawWindowHandle::Win32(handle)) = window.map(RawHandleWrapper::get_window_handle)
        else {
            return Err(failed());
        };
        let _clipboard = Clipboard::open(handle.hwnd.get() as HWND)?;
        let units: Vec<_> = code.encode_utf16().chain([0]).collect();
        // SAFETY: выделяем ровно размер UTF-16 с терминатором. После успешного
        // SetClipboardData память принадлежит системе, иначе освобождаем сами.
        unsafe {
            let memory = GlobalAlloc(GMEM_MOVEABLE, size_of_val(units.as_slice()));
            if memory.is_null() {
                return Err(failed());
            }
            let ptr = GlobalLock(memory).cast::<u16>();
            if !ptr.is_null() {
                std::ptr::copy_nonoverlapping(units.as_ptr(), ptr, units.len());
                GlobalUnlock(memory);
                if EmptyClipboard() != 0
                    && !SetClipboardData(CF_UNICODETEXT.into(), memory).is_null()
                {
                    return Ok(());
                }
            }
            GlobalFree(memory);
            Err(failed())
        }
    }
}

#[cfg(windows)]
pub use windows::{copy, read};

#[cfg(not(windows))]
pub fn read() -> io::Result<String> {
    Err(io::Error::other("Вставка из буфера обмена недоступна"))
}

#[cfg(not(windows))]
pub fn copy(_: Option<&RawHandleWrapper>, _: &str) -> io::Result<()> {
    Err(io::Error::other("Используйте экспорт .c3join"))
}
