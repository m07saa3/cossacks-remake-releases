//! Цвет GUI оригинала: `_gui_SetupTColorInteger` (`lib/gui.script:85-93`).
//!
//! Подпись — `(r, g, b, a : Integer; brightness : Float)`, и это ЧЕТЫРЕ
//! канала плюс множитель, а не «RGB и отдельный бленд»:
//!
//! ```text
//! color.r := ConvertIntColorToFloat(r)*brightness;   :89
//! color.g := ...                                     :90
//! color.b := ...                                     :91
//! color.a := ConvertIntColorToFloat(a)*brightness;   :92
//! ```
//!
//! где `ConvertIntColorToFloat(v) = v/255` (`:80-83`). То есть `brightness`
//! ГАСИТ И АЛЬФУ, а не только цвет.
//!
//! Обе ошибки чтения этой подписи уже случались и стоили круга:
//! четвёртое число принимали за первый канал (тень заголовка меню теряла
//! ведущую 255 и альфу), а `brightness` считали отдельным блендом, отчего
//! подпись кнопки выходила светлее оригинальной. Поэтому цвет считается ОДНОЙ
//! функцией, а не расписывается по месту.

/// Один канал: `ConvertIntColorToFloat(v) * brightness` (`:89-92`) с зажимом
/// в 0..1 — у оригинала зажима нет, но `brightness > 1` в поставке не бывает.
const fn channel(v: u8, brightness: f32) -> f32 {
    let x = v as f32 / 255.0 * brightness;
    if x < 0.0 {
        0.0
    } else if x > 1.0 {
        1.0
    } else {
        x
    }
}

/// `_gui_SetupTColorInteger` целиком: четыре канала 0..255 и множитель.
///
/// `const`, чтобы цвета экранов оставались константами и считались ОДНОЙ
/// формулой, а не переписывались руками в каждом модуле.
pub const fn setup_tcolor_integer(
    r: u8,
    g: u8,
    b: u8,
    a: u8,
    brightness: f32,
) -> (f32, f32, f32, f32) {
    (
        channel(r, brightness),
        channel(g, brightness),
        channel(b, brightness),
        channel(a, brightness),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Три вызова меню матча (`showmenu.inc:33-35`) — эталонные примеры обеих
    /// ловушек.
    #[test]
    fn brightness_dims_alpha_too() {
        // Заголовок: (48, 32, 32, 255) при множителе 1 — это #302020, альфа 1.
        let (r, g, b, a) = setup_tcolor_integer(48, 32, 32, 255, 1.0);
        assert!((r - 48.0 / 255.0).abs() < 1e-6);
        assert!((g - 32.0 / 255.0).abs() < 1e-6 && (b - 32.0 / 255.0).abs() < 1e-6);
        assert_eq!(a, 1.0);
        // Тень заголовка: ЧЕТЫРЕ числа, альфа 168 — две трети прозрачности.
        let (r, g, b, a) = setup_tcolor_integer(255, 238, 223, 168, 1.0);
        assert_eq!(r, 1.0, "ведущая 255 — это КРАСНЫЙ, а не мусор");
        assert!((g - 238.0 / 255.0).abs() < 1e-6);
        assert!((b - 223.0 / 255.0).abs() < 1e-6);
        assert!((a - 168.0 / 255.0).abs() < 1e-6, "альфа 168, а не 1");
        // Подпись кнопки: множитель 0.9 гасит И цвет, И альфу.
        let (r, g, b, a) = setup_tcolor_integer(255, 220, 170, 255, 0.9);
        assert!((r - 0.9).abs() < 1e-6, "255*0.9/255 = 0.9, а не 1.0");
        assert!((g - 220.0 / 255.0 * 0.9).abs() < 1e-6);
        assert!((b - 170.0 / 255.0 * 0.9).abs() < 1e-6);
        assert!((a - 0.9).abs() < 1e-6, "альфа тоже умножена");
        // В байтах это (229, 198, 153) — светлее было бы (255, 220, 170).
        assert_eq!((r * 255.0).round(), 230.0);
        assert_eq!((g * 255.0).round(), 198.0);
        assert_eq!((b * 255.0).round(), 153.0);
    }
}
