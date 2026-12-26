//! Бумажное окно `_gui_CreatePaperWindow` (`lib/gui.script:1913-2037`) —
//! общий виджет ДЕСЯТИ экранов оригинала (меню матча, статистика, модальные
//! сообщения, загрузка, объявления, комнаты сети, вход, оболочка, окно итога):
//! не менее 22 вызовов, поэтому раскладка живёт отдельно от любого из них.
//!
//! Рама складывается из девяти материалов `paper.*` в таком порядке снизу
//! вверх: тайлы фона, левый и правый края, верх и низ, четыре угла, блик.
//! Все размеры берутся у ТЕКСТУР (`GetGUITextureWidth/Height`), поэтому здесь
//! они параметр [`Parts`], а не константы: числа поставки лежат в
//! [`Parts::default`] запасным вариантом, как у экрана загрузки.
//!
//! Главная тонкость — ОБРЕЗКА последнего тайла: длина ряда считается
//! `ceil(span / tile)`, а последний кусок берётся `Min(tile, span - i*tile)`
//! (`:1980`, `:2010-2017`). То есть край не растягивается и не повторяется
//! куском с начала, а обрезается.

/// `borderoverlap` (`:1918`): рама заходит на фон на 24 px с каждой стороны.
pub const BORDER_OVERLAP: f32 = 24.0;
/// `bordersize` (`:1917`) — в поставке ноль, но в формулах оригинала стоит
/// явным слагаемым, поэтому держим его отдельно, а не растворяем.
pub const BORDER_SIZE: f32 = 0.0;
/// `:1915-1916`: шире 946 окно не поддерживается — оригинал пишет
/// `ErrorLog(unsupported size iwidth>946)` и всё равно рисует.
pub const MAX_WIDTH: f32 = 946.0;

/// Размеры девяти кусков рамы (`hud.mat`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Parts {
    /// `paper.background` (`hud.mat:308-309`).
    pub bg: (f32, f32),
    /// `paper.left` (`:356-357`) и `paper.right` (`:364-365`) — РАЗНОЙ высоты.
    pub left: (f32, f32),
    pub right: (f32, f32),
    /// `paper.top` (`:372-373`) и `paper.bottom` (`:380-381`).
    pub top: (f32, f32),
    pub bottom: (f32, f32),
    /// Углы `paper.corner_lt/rt/lb/rb` (`:324-325`, `:332-333`, `:340-341`,
    /// `:348-349`) — тоже все разные.
    pub clt: (f32, f32),
    pub crt: (f32, f32),
    pub clb: (f32, f32),
    pub crb: (f32, f32),
}

impl Default for Parts {
    fn default() -> Self {
        Parts {
            bg: (845.0, 593.0),
            left: (96.0, 590.0),
            right: (96.0, 586.0),
            top: (845.0, 96.0),
            bottom: (845.0, 94.0),
            clt: (96.0, 95.0),
            crt: (95.0, 95.0),
            clb: (96.0, 92.0),
            crb: (95.0, 92.0),
        }
    }
}

/// Кусок рамы: смещение внутри окна и РАЗМЕР ВЫРЕЗКИ из текстуры.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tile {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// `ceil(span / tile)` в целых, как считает оригинал:
/// `n := span div tile; if (span mod tile) > 0 then n := n + 1` (`:1975-1978`).
/// Неположительный пролёт даёт НОЛЬ рядов: у Паскаля `div` усекает к нулю, и
/// цикл `for i := 0 to -1` не выполняется ни разу.
pub fn rows(span: f32, tile: f32) -> usize {
    if span <= 0.0 || tile <= 0.0 {
        return 0;
    }
    (span / tile).ceil() as usize
}

/// Тайлы ФОНА (`:1971-1999`): сетка внутри окна, отступ [`BORDER_OVERLAP`] с
/// каждой стороны, последний тайл в каждом ряду и столбце обрезан.
pub fn background(parts: Parts, w: f32, h: f32) -> Vec<Tile> {
    let (tw, th) = parts.bg;
    let (inner_w, inner_h) = (w - BORDER_OVERLAP * 2.0, h - BORDER_OVERLAP * 2.0);
    let (cols, rws) = (rows(inner_w, tw), rows(inner_h, th));
    let mut out = Vec::with_capacity(cols * rws);
    for i in 0..cols {
        for j in 0..rws {
            out.push(Tile {
                x: BORDER_OVERLAP + i as f32 * tw,
                y: BORDER_OVERLAP + j as f32 * th,
                w: tw.min(inner_w - i as f32 * tw),
                h: th.min(inner_h - j as f32 * th),
            });
        }
    }
    out
}

/// `tmpwidth` (`:2003`): `iwidth - twCornerLT - twCornerRT + bordersize*2 +
/// borderoverlap*2`.
pub fn span_w(parts: Parts, w: f32) -> f32 {
    w - parts.clt.0 - parts.crt.0 + BORDER_SIZE * 2.0 + BORDER_OVERLAP * 2.0
}

/// `tmpheight` (`:2004`): считается по углам **LT и RB** — не по LT/LB, как
/// можно было бы ждать. Переносим дословно.
pub fn span_h(parts: Parts, h: f32) -> f32 {
    h - parts.clt.1 - parts.crb.1 + BORDER_SIZE * 2.0 + BORDER_OVERLAP * 2.0
}

/// Левый край (`:2010`). Ряды считаются по ВЫСОТЕ ЛЕВОЙ текстуры (`:2007`).
pub fn left_edge(parts: Parts, h: f32) -> Vec<Tile> {
    let span = span_h(parts, h);
    let (tw, th) = parts.left;
    (0..rows(span, th))
        .map(|i| Tile {
            x: 0.0,
            y: parts.clt.1 + i as f32 * th - BORDER_OVERLAP,
            w: tw,
            h: th.min(span - i as f32 * th),
        })
        .collect()
}

/// Правый край (`:2011`), прижат к правой кромке (`gc_halParentRightWidth`).
///
/// НЕ ЗЕРКАЛО ЛЕВОГО: число рядов взято по высоте ЛЕВОЙ текстуры (590), а шаг
/// и обрезка — по ПРАВОЙ (586). У оригинала это одна и та же переменная
/// `tileH`, посчитанная из `thLeft` (`:2007`), а внутри цикла умножается на
/// `thRight`. На высоких окнах правый край не добирает до низа — переносим
/// как есть.
pub fn right_edge(parts: Parts, h: f32) -> Vec<Tile> {
    let span = span_h(parts, h);
    let (tw, th) = parts.right;
    (0..rows(span, parts.left.1))
        .map(|i| Tile {
            x: 0.0,
            y: parts.crt.1 + i as f32 * th - BORDER_OVERLAP,
            w: tw,
            h: th.min(span - i as f32 * th),
        })
        .collect()
}

/// Верх (`:2016`). Ряды — по ширине ВЕРХНЕЙ текстуры (`:2005`).
pub fn top_edge(parts: Parts, w: f32) -> Vec<Tile> {
    let span = span_w(parts, w);
    let (tw, th) = parts.top;
    (0..rows(span, tw))
        .map(|i| Tile {
            x: parts.clt.0 + i as f32 * tw - BORDER_OVERLAP,
            y: 0.0,
            w: tw.min(span - i as f32 * tw),
            h: th,
        })
        .collect()
}

/// Низ (`:2017`), прижат к нижней кромке (`gc_valParentBottomHeight`).
///
/// Та же асимметрия, что у правого края: шаг СМЕЩЕНИЯ взят от ВЕРХНЕЙ
/// текстуры (`i*twTop`), а обрезка — от НИЖНЕЙ (`Min(twBottom, tmpwidth -
/// i*twBottom)`). В поставке обе ширины 845, так что расхождения не видно, но
/// формула перенесена дословно.
pub fn bottom_edge(parts: Parts, w: f32) -> Vec<Tile> {
    let span = span_w(parts, w);
    let (tw, th) = parts.bottom;
    (0..rows(span, parts.top.0))
        .map(|i| Tile {
            x: parts.clb.0 + i as f32 * parts.top.0 - BORDER_OVERLAP,
            y: 0.0,
            w: tw.min(span - i as f32 * tw),
            h: th,
        })
        .collect()
}

/// Ширина углов (`:2021-2028`): у ЛЕВЫХ она зажата `min(twCornerLT, iwidth)`,
/// у ПРАВЫХ — `min(twCornerRT, iwidth)`; высота своя, натуральная.
///
/// Гейты у оригинала перепутаны местами: левые углы создаются под
/// `if (iheight > 0)` (`:2019`), правые — под `if (iwidth > 0)` (`:2024`).
/// Наблюдаемой разницы нет (окно с нулевой стороной не строят), но условие
/// повторяем.
pub fn corner_width(corner: (f32, f32), w: f32) -> f32 {
    corner.0.min(w)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Счёт рядов: точное кратное, остаток в один пиксель, вырожденные случаи
    /// (`gui.script:1975-1978`).
    #[test]
    fn rows_round_up_and_die_on_empty_span() {
        assert_eq!(rows(845.0, 845.0), 1, "ровно тайл — один ряд");
        assert_eq!(rows(846.0, 845.0), 2, "остаток в 1 px — второй ряд");
        assert_eq!(rows(1690.0, 845.0), 2, "точное кратное — без лишнего");
        assert_eq!(rows(1.0, 845.0), 1);
        assert_eq!(rows(0.0, 845.0), 0, "нулевой пролёт — рядов нет");
        assert_eq!(rows(-50.0, 845.0), 0, "отрицательный тоже: for 0 to -1");
    }

    /// Обрезка последнего тайла фона — самое вероятное место расхождения
    /// (`:1980`). Проверяется на точном кратном и на остатке в 1 px.
    #[test]
    fn background_crops_the_last_tile() {
        let p = Parts::default();
        // Окно ровно на один тайл плюс поля: 845+48 x 593+48.
        let one = background(p, 893.0, 641.0);
        assert_eq!(one.len(), 1);
        assert_eq!(
            one[0],
            Tile {
                x: 24.0,
                y: 24.0,
                w: 845.0,
                h: 593.0
            },
            "точное кратное — тайл целый"
        );
        // На пиксель шире: второй столбец шириной РОВНО 1.
        let two = background(p, 894.0, 641.0);
        assert_eq!(two.len(), 2, "остаток в 1 px даёт второй столбец");
        assert_eq!(two[1].w, 1.0, "и он обрезан до одного пикселя");
        assert_eq!(two[1].x, 24.0 + 845.0);
        // Маленькое окно (минимальное окно итога 296x140) — один обрезанный
        // тайл, а не растянутый.
        let small = background(p, 296.0, 140.0);
        assert_eq!(small.len(), 1);
        assert_eq!(
            small[0],
            Tile {
                x: 24.0,
                y: 24.0,
                w: 248.0,
                h: 92.0
            }
        );
    }

    /// Пролёты краёв считаются по УГЛАМ, причём высота — по паре LT и RB
    /// (`:2003-2004`).
    #[test]
    fn spans_come_from_the_corners() {
        let p = Parts::default();
        // 296 - 96 - 95 + 48 = 153; 140 - 95 - 92 + 48 = 1.
        assert_eq!(span_w(p, 296.0), 153.0);
        assert_eq!(span_h(p, 140.0), 1.0, "минимальное окно — пролёт в 1 px");
        // Именно LT и RB: подменим высоту LB — пролёт не изменится.
        let mut q = p;
        q.clb.1 = 999.0;
        assert_eq!(span_h(q, 140.0), span_h(p, 140.0));
    }

    /// Края: смещение от угла минус нахлёст, последний кусок обрезан
    /// (`:2010`, `:2016`).
    #[test]
    fn edges_start_after_the_corner_and_crop() {
        let p = Parts::default();
        let l = left_edge(p, 140.0);
        assert_eq!(l.len(), 1, "пролёт 1 px — один кусок");
        assert_eq!(l[0].y, 95.0 - 24.0, "clt.h - borderoverlap");
        assert_eq!(l[0].h, 1.0, "обрезан по пролёту");
        assert_eq!(l[0].w, 96.0, "ширина натуральная");
        let t = top_edge(p, 296.0);
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].x, 96.0 - 24.0, "clt.w - borderoverlap");
        assert_eq!(t[0].w, 153.0);
        // Высокое окно: два ряда по левому краю, второй обрезан.
        let tall = left_edge(p, 800.0); // span_h = 800-95-92+48 = 661
        assert_eq!(tall.len(), 2);
        assert_eq!(tall[1].h, 661.0 - 590.0);
    }

    /// Асимметрия правого края: рядов столько же, сколько у левого (шаг 590),
    /// а шаг и обрезка — по правой текстуре (586). Дословный перенос
    /// `:2007` + `:2011`.
    #[test]
    fn right_edge_counts_by_left_but_steps_by_right() {
        let p = Parts::default();
        let (l, r) = (left_edge(p, 800.0), right_edge(p, 800.0));
        assert_eq!(l.len(), r.len(), "рядов поровну — счёт общий");
        assert_eq!(r[1].y, 95.0 + 586.0 - 24.0, "шаг правого — 586");
        assert_eq!(l[1].y, 95.0 + 590.0 - 24.0, "а левого — 590");
        // Правый край на высоком окне не добирает до низа — это оригинал.
        let span = span_h(p, 800.0);
        let covered = r.last().map(|t| t.y + t.h).unwrap_or(0.0);
        assert!(covered < span + 95.0, "правый край короче: {covered}");
    }

    /// Ширина углов зажимается шириной окна (`:2021`, `:2026`), а предел
    /// ширины окна — 946 (`:1915`).
    #[test]
    fn corners_clamp_to_the_window() {
        let p = Parts::default();
        assert_eq!(corner_width(p.clt, 296.0), 96.0);
        assert_eq!(corner_width(p.clt, 50.0), 50.0, "узкое окно режет угол");
        assert_eq!(MAX_WIDTH, 946.0, "gui.script:1915");
        assert_eq!(BORDER_OVERLAP, 24.0, "gui.script:1918");
        assert_eq!(BORDER_SIZE, 0.0, "gui.script:1917");
    }
}
