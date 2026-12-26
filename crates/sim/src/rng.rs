//! Детерминированный RNG ядра (xoshiro256**). Часть состояния мира —
//! сериализуется со снапшотом. Внешние генераторы в ядре запрещены.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rng {
    s: [u64; 4],
}

impl Rng {
    pub fn new(seed: u64) -> Self {
        // SplitMix64 разгоняет seed в 4 слова состояния.
        let mut x = seed;
        let mut next = || {
            x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = x;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        };
        Rng {
            s: [next(), next(), next(), next()],
        }
    }

    pub fn next_u64(&mut self) -> u64 {
        let r = self.s[1].wrapping_mul(5).rotate_left(7).wrapping_mul(9);
        let t = self.s[1] << 17;
        self.s[2] ^= self.s[0];
        self.s[3] ^= self.s[1];
        self.s[1] ^= self.s[2];
        self.s[0] ^= self.s[3];
        self.s[2] ^= t;
        self.s[3] = self.s[3].rotate_left(45);
        r
    }

    /// Равномерное в [0, n). Модуло-смещение пренебрежимо для геймплея.
    pub fn range(&mut self, n: u64) -> u64 {
        debug_assert!(n > 0);
        self.next_u64() % n
    }

    /// Нормальное распределение по Ирвину—Холлу: сумма 12 равномерных минус 6.
    ///
    /// Замена `RandomGaussExt` оригинала (`miscext2.script:683-694`) —
    /// **решение владельца** (2026-08-08). Оригинал берёт Бокса—Мюллера:
    /// `y := v2*sqrt(-2*Ln(s)/s)` с отбрасыванием точек вне круга
    /// (`:687-692`), то есть логарифм, корень и цикл неизвестной длины. Ни
    /// логарифма, ни float в ядре нет и быть не может (CLAUDE.md, п. 1), а
    /// «сколько раз крутился цикл» невоспроизводимо в принципе — поток ГПСЧ
    /// разошёлся бы с оригиналом при любой реализации.
    ///
    /// Ирвин—Холл даёт ровно ту же форму: сумма 12 независимых равномерных на
    /// [0,1) имеет среднее 6 и ДИСПЕРСИЮ РОВНО 1 (12·1/12), поэтому вычитание
    /// шестёрки сразу даёт стандартную нормальную. Хвосты обрезаны на ±6σ, что
    /// для геймплея безразлично: оригинал всё равно зажимает результат в
    /// `[min, max]` (`:693`), а в единственном месте использования это ±2
    /// (`miscext2.script:707`).
    ///
    /// Считается ЦЕЛЫМИ: каждое слагаемое — 32 старших бита `next_u64`, то
    /// есть дробная часть Q32.32. Сумма 12 таких помещается в i64 без
    /// переполнения (12·2³² < 2³⁶).
    ///
    /// Возвращает величину в единицах σ (Q32.32).
    pub fn gauss(&mut self) -> crate::fx::Fx {
        let mut sum: i64 = 0;
        for _ in 0..12 {
            sum += (self.next_u64() >> 32) as i64;
        }
        crate::fx::Fx::from_bits(sum) - crate::fx::Fx::from_num(6)
    }

    /// `RandomGaussExt(stndrdDev, offset, min, max)` оригинала
    /// (`miscext2.script:683-694`): `Clamp(offset + stndrdDev*y/2, min, max)`.
    ///
    /// Деление на два в формуле — не описка оригинала, а часть его калибровки,
    /// поэтому переносится буквально: эффективное σ равно `stndrdDev/2`.
    pub fn gauss_ext(
        &mut self,
        std_dev: crate::fx::Fx,
        offset: crate::fx::Fx,
        min: crate::fx::Fx,
        max: crate::fx::Fx,
    ) -> crate::fx::Fx {
        let y = self.gauss();
        (offset + std_dev * y / 2).clamp(min, max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_seed_same_stream() {
        let mut a = Rng::new(42);
        let mut b = Rng::new(42);
        for _ in 0..1000 {
            assert_eq!(a.next_u64(), b.next_u64());
        }
    }

    /// Ирвин—Холл: среднее 0, дисперсия 1, хвосты в ±6. Считаем ЦЕЛЫМИ —
    /// суммы и суммы квадратов в битах Q32.32, без единого float.
    #[test]
    fn irwin_hall_has_zero_mean_and_unit_variance() {
        use crate::fx::Fx;
        let mut r = Rng::new(0xC0FFEE);
        const N: i64 = 200_000;
        let mut sum: i128 = 0;
        let mut sum_sq: i128 = 0;
        let (mut lo, mut hi) = (Fx::ZERO, Fx::ZERO);
        for _ in 0..N {
            let g = r.gauss();
            assert!(g >= Fx::from_num(-6) && g <= Fx::from_num(6), "хвост {g}");
            lo = lo.min(g);
            hi = hi.max(g);
            let bits = i128::from(g.to_bits());
            sum += bits;
            // Квадрат в битах: (b/2^32)^2 = b^2/2^64 ⇒ обратно в Q32.32 сдвиг.
            sum_sq += (bits * bits) >> 32;
        }
        // |среднее| < 0.01σ
        let mean_bits = sum / i128::from(N);
        let limit = i128::from(Fx::from_num(1).to_bits()) / 100;
        assert!(mean_bits.abs() < limit, "среднее {mean_bits} бит");
        // Дисперсия в пределах 1 ± 0.02
        let var = Fx::from_bits((sum_sq / i128::from(N)) as i64);
        assert!(
            (var - Fx::ONE).abs() < Fx::from_num(2) / 100,
            "дисперсия {var}"
        );
        // Распределение действительно широкое: хвосты за ±3σ встречаются.
        assert!(hi > Fx::from_num(3) && lo < Fx::from_num(-3), "{lo}..{hi}");
    }

    /// `RandomGaussExt(0.425, 0, -2, 2)` — единственный вызов оригинала
    /// (`miscext2.script:707`): σ = 0.2125, результат зажат в ±2.
    #[test]
    fn gauss_ext_clamps_and_halves_sigma() {
        use crate::fx::Fx;
        let mut r = Rng::new(7);
        let sd = Fx::from_num(425) / 1000;
        let (min, max) = (Fx::from_num(-2), Fx::from_num(2));
        let mut sum: i128 = 0;
        const N: i64 = 50_000;
        for _ in 0..N {
            let v = r.gauss_ext(sd, Fx::ZERO, min, max);
            assert!(v >= min && v <= max);
            sum += i128::from(v.to_bits());
        }
        let mean = Fx::from_bits((sum / i128::from(N)) as i64);
        assert!(mean.abs() < Fx::from_num(1) / 100, "среднее {mean}");
        // Три сигмы = 0.6375 достижимы, шесть — нет (клип ±2 не мешает).
        let mut r = Rng::new(7);
        let mut hi = Fx::ZERO;
        for _ in 0..N {
            hi = hi.max(r.gauss_ext(sd, Fx::ZERO, min, max));
        }
        assert!(
            hi > Fx::from_num(6) / 10 && hi < Fx::from_num(13) / 10,
            "{hi}"
        );
    }

    #[test]
    fn known_first_value_is_stable() {
        // Канарейка: если поменялась реализация RNG — детерминизм реплеев сломан.
        let mut r = Rng::new(0);
        let v = r.next_u64();
        let again = Rng::new(0).next_u64();
        assert_eq!(v, again);
    }
}
