//! «Резинка» стены: черновик ломаной на клиенте.
//!
//! Разбор — `docs/design/walls-build.md` §2 и §9, спека — `docs/spec/walls.md`.
//! Главное, что нужно знать читателю: **своей раскладки у клиента нет**.
//! Ломаную по клеткам раскладывает ядро ([`sim::wall::line_cells`]), вариации
//! считает оно же ([`sim::wall::sprites`]), и обе функции чистые — мира им не
//! надо. Клиент зовёт ровно их, поэтому рисует то самое, что построит команда
//! [`sim::Command::BuildWall`], клетка в клетку.
//!
//! Состояние режима — тоже только клиентское: в оригинале предпросмотр живёт в
//! глобале `gWallCluster` (classes.script:7687) и по сети не уходит вовсе
//! (`readwall.inc:61-80` принимает уже готовый кластер).

use sim::Map;

/// Черновик стены: класс сегмента и ЗАФИКСИРОВАННЫЕ вершины ломаной.
///
/// Каждый ЛКМ добавляет вершину (`KeepSegment` + `ConnectToPoint`,
/// onmousedown.inc:163-181), двойной — отправляет команду; ПКМ откатывает
/// последнюю вершину (`_misc_GUICancelBuilding`, miscext2.script:3900-3945).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WallDraft {
    /// Индекс класса стены в `World::building_classes`. Ядро подменит его
    /// национальным вариантом игрока — клиенту достаточно любого.
    pub class: u16,
    pub vertices: Vec<(i32, i32)>,
}

impl WallDraft {
    pub fn new(class: u16) -> Self {
        WallDraft {
            class,
            vertices: Vec::new(),
        }
    }

    /// Дописать вершину (клик по земле).
    pub fn push(&mut self, tile: (i32, i32)) {
        self.vertices.push(tile);
    }

    /// Откатить последнюю вершину; `false` — откатывать больше нечего, режим
    /// пора гасить.
    pub fn undo(&mut self) -> bool {
        self.vertices.pop();
        !self.vertices.is_empty()
    }

    /// Ломаная кадра: зафиксированные вершины плюс точка под курсором. Ровно
    /// её и отправит двойной клик — предпросмотр и команда считаются из одного
    /// списка.
    pub fn line(&self, cursor: Option<(i32, i32)>) -> Vec<(i32, i32)> {
        let mut v = self.vertices.clone();
        if let Some(c) = cursor {
            if v.last() != Some(&c) {
                v.push(c);
            }
        }
        v
    }
}

/// Тайл под курсором: `floor(mx), floor(mz)` — ЦЕЛЫЙ тайл, без полутайлового
/// снапа (`onmousedown.inc:171`; у остальных зданий снап полутайловый, :245-246).
pub fn cursor_tile(at: (f32, f32)) -> (i32, i32) {
    (at.0.floor() as i32, at.1.floor() as i32)
}

/// Клетки предпросмотра: `(тайл, спрайт)` в порядке ломаной.
///
/// Обе половины — вызовы ядра: `line_cells` (`TWallCluster.ConnectToPoint`) и
/// `sprites` (`CreateSprites`). Номер меша получается из спрайта
/// [`sim::wall::variation`].
pub fn preview(vertices: &[(i32, i32)], map: &Map) -> Vec<((i32, i32), i8)> {
    let cells = sim::wall::line_cells(vertices, map);
    let sprites = sim::wall::sprites(&cells);
    cells.into_iter().zip(sprites).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_tile_is_floor_not_half_cell() {
        assert_eq!(cursor_tile((10.9, 4.1)), (10, 4));
        assert_eq!(cursor_tile((10.0, 4.0)), (10, 4));
        assert_eq!(cursor_tile((-0.5, -2.5)), (-1, -3));
    }

    /// Ломаная кадра = вершины + курсор; повтор последней вершины лишней
    /// клетки не даёт (`ConnectToPoint` при совпадении выходит сразу,
    /// classes.script:3083-3088).
    #[test]
    fn line_appends_cursor_once() {
        let mut d = WallDraft::new(0);
        assert!(d.line(Some((3, 3))) == vec![(3, 3)]);
        d.push((3, 3));
        assert_eq!(d.line(Some((3, 3))), vec![(3, 3)]);
        assert_eq!(d.line(Some((7, 3))), vec![(3, 3), (7, 3)]);
        assert_eq!(d.line(None), vec![(3, 3)]);
    }

    #[test]
    fn undo_pops_vertices_and_reports_empty() {
        let mut d = WallDraft::new(0);
        d.push((1, 1));
        d.push((5, 1));
        assert!(d.undo(), "осталась одна вершина — режим живёт");
        assert_eq!(d.vertices, vec![(1, 1)]);
        assert!(!d.undo(), "вершин не осталось — режим гаснет");
    }

    /// Предпросмотр — это ровно раскладка ядра: прямой отрезок из пяти клеток
    /// вдоль X со спрайтами «прямая вдоль X» (2), крайние — по единственному
    /// соседу.
    #[test]
    fn preview_matches_core_layout() {
        let map = Map::open(64, 64);
        let mut d = WallDraft::new(0);
        d.push((10, 10));
        let cells = preview(&d.line(Some((14, 10))), &map);
        assert_eq!(
            cells.iter().map(|(t, _)| *t).collect::<Vec<_>>(),
            vec![(10, 10), (11, 10), (12, 10), (13, 10), (14, 10)]
        );
        assert!(
            cells.iter().all(|(_, s)| *s == 2),
            "горизонтальный участок — спрайт 2, получено {cells:?}"
        );
        // Тот же список, что уйдёт в команду.
        assert_eq!(
            sim::wall::line_cells(&d.line(Some((14, 10))), &map).len(),
            cells.len()
        );
        // Номер меша: спрайт 2 → вариация 1 (`<sid>_01`).
        assert_eq!(sim::wall::variation(cells[0].1), 1);
    }

    /// Излом круче 45° даёт «башню» (спрайт 12 → вариация 5) — это тоже
    /// решение ядра, клиент его только показывает.
    #[test]
    fn preview_shows_tower_on_sharp_turn() {
        let map = Map::open(64, 64);
        let cells = preview(&[(10, 10), (14, 10), (14, 14)], &map);
        assert!(
            cells.iter().any(|(_, s)| *s == 12),
            "на изломе должна быть башня: {cells:?}"
        );
        assert_eq!(sim::wall::variation(12), 5);
    }
}
