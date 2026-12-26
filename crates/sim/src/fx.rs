//! Fixed-point математика Q32.32. Единственный числовой тип ядра с дробной частью.

use serde::{Deserialize, Serialize};

/// Q32.32: 32 бита целой части, 32 — дробной. Детерминирован на любой платформе.
pub type Fx = fixed::types::I32F32;

/// Корень из неотрицательного Fx через целочисленный isqrt (детерминирован).
///
/// sqrt(x) в Q32.32 = isqrt(bits(x) << 32), т.к. bits(x) = x·2^32.
pub fn fx_sqrt(x: Fx) -> Fx {
    debug_assert!(x >= Fx::ZERO, "fx_sqrt от отрицательного");
    let wide = (x.to_bits() as u128) << 32;
    Fx::from_bits(wide.isqrt() as i64)
}

/// 2D-вектор в fixed-point.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct V2 {
    pub x: Fx,
    pub y: Fx,
}

impl V2 {
    pub const ZERO: V2 = V2 {
        x: Fx::ZERO,
        y: Fx::ZERO,
    };

    pub fn new(x: Fx, y: Fx) -> Self {
        V2 { x, y }
    }

    /// Из целых (удобно в тестах и при загрузке данных).
    pub fn from_int(x: i32, y: i32) -> Self {
        V2 {
            x: Fx::from_num(x),
            y: Fx::from_num(y),
        }
    }

    pub fn scale(self, k: Fx) -> V2 {
        V2 {
            x: self.x * k,
            y: self.y * k,
        }
    }

    pub fn len(self) -> Fx {
        fx_sqrt(self.len_sq())
    }

    /// Квадрат длины — для сравнений расстояний без sqrt. Осторожно с
    /// переполнением: |координаты| до ~2^15 (карты M1 много меньше).
    pub fn len_sq(self) -> Fx {
        self.x * self.x + self.y * self.y
    }

    /// Единичный вектор; ZERO для нулевой длины.
    pub fn norm(self) -> V2 {
        let l = self.len();
        if l == Fx::ZERO {
            V2::ZERO
        } else {
            V2 {
                x: self.x / l,
                y: self.y / l,
            }
        }
    }
}

impl std::ops::Add for V2 {
    type Output = V2;
    fn add(self, o: V2) -> V2 {
        V2 {
            x: self.x + o.x,
            y: self.y + o.y,
        }
    }
}

impl std::ops::Sub for V2 {
    type Output = V2;
    fn sub(self, o: V2) -> V2 {
        V2 {
            x: self.x - o.x,
            y: self.y - o.y,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sqrt_exact_squares() {
        for i in [0i64, 1, 4, 9, 16, 144, 10000] {
            let x = Fx::from_num(i);
            let r = fx_sqrt(x);
            assert_eq!(r * r, x, "sqrt({i})^2 != {i}");
        }
    }

    #[test]
    fn norm_len_is_one() {
        let v = V2::from_int(3, 4);
        assert_eq!(v.len(), Fx::from_num(5));
        let n = v.norm();
        let l = n.len();
        // допускаем 1 ulp дробной части
        let one = Fx::ONE;
        assert!((l - one).abs() <= Fx::from_bits(2), "len={l}");
    }
}
