//! Пространственная сетка заявок на звук (`docs/spec/sounds.md` §3.2, §9).
//!
//! Событие мира не проигрывает звук напрямую — оно увеличивает счётчик в
//! ячейке сетки (`gSoundGrid`, 8 тайлов на ячейку). Раз в такт (~0.087 с)
//! [`RequestGrid::resolve`] отсекает далёкие заявки, схлопывает соседние того
//! же вида и отдаёт **не более одного** проигрывания на кластер ячеек. Так
//! двадцать мушкетёров в одной ячейке дают один выстрел, а не двадцать — это и
//! есть отсутствие «залпа» (§7.2): слышны те же пофайловые сэмплы, слитые
//! сеткой, а не отдельный залповый звук.
//!
//! Всё здесь — чистые числа (клиент, float разрешён), покрыто тестами без аудио.

use crate::logic::soundcat;
use std::collections::BTreeMap;

/// Вид мирового звука — «строка каталога» событий (`sounds.md` §3.5).
/// Дискретен и маленький: по нему сетка группирует заявки, а банк выбирает
/// семейство файлов. UI-звуки (2D) сюда не входят — они играются мимо сетки.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cue {
    // Ближний бой.
    Pike,
    Sabre,
    // Выстрелы (мушкет — мгновенный, от стрелка; остальное — от снаряда).
    Musket,
    Arrow,
    Cannon,
    // Попадания/разрывы (от точки разрыва снаряда).
    ArrowImpact,
    Explosion,
    // Смерти.
    DeathInf,
    DeathCav,
    DeathArt,
    DeathShip,
    DeathBuilding,
    // Работа.
    WorkWood,
    WorkStone,
    WorkConstruct,
}

impl Cue {
    /// Имя семейства в каталоге ([`soundcat::LIBRARY`]) — оттуда берутся и
    /// файлы, и радиус, чтобы числа не жили в двух местах.
    pub fn lib(self) -> &'static str {
        match self {
            Cue::Pike => "pike",
            Cue::Sabre => "sabre",
            Cue::Musket => "musket",
            Cue::Arrow => "arrow",
            Cue::Cannon => "shotcannon",
            Cue::ArrowImpact => "arrowimpact",
            Cue::Explosion => "explcannon",
            Cue::DeathInf => "deathinf",
            Cue::DeathCav => "deathcav",
            Cue::DeathArt => "deathart",
            Cue::DeathShip => "deathship",
            Cue::DeathBuilding => "deathbld",
            Cue::WorkWood => "workwood",
            Cue::WorkStone => "workstone",
            Cue::WorkConstruct => "workconstruct",
        }
    }

    /// Радиус слышимости, тайлы (`loudness*1.25`, `sounds.md` §4): Small=25,
    /// Medium=50, Large=75. По нему сетка отсекает далёкие заявки.
    pub fn radius(self) -> f32 {
        soundcat::radius_of(self.lib())
    }

    /// Ключ вида для сетки заявок.
    pub fn key(self) -> u8 {
        self as u8
    }

    /// Боевой звук (не работа) — по нему музыка решает, переключаться ли в бой.
    pub fn is_combat(self) -> bool {
        !matches!(self, Cue::WorkWood | Cue::WorkStone | Cue::WorkConstruct)
    }
}

/// Сторона ячейки сетки, тайлы (`gc_snd_gridcellsize = 8`,
/// `dmscript.global:70`).
pub const CELL: f32 = 8.0;
/// Базовое отсечение по дальности, тайлы (`gui.script:3096`).
pub const BASE_CUTOFF: f32 = 40.0;
/// Радиус схлопывания заявок, ячеек (`4+4`, `gui.script:3120`).
pub const COLLAPSE_CELLS: i32 = 8;

/// Индексация мира в ячейки сетки для карты `map_w × map_h` тайлов.
#[derive(Clone, Copy, Debug)]
pub struct SoundGrid {
    pub cell: f32,
    pub half_w: f32,
    pub half_h: f32,
    pub gw: i32,
    pub gh: i32,
}

impl SoundGrid {
    pub fn new(map_w: f32, map_h: f32) -> Self {
        SoundGrid {
            cell: CELL,
            half_w: map_w * 0.5,
            half_h: map_h * 0.5,
            gw: (map_w / CELL).ceil().max(1.0) as i32,
            gh: (map_h / CELL).ceil().max(1.0) as i32,
        }
    }

    /// Ячейка мировой точки; `None` — точка вне сетки (заявка молча теряется,
    /// `misc.script:1979`).
    pub fn index(&self, x: f32, z: f32) -> Option<(i32, i32)> {
        let gx = ((x + self.half_w) / self.cell).floor() as i32;
        let gy = ((z + self.half_h) / self.cell).floor() as i32;
        if gx < 0 || gy < 0 || gx >= self.gw || gy >= self.gh {
            return None;
        }
        Some((gx, gy))
    }

    /// Центр ячейки в мировых координатах — точка эмиттера.
    pub fn center(&self, gx: i32, gy: i32) -> (f32, f32) {
        (
            (gx as f32 + 0.5) * self.cell - self.half_w,
            (gy as f32 + 0.5) * self.cell - self.half_h,
        )
    }
}

/// Готовое к проигрыванию событие: вид звука, точка (центр кластера ячеек),
/// сколько заявок слилось, дальность до слушателя (для громкости).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Emit {
    pub kind: u8,
    pub x: f32,
    pub y: f32,
    pub count: u32,
    pub dist: f32,
}

/// Накопитель заявок текущего такта.
pub struct RequestGrid {
    grid: SoundGrid,
    /// (вид, gx, gy) → счётчик. `BTreeMap` — детерминированный порядок обхода
    /// (в клиенте это не про детерминизм сима, но одинаковый порядок выбора
    /// кластера-победителя стабилизирует картину).
    cells: BTreeMap<(u8, i32, i32), u32>,
}

impl RequestGrid {
    pub fn new(grid: SoundGrid) -> Self {
        RequestGrid {
            grid,
            cells: BTreeMap::new(),
        }
    }

    pub fn grid(&self) -> &SoundGrid {
        &self.grid
    }

    /// Заявка от мировой точки: +1 в ячейку (вне сетки — игнор).
    pub fn request(&mut self, kind: u8, x: f32, z: f32) {
        if let Some((gx, gy)) = self.grid.index(x, z) {
            *self.cells.entry((kind, gx, gy)).or_insert(0) += 1;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    /// Схлопнуть заявки и вернуть проигрывания. `listener` — точка слушателя,
    /// `lheight` — его высота, `radius_of(kind)` — радиус слышимости вида
    /// (`loudness*1.25`, тайлы). Опустошает накопитель.
    pub fn resolve(
        &mut self,
        listener: (f32, f32),
        lheight: f32,
        radius_of: impl Fn(u8) -> f32,
    ) -> Vec<Emit> {
        let grid = self.grid;
        // 1. Дальность: заявка за `40 + lheight + loudness*1.25` не звучит.
        let mut live: Vec<(u8, i32, i32, u32, f32)> = Vec::new();
        for (&(kind, gx, gy), &count) in &self.cells {
            if count == 0 {
                continue;
            }
            let (cx, cy) = grid.center(gx, gy);
            let dst = ((cx - listener.0).powi(2) + (cy - listener.1).powi(2)).sqrt();
            if dst > BASE_CUTOFF + lheight + radius_of(kind) {
                continue;
            }
            live.push((kind, gx, gy, count, dst));
        }
        self.cells.clear();

        // 2. Схлопывание: внутри ±8 ячеек одного вида — один кластер-победитель
        //    (та ячейка, где заявок больше; остальные вливаются в неё).
        //    Победители выбираются жадно по убыванию счётчика.
        live.sort_by_key(|c| std::cmp::Reverse(c.3));
        let mut winners: Vec<Emit> = Vec::new();
        for (kind, gx, gy, count, dst) in live {
            let near = winners.iter_mut().find(|w| {
                w.kind == kind && {
                    // Победитель хранит центр — восстановим его ячейку сравнением.
                    let (wx, wy) = (w.x, w.y);
                    let (cx, cy) = grid.center(gx, gy);
                    ((wx - cx) / grid.cell).abs() <= COLLAPSE_CELLS as f32
                        && ((wy - cy) / grid.cell).abs() <= COLLAPSE_CELLS as f32
                }
            });
            match near {
                Some(w) => w.count += count,
                None => {
                    let (cx, cy) = grid.center(gx, gy);
                    winners.push(Emit {
                        kind,
                        x: cx,
                        y: cy,
                        count,
                        dist: dst,
                    });
                }
            }
        }
        winners
    }
}

/// Каналов у движка звука (`manager.cfg:3`). Больше одновременных источников
/// не бывает; кого оставить, решает приоритет `.snd` (`sounds.md` §6).
pub const MAX_CHANNELS: usize = 48;

/// Затухание мирового звука по расстоянию до слушателя.
///
/// Оригинал задаёт эмиттеру радиусы `SetSndSoundRadiuses(0, loudness*1.25)`
/// (`gui.script:2990-2991`), то есть звук слышен от нуля до радиуса своего
/// класса громкости: `musket` — 75 тайлов, `workwood` — 25. Кривая между
/// радиусами — движковая и из конфигов не выводится (белое пятно §8.3), мы
/// выбрали ЛИНЕЙНУЮ и держим этот выбор в одном месте.
///
/// Отсечение заявки (`40 + lheight + radius`, [`RequestGrid::resolve`]) — это
/// ДРУГОЕ число и другая роль: далёкая заявка не порождает эмиттера вовсе.
pub fn attenuation(dist: f32, radius: f32) -> f32 {
    if radius <= 0.0 {
        return 0.0;
    }
    (1.0 - dist / radius).clamp(0.0, 1.0)
}

/// Отбор проигрываний под лимит каналов (`sounds.md` §6, §9.9).
///
/// Сортирует по приоритету `.snd` (пушки 1100-1200 и мушкеты 1000 держатся за
/// канал крепче шагов и работы со 100), при равном приоритете — ближнее
/// громче: дальность меньше. Возвращает `free` первых заявок; `free` — сколько
/// каналов реально осталось (48 минус уже играющие).
pub fn budget(mut emits: Vec<Emit>, priority_of: impl Fn(u8) -> f32, free: usize) -> Vec<Emit> {
    emits.sort_by(|a, b| {
        priority_of(b.kind)
            .total_cmp(&priority_of(a.kind))
            .then(a.dist.total_cmp(&b.dist))
    });
    emits.truncate(free);
    emits
}

#[cfg(test)]
mod tests {
    use super::*;

    /// §9.1: карта 640×640, `(0,0)` → ячейка `(40,40)`, центр `(4,4)`;
    /// запредельные координаты дают `None`.
    #[test]
    fn pos_to_grid_matches_spec() {
        let g = SoundGrid::new(640.0, 640.0);
        assert_eq!(g.index(0.0, 0.0), Some((40, 40)));
        assert_eq!(g.center(40, 40), (4.0, 4.0));
        // Углы сетки и за её пределами.
        assert_eq!(g.index(-320.0, -320.0), Some((0, 0)));
        assert_eq!(g.index(-321.0, 0.0), None, "левее сетки");
        assert_eq!(g.index(320.0, 0.0), None, "ровно на правой границе — вне");
        assert_eq!(g.index(400.0, 0.0), None, "далеко за краем");
    }

    /// §9.2: двадцать мушкетёров в одной ячейке в одном такте → ровно один
    /// эмиттер, счётчик слит.
    #[test]
    fn twenty_muskets_one_cell_one_emit() {
        let g = SoundGrid::new(256.0, 256.0);
        let mut rq = RequestGrid::new(g);
        for _ in 0..20 {
            rq.request(0, 3.0, 3.0);
        }
        let emits = rq.resolve((3.0, 3.0), 0.0, |_| 75.0);
        assert_eq!(emits.len(), 1, "один звук на ячейку");
        assert_eq!(emits[0].count, 20, "счётчик слит");
        assert!(rq.is_empty(), "накопитель опустошён");
    }

    /// §9.3: musket (радиус 75) на 100 тайлах слышен (100 < 40+75=115),
    /// на 130 — отсечён.
    #[test]
    fn distance_cull_by_loudness_radius() {
        let g = SoundGrid::new(640.0, 640.0);
        let radius = |_k: u8| 75.0_f32;

        let mut rq = RequestGrid::new(g);
        rq.request(0, 100.0, 0.0);
        assert_eq!(rq.resolve((0.0, 0.0), 0.0, radius).len(), 1, "100 < 115");

        let mut rq = RequestGrid::new(g);
        rq.request(0, 130.0, 0.0);
        assert!(
            rq.resolve((0.0, 0.0), 0.0, radius).is_empty(),
            "130 > 115 — отсечено"
        );
    }

    /// Соседние ячейки одного вида в пределах ±8 сливаются в один кластер, а
    /// далёкая — отдельный эмиттер.
    #[test]
    fn neighbours_collapse_far_stays() {
        let g = SoundGrid::new(1024.0, 1024.0);
        let mut rq = RequestGrid::new(g);
        // Две соседние ячейки (в 2 ячейках друг от друга) + одна за 20 ячеек.
        rq.request(0, 0.0, 0.0);
        rq.request(0, 16.0, 0.0);
        rq.request(0, 200.0, 0.0);
        let emits = rq.resolve((0.0, 0.0), 0.0, |_| 400.0);
        assert_eq!(emits.len(), 2, "две группы: ближний кластер и далёкая");
    }

    /// Разные виды в одной ячейке не сливаются — по одному эмиттеру на вид.
    #[test]
    fn different_kinds_do_not_merge() {
        let g = SoundGrid::new(256.0, 256.0);
        let mut rq = RequestGrid::new(g);
        rq.request(0, 0.0, 0.0);
        rq.request(1, 0.0, 0.0);
        assert_eq!(rq.resolve((0.0, 0.0), 0.0, |_| 75.0).len(), 2);
    }

    /// Такт не «залипает»: заявки следующего такта звучат заново, а старые
    /// счётчики обнулены (`gui.script:3190-3191`).
    #[test]
    fn counters_reset_between_ticks() {
        let g = SoundGrid::new(256.0, 256.0);
        let mut rq = RequestGrid::new(g);
        for _ in 0..20 {
            rq.request(0, 0.0, 0.0);
        }
        assert_eq!(rq.resolve((0.0, 0.0), 0.0, |_| 75.0)[0].count, 20);
        assert!(
            rq.resolve((0.0, 0.0), 0.0, |_| 75.0).is_empty(),
            "такт пуст"
        );
        rq.request(0, 0.0, 0.0);
        let second = rq.resolve((0.0, 0.0), 0.0, |_| 75.0);
        assert_eq!(second.len(), 1);
        assert_eq!(
            second[0].count, 1,
            "счётчик прошлого такта не приплюсовался"
        );
    }

    /// Радиусы видов берутся из каталога (`soundcat`), а не из копии чисел.
    #[test]
    fn cue_radius_comes_from_catalogue() {
        assert_eq!(Cue::Musket.radius(), 75.0);
        assert_eq!(Cue::Sabre.radius(), 50.0);
        assert_eq!(Cue::DeathCav.radius(), 50.0);
        assert_eq!(Cue::WorkWood.radius(), 25.0);
        assert_eq!(Cue::DeathCav.lib(), "deathcav");
        assert!(Cue::DeathCav.is_combat());
        assert!(!Cue::WorkConstruct.is_combat());
    }

    /// Затухание: вплотную — полная громкость, на радиусе — ноль, дальше —
    /// тишина (кривая линейная, §8.3).
    #[test]
    fn attenuation_is_linear_to_radius() {
        assert!((attenuation(0.0, 75.0) - 1.0).abs() < 1e-6);
        assert!((attenuation(37.5, 75.0) - 0.5).abs() < 1e-6);
        assert_eq!(attenuation(75.0, 75.0), 0.0);
        assert_eq!(attenuation(100.0, 75.0), 0.0, "за радиусом — тишина");
        assert_eq!(attenuation(1.0, 0.0), 0.0, "неизвестный вид не звучит");
    }

    /// §9.9: при нехватке каналов пушки (1100) и мушкеты (1000) вытесняют шаги
    /// (100); при равном приоритете ближний звук важнее дальнего.
    #[test]
    fn budget_keeps_loud_priorities() {
        let e = |kind: u8, dist: f32| Emit {
            kind,
            x: 0.0,
            y: 0.0,
            count: 1,
            dist,
        };
        // 0 — шаги (100), 1 — мушкет (1000), 2 — пушка (1100).
        let prio = |k: u8| match k {
            1 => 1000.0,
            2 => 1100.0,
            _ => 100.0,
        };
        let got = budget(vec![e(0, 1.0), e(1, 30.0), e(2, 50.0)], prio, 2);
        assert_eq!(
            got.iter().map(|x| x.kind).collect::<Vec<_>>(),
            vec![2, 1],
            "шаги уступают канал выстрелам"
        );
        let near = budget(vec![e(1, 60.0), e(1, 5.0)], prio, 1);
        assert_eq!(near[0].dist, 5.0, "при равном приоритете — ближний");
        assert!(budget(vec![e(1, 1.0)], prio, 0).is_empty(), "каналов нет");
        assert_eq!(MAX_CHANNELS, 48, "manager.cfg:3");
    }
}
