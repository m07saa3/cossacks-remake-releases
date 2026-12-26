//! Доводка коллизии после генерации: заливка карманов, полоса берега вокруг
//! открытой воды и непроходимая рамка по краю карты.

use super::consts::WATER_BORDER_SIZE;
use super::*;

impl Map {
    /// Заливка карманов (texturemap.inc:133-174): два прохода по всем
    /// полуклеткам — прямой и обратный; свободная клетка, у которой занято
    /// `>= 3` из 4 соседей по осям, красится тегом 101. Смысл — не оставлять
    /// дырок, в которые юнит входит и не выходит.
    ///
    /// Пишется ТОЛЬКО в слой юнитов (`MapDrawCollision(.., 0, False)`,
    /// texturemap.inc:150,172): застроить такой карман по-прежнему можно.
    ///
    /// # Что здесь наблюдаемо, а что буквальность
    ///
    /// Проходы идут ПО МЕСТУ, поэтому наблюдаемо, сколько их и в какую
    /// сторону: их ровно два, прямой и обратный, до неподвижной точки
    /// процедура НЕ доводится (тест
    /// `tests::pocket_fill_is_forward_then_backward` показывает змейку, где
    /// один проход даёт 10 клеток, два 17, три 27).
    ///
    /// А вот внешний цикл по Y (texturemap.inc:133-134, 155-156) —
    /// БУКВАЛЬНОСТЬ, а не наблюдаемое поведение: правило смотрит только 4
    /// осевых соседа, у которых относительный порядок посещения в row-major и
    /// в column-major одинаков, поэтому транспонирование циклов результат не
    /// меняет (тест `tests::pocket_fill_transposition_is_unobservable`). У
    /// [`Map::set_shores_collision`] внешний цикл по X, и там порядок
    /// наблюдаем по-настоящему — влияние затравки выходит за осевых соседей.
    ///
    /// # Допущение о крае карты
    ///
    /// Оригинальные циклы идут `for y := 0 to GetMapHeight*2` — это `2H+1`
    /// итераций, то есть на одну полуклетку ЗА край. Что возвращает
    /// `GetMapCollisionTag` за краем, из скриптов не видно; у нас
    /// [`Map::tag`] отдаёт там [`TAG_TERRAIN`], поэтому заоконный сосед
    /// считается занятым и краевая клетка заливается охотнее. Лишняя итерация
    /// у нас была бы пустой (писать за край [`Map::set_tag`] всё равно не
    /// станет), поэтому цикл оставлен в границах карты. Что это то же самое,
    /// **не доказано** — наше допущение.
    pub fn fill_pockets(&mut self) {
        let (w, h) = (self.half_width(), self.half_height());
        for hz in 0..h {
            for hx in 0..w {
                self.fill_pocket_cell(hx, hz);
            }
        }
        for hz in (0..h).rev() {
            for hx in (0..w).rev() {
                self.fill_pocket_cell(hx, hz);
            }
        }
    }

    fn fill_pocket_cell(&mut self, hx: i32, hz: i32) {
        if self.tag(hx, hz, Layer::Units) != TAG_NONE {
            return;
        }
        let n = [(-1, 0), (1, 0), (0, -1), (0, 1)]
            .iter()
            .filter(|(dx, dz)| self.tag(hx + dx, hz + dz, Layer::Units) != TAG_NONE)
            .count();
        if n >= 3 {
            self.set_tag(hx, hz, Layer::Units, TAG_TERRAIN);
        }
    }

    /// Полоса берега (`_misc_SetShoresCollisionInArea`, misc.script:5157-5210):
    /// у каждой водной полуклетки, рядом с которой (8-окрестность в
    /// полуклетках) есть тег 0 или мост, в круге радиусом
    /// `gc_WaterBorderSize = 3` полуклетки тег 0 становится 109, тег 87 — 110.
    /// Круг строгий: `i² + j² < rad²`. Пишется ТОЛЬКО в слой юнитов
    /// (misc.script:5203-5205) — поэтому у самой воды не пройти, но порт
    /// поставить можно.
    ///
    /// # Порядок обхода здесь ВНЕШНИЙ ПО X — и это не описка
    ///
    /// `for i := 0 to 2*w-1 do for j := 0 to 2*h-1 do` при `x = (i-w)/2`,
    /// `y = (j-h)/2` (misc.script:5170-5174) — внешний цикл по X. Процедура
    /// правит слой ПО МЕСТУ и тут же его перечитывает: перекрашенная в 110
    /// вода перестаёт быть затравкой, перекрашенная в 109 суша перестаёт быть
    /// «тег 0» для соседей. На береговой линии, не симметричной относительно
    /// транспонирования, порядок меняет результат.
    ///
    /// Заливка карманов ([`Map::fill_pockets`]) обходит НАОБОРОТ, внешним по Y
    /// (texturemap.inc:133-134, 155-156). Две процедуры оригинала обходят
    /// решётку по-разному, и это сохранено намеренно — с той разницей, что у
    /// карманов порядок ненаблюдаем и хранится как буквальность, а здесь он
    /// меняет результат (см. доки обеих процедур).
    pub fn set_shores_collision(&mut self) {
        let (w, h) = (self.half_width(), self.half_height());
        let rad = WATER_BORDER_SIZE;
        for hx in 0..w {
            for hz in 0..h {
                if self.tag(hx, hz, Layer::Units) != TAG_WATER {
                    continue;
                }
                if !self.near_open_water(hx, hz) {
                    continue;
                }
                for dz in -rad..=rad {
                    for dx in -rad..=rad {
                        if dx * dx + dz * dz >= rad * rad {
                            continue;
                        }
                        if self.half_idx(hx + dx, hz + dz).is_none() {
                            continue;
                        }
                        match self.tag(hx + dx, hz + dz, Layer::Units) {
                            TAG_NONE => {
                                self.set_tag(hx + dx, hz + dz, Layer::Units, TAG_LANDBORDER);
                            }
                            TAG_WATER => {
                                self.set_tag(hx + dx, hz + dz, Layer::Units, TAG_WATERBORDER);
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
    }

    /// Есть ли в 8-окрестности полуклетки свободная клетка или мост
    /// (misc.script:5177-5189).
    fn near_open_water(&self, hx: i32, hz: i32) -> bool {
        for dz in -1..=1 {
            for dx in -1..=1 {
                if self.half_idx(hx + dx, hz + dz).is_none() {
                    continue;
                }
                let t = self.tag(hx + dx, hz + dz, Layer::Units);
                if t == TAG_NONE || t == TAG_BRIDGE {
                    return true;
                }
            }
        }
        false
    }

    /// Занять `r` крайних тайлов карты с каждой стороны.
    ///
    /// ВНИМАНИЕ, расхождение со спекой: у оригинала
    /// `_misc_FillPatternMaskMapBorder(3)` (dogenerate.inc:67-78, вызов :1613)
    /// заполняет `gPatternMask` — маску РАССТАНОВКИ объектов, а не карту
    /// коллизий, и полоса там несимметрична (`indx < r` слева даёт 3 тайла,
    /// `indx > mapW-r` справа — 2). То есть по краю карты в оригинале ходить
    /// можно, просто лес и месторождения туда не ставятся. Метод оставлен
    /// генератору карт как явный инструмент и по умолчанию не зовётся ничем.
    pub fn block_border(&mut self, r: u32) {
        let r = r as i32;
        let (w, h) = (self.width as i32, self.height as i32);
        for ty in 0..h {
            for tx in 0..w {
                if tx < r || ty < r || tx >= w - r || ty >= h - r {
                    self.set_blocked(tx, ty, true);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// §5.3 спеки: заливка карманов. Ровно 3 занятых соседа из 4 → клетка
    /// становится занятой; 2 соседа — остаётся свободной.
    #[test]
    fn pocket_with_three_neighbours_is_filled() {
        let mut m = Map::open(4, 4);
        // Клетка (4,4) в середине: три соседа заняты.
        for (hx, hz) in [(3, 4), (5, 4), (4, 3)] {
            m.set_tag_both(hx, hz, TAG_TERRAIN);
        }
        m.fill_pockets();
        assert!(m.blocked_half(4, 4), "карман с 3 соседями обязан залиться");
        assert_eq!(m.tag(4, 4, Layer::Units), TAG_TERRAIN);
        assert_eq!(
            m.tag(4, 4, Layer::Buildings),
            TAG_NONE,
            "заливка пишется только в слой юнитов (texturemap.inc:150)"
        );

        let mut m = Map::open(4, 4);
        for (hx, hz) in [(3, 4), (5, 4)] {
            m.set_tag_both(hx, hz, TAG_TERRAIN);
        }
        m.fill_pockets();
        assert!(
            !m.blocked_half(4, 4),
            "с двумя соседями клетка остаётся свободной"
        );
    }

    /// Буквальная транскрипция заливки карманов (texturemap.inc:133-152 —
    /// прямой проход, :155-174 — обратный) на плоском массиве тегов, с
    /// ПАРАМЕТРАМИ порядка обхода (`x_outer`) и списка проходов (`rev` в
    /// `passes` = цикл `downto`). Вне массива тег считается занятым — как у
    /// [`Map::tag`], см. допущение про край карты в доке [`Map::fill_pockets`].
    fn pockets_reference(w: i32, h: i32, tags: &[u8], x_outer: bool, passes: &[bool]) -> Vec<u8> {
        let mut t = tags.to_vec();
        let at = |t: &Vec<u8>, x: i32, z: i32| -> u8 {
            if x < 0 || z < 0 || x >= w || z >= h {
                TAG_TERRAIN
            } else {
                t[(z * w + x) as usize]
            }
        };
        for &rev in passes {
            let (outer, inner) = if x_outer { (w, h) } else { (h, w) };
            let mut order = Vec::with_capacity((w * h) as usize);
            for a in 0..outer {
                for b in 0..inner {
                    order.push(if x_outer { (a, b) } else { (b, a) });
                }
            }
            if rev {
                // `for y := H downto 0 do for x := W downto 0 do` — это в
                // точности развёрнутый прямой порядок.
                order.reverse();
            }
            for (hx, hz) in order {
                if at(&t, hx, hz) != TAG_NONE {
                    continue;
                }
                let n = [(-1, 0), (1, 0), (0, -1), (0, 1)]
                    .iter()
                    .filter(|(dx, dz)| at(&t, hx + dx, hz + dz) != TAG_NONE)
                    .count();
                if n >= 3 {
                    t[(hz * w + hx) as usize] = TAG_TERRAIN;
                }
            }
        }
        t
    }

    /// Слой юнитов карты плоским массивом — в том же порядке, что у
    /// [`pockets_reference`] и [`shores_reference`].
    fn units_layer(m: &Map) -> Vec<u8> {
        let (w, h) = (m.half_width(), m.half_height());
        (0..h)
            .flat_map(|hz| (0..w).map(move |hx| (hx, hz)))
            .map(|(hx, hz)| m.tag(hx, hz, Layer::Units))
            .collect()
    }

    /// Карта из ASCII-картинки по ПОЛУКЛЕТКАМ: `#` — занято рельефом,
    /// `.` — свободно. Размеры обязаны делиться на [`HALF_PER_TILE`].
    fn map_from_ascii(rows: &[&str]) -> Map {
        let (hw, hh) = (rows[0].len() as i32, rows.len() as i32);
        assert!(hw % HALF_PER_TILE == 0 && hh % HALF_PER_TILE == 0);
        let mut m = Map::open((hw / HALF_PER_TILE) as u32, (hh / HALF_PER_TILE) as u32);
        for (hz, row) in rows.iter().enumerate() {
            assert_eq!(row.len() as i32, hw, "строки картинки разной длины");
            for (hx, c) in row.chars().enumerate() {
                if c == '#' {
                    m.set_tag_both(hx as i32, hz as i32, TAG_TERRAIN);
                }
            }
        }
        m
    }

    /// Слой юнитов обратно в ASCII: `#` — было занято до заливки, `*` —
    /// залито, `.` — осталось свободным.
    fn ascii_of(before: &[u8], after: &[u8], w: i32) -> Vec<String> {
        after
            .chunks(w as usize)
            .enumerate()
            .map(|(hz, row)| {
                row.iter()
                    .enumerate()
                    .map(|(hx, &t)| {
                        if before[hz * w as usize + hx] != TAG_NONE {
                            '#'
                        } else if t != TAG_NONE {
                            '*'
                        } else {
                            '.'
                        }
                    })
                    .collect()
            })
            .collect()
    }

    /// Змейка шириной в полуклетку: три коридора, связанные перемычками, с
    /// глухим концом слева вверху и открытым выходом справа внизу. Заливка
    /// ползёт по змейке от глухого конца, и каждый виток разворачивает
    /// направление — значит каждому витку нужен СВОЙ проход. Проходов у
    /// оригинала ровно два, прямой и обратный (texturemap.inc:133-152 и
    /// 155-174), поэтому нижний коридор обязан остаться свободным.
    const SNAKE: [&str; 16] = [
        "................",
        "................",
        "................",
        "..##########....",
        "..#........#....",
        "..########.#....",
        "..#........#....",
        "..#.########....",
        "..#.............",
        "..##########....",
        "................",
        "................",
        "................",
        "................",
        "................",
        "................",
    ];

    /// Проходов у заливки карманов РОВНО ДВА: прямой
    /// (texturemap.inc:133-152) и обратный (:155-174), помеченный в скрипте
    /// авторским комментарием `// backward` (:153).
    ///
    /// Тест держит две вещи. Первая: на змейке наблюдаем КАЖДЫЙ проход —
    /// один даёт 10 клеток, два 17, три 27; значит и «забыли обратный
    /// проход», и «зачем ровно два, давайте до сходимости» будут пойманы, а
    /// сам тест не беззубый. Вторая: мы совпадаем с буквальной
    /// транскрипцией «прямой, затем обратный» поклеточно.
    #[test]
    fn pocket_fill_is_forward_then_backward() {
        let mut m = map_from_ascii(&SNAKE);
        let (w, h) = (m.half_width(), m.half_height());
        let before = units_layer(&m);

        let one = pockets_reference(w, h, &before, false, &[false]);
        let two = pockets_reference(w, h, &before, false, &[false, true]);
        let three = pockets_reference(w, h, &before, false, &[false, true, false]);
        assert_ne!(one, two, "второй, ОБРАТНЫЙ проход обязан быть наблюдаем");
        assert_ne!(
            two, three,
            "третий проход тоже меняет картину: «до сходимости» — не то же \
             самое, что два прохода"
        );
        let filled = |t: &Vec<u8>| t.iter().zip(&before).filter(|(a, b)| a != b).count();
        assert_eq!(
            (filled(&one), filled(&two), filled(&three)),
            (10, 17, 27),
            "виток за витком: верхний коридор с перемычкой, средний, нижний"
        );

        m.fill_pockets();
        assert_eq!(
            ascii_of(&before, &units_layer(&m), w),
            [
                "................",
                "................",
                "................",
                "..##########....",
                "..#********#....",
                "..########*#....",
                "..#********#....",
                "..#.########....",
                "..#.............",
                "..##########....",
                "................",
                "................",
                "................",
                "................",
                "................",
                "................",
            ],
            "заливка карманов — ровно два прохода, прямой и обратный"
        );
        assert_eq!(units_layer(&m), two);
    }

    /// А вот ТРАНСПОНИРОВАНИЕ циклов заливки (X-внешний вместо Y-внешнего)
    /// не наблюдаемо ни на какой конфигурации — в отличие от берега
    /// ([`Map::set_shores_collision`], тест `shore_traversal_is_x_outer`).
    /// Это не пробел в тестах, а свойство правила, и его лучше знать:
    /// заливка смотрит только 4 ОСЕВЫХ соседа, а у осевых соседей
    /// относительный порядок посещения в row-major и в column-major
    /// ОДИНАКОВ — предшественники клетки в прямом проходе оба раза левый и
    /// верхний, в обратном оба раза правый и нижний. Значит два обхода суть
    /// линейные расширения одного частичного порядка, и результат прохода
    /// совпадает поклеточно. У берега влияние затравки выходит за осевых
    /// соседей (круг радиуса 3), поэтому там порядок и наблюдаем.
    ///
    /// Практический смысл теста: подмена `for hz { for hx }` на
    /// `for hx { for hz }` в [`Map::fill_pockets`] оставит тесты зелёными
    /// ЗАКОННО. Порядок «внешний по Y» сохранён как буквальность оригинала,
    /// а не как наблюдаемое поведение.
    #[test]
    fn pocket_fill_transposition_is_unobservable() {
        let (w, h) = (14, 10);
        let mut rng = crate::rng::Rng::new(0xF1);
        let mut filled_total = 0usize;
        for _ in 0..300 {
            let p = 20 + rng.range(50);
            let flat: Vec<u8> = (0..w * h)
                .map(|_| {
                    if rng.range(100) < p {
                        TAG_TERRAIN
                    } else {
                        TAG_NONE
                    }
                })
                .collect();
            let by_y = pockets_reference(w, h, &flat, false, &[false, true]);
            let by_x = pockets_reference(w, h, &flat, true, &[false, true]);
            assert_eq!(by_y, by_x, "транспонирование заливки карманов ненаблюдаемо");
            filled_total += by_y.iter().zip(&flat).filter(|(a, b)| a != b).count();
        }
        assert!(
            filled_total > 0,
            "выборка обязана содержать реальные заливки, иначе сверка пустая"
        );
    }

    /// §5.6 спеки: берег. Вокруг водной клетки, соседней со свободной, в
    /// круге радиуса 3 полуклетки появляются 109 (на суше) и 110 (на воде).
    #[test]
    fn shore_band_around_water() {
        let mut m = Map::open(8, 8);
        // Пятно воды 4×4 полуклетки в середине.
        for hz in 6..10 {
            for hx in 6..10 {
                m.set_tag_both(hx, hz, TAG_WATER);
            }
        }
        m.set_shores_collision();
        // Вода на кромке пятна стала 110.
        assert_eq!(m.tag(6, 6, Layer::Units), TAG_WATERBORDER);
        // Суша вплотную к воде — 109.
        assert_eq!(m.tag(5, 6, Layer::Units), TAG_LANDBORDER);
        // Круг строгий (i²+j² < 9): по оси добивает до 2 клеток от воды.
        assert_eq!(m.tag(4, 6, Layer::Units), TAG_LANDBORDER);
        assert_eq!(
            m.tag(3, 6, Layer::Units),
            TAG_NONE,
            "дальше радиуса — чисто"
        );
        // Слой зданий берегом не тронут.
        assert_eq!(m.tag(5, 6, Layer::Buildings), TAG_NONE);
        assert_eq!(
            m.tag(6, 6, Layer::Buildings),
            TAG_WATER,
            "вода в слое зданий остаётся водой"
        );
    }

    /// Буквальная транскрипция `_misc_SetShoresCollisionInArea`
    /// (misc.script:5170-5207) на плоском массиве тегов, с ПАРАМЕТРОМ порядка
    /// обхода. Нужна ровно для того, чтобы поймать транспонирование циклов:
    /// процедура правит слой по месту, и порядок наблюдаем.
    fn shores_reference(w: i32, h: i32, tags: &[u8], x_outer: bool) -> Vec<u8> {
        let mut t = tags.to_vec();
        let at = |t: &Vec<u8>, x: i32, z: i32| -> Option<u8> {
            (x >= 0 && z >= 0 && x < w && z < h).then(|| t[(z * w + x) as usize])
        };
        let (outer, inner) = if x_outer { (w, h) } else { (h, w) };
        for a in 0..outer {
            for b in 0..inner {
                let (hx, hz) = if x_outer { (a, b) } else { (b, a) };
                if at(&t, hx, hz) != Some(TAG_WATER) {
                    continue;
                }
                let mut border = false;
                for i1 in -1..=1 {
                    for j1 in -1..=1 {
                        if matches!(at(&t, hx + i1, hz + j1), Some(TAG_NONE | TAG_BRIDGE)) {
                            border = true;
                        }
                    }
                }
                if !border {
                    continue;
                }
                let rad = WATER_BORDER_SIZE;
                for i1 in -rad..=rad {
                    for j1 in -rad..=rad {
                        if i1 * i1 + j1 * j1 >= rad * rad {
                            continue;
                        }
                        let (nx, nz) = (hx + i1, hz + j1);
                        match at(&t, nx, nz) {
                            Some(TAG_NONE) => t[(nz * w + nx) as usize] = TAG_LANDBORDER,
                            Some(TAG_WATER) => t[(nz * w + nx) as usize] = TAG_WATERBORDER,
                            _ => {}
                        }
                    }
                }
            }
        }
        t
    }

    /// Обход берега у оригинала ВНЕШНИЙ ПО X (misc.script:5170-5174), а
    /// заливка карманов — по Y (texturemap.inc:133-134). Тест проверяет две
    /// вещи: что на несимметричной береговой линии порядок вообще наблюдаем
    /// (иначе тест беззубый) и что мы совпадаем именно с X-внешним.
    #[test]
    fn shore_traversal_is_x_outer() {
        // Две водные клетки на расстоянии Чебышёва 2: каждая лежит в круге
        // другой, поэтому ПЕРВАЯ по обходу перекрашивает вторую в 110 и та
        // перестаёт быть затравкой. X-внешний берёт (8,10), Y-внешний —
        // (10,8), и полосы получаются разные.
        let water: [(i32, i32); 2] = [(10, 8), (8, 10)];
        let mut m = Map::open(12, 12);
        for (hx, hz) in water {
            m.set_tag_both(hx, hz, TAG_WATER);
        }
        let (w, h) = (m.half_width(), m.half_height());
        let mut flat = vec![TAG_NONE; (w * h) as usize];
        for (hx, hz) in water {
            flat[(hz * w + hx) as usize] = TAG_WATER;
        }

        let by_x = shores_reference(w, h, &flat, true);
        let by_y = shores_reference(w, h, &flat, false);
        assert_ne!(
            by_x, by_y,
            "форма подобрана так, чтобы порядок обхода был наблюдаем"
        );

        m.set_shores_collision();
        let ours: Vec<u8> = (0..h)
            .flat_map(|hz| (0..w).map(move |hx| (hx, hz)))
            .map(|(hx, hz)| m.tag(hx, hz, Layer::Units))
            .collect();
        assert_eq!(ours, by_x, "обход берега обязан быть внешним по X");
    }

    /// §5.7 спеки: край карты. См. оговорку у [`Map::block_border`] — у
    /// оригинала это маска расстановки объектов, а не коллизия.
    #[test]
    fn border_band_is_blocked() {
        let mut m = Map::open(16, 16);
        m.block_border(3);
        for t in 0..3 {
            assert!(
                m.is_blocked(t, 8),
                "тайл {t} у левого края обязан быть занят"
            );
            assert!(m.is_blocked(8, t));
            assert!(m.is_blocked(15 - t, 8));
            assert!(m.is_blocked(8, 15 - t));
        }
        assert!(!m.is_blocked(3, 8), "четвёртый тайл свободен");
        assert!(!m.is_blocked(12, 8));
    }
}
