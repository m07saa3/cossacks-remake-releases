//! Граф ЗОН (`TTopZone`) поверх полуклеток — вариант B спеки
//! `docs/spec/topology.md` §12.2. Надстройка над регионами
//! ([`crate::topology`], вариант A): регионы отвечают «дойду ли я вообще», а
//! зоны — «каким путём, насколько это опасно и как далеко от моего центра».
//!
//! Закрывает пункты 6–8 контракта §12.1: зона точки и граф (соседи, связи,
//! дистанция), буфер зоны (`danger`, `attract`, `centerDist`), маршрут по
//! зонам, а вместе с ними `path_distance` (пункт 5) — тот самый, которым
//! экономический ИИ меряет расстояние до склада (`EAI:495`).
//!
//! # Что тут ФАКТ, а что решено нами
//!
//! Движковой топологии оригинала исходников не имеет (спека §11.0), и
//! **алгоритм разбиения на зоны из скриптов не выводится вовсе** (§11.1).
//! Взят вариант (а) из §11.1 — регулярная решётка `zonesize × zonesize`
//! ТАЙЛОВ, зона = связная компонента проходимых полуклеток внутри одной
//! ячейки решётки. Следствия варианта (а), ради которых он и выбран:
//! нумерация зон стабильна (ячейка решётки + порядковый номер компоненты в
//! ней), у зоны есть прямоугольный габарит (`GetZoneExtents`), и одна ячейка
//! решётки может дать несколько зон — ровно то, что видно по местам вызова.
//!
//! Из скриптов взяты только числа и следствия:
//!
//! * размер зоны `zonesize = Round(√(W·H)·15/320)` (`miscext2.script:1613-1623`,
//!   спека §4.2) — [`zone_size_tiles`]; `Round` паскалевский, к чётному
//!   (спека §11.7), поэтому карта 480 даёт 22, а не 23;
//! * единицы `zonesize` — ТАЙЛЫ (спека §11.2 их не устанавливает; выбор наш,
//!   см. ниже);
//! * радиус связей `gc_top_EffectDist = 3` (`init.script:92`, `global:148`) —
//!   [`CONNECTION_RADIUS`]; список связей отсортирован по возрастанию
//!   `conDist` и содержит саму зону с `conDist = 0` (спека §4.3);
//! * затухание опасности `danger += Δ·0.5^conDist`, `gc_top_DangerDecFactor =
//!   0.5` (`global:146`, `misc.script:2850`); привлекательность НЕ растекается
//!   (`misc.script:2861-2866`);
//! * вклад юнита `gc_top_UnitDanger = 1`, вклад захватываемого/башни
//!   `gc_top_BuildAttract = 1` (`global:142-143`, `unit.script:158-182`);
//! * `centerDist[pl]` = число шагов по зонам до зоны центра игрока, 0 у самой
//!   зоны центра (`_misc_CalcPlayerZonesDist`, `misc.script:5224-5259`);
//! * период разноса — `gc_top_GlobalTick = 100` = 2 с = 40 тиков
//!   (`global:145`, спека §5.4) — [`GLOBAL_TICK`].
//!
//! # Осознанные расхождения (разбор — `docs/design/nk27-zone-graph.md`)
//!
//! 1. **`zonesize` в тайлах** (спека §11.2: тайлы или полуклетки — не
//!    установлено). За тайлы: формула читается как «сторона карты в тайлах /
//!    число зон вдоль стороны», и `gc_ai_ApproachDist = 1·2·ZoneSize = 30`
//!    (`warai.inc:8`) — величина в МИРОВЫХ единицах, то есть `ZoneSize`
//!    складывается с тайлами. Цена ошибки: вчетверо больше зон и вчетверо
//!    более мелкий шаг графа.
//! 2. **Соседство 8-связное** (спека §11.3: сторона или диагональ — неизвестно)
//!    — как заливка регионов и островов, иначе зона за диагональной щелью
//!    оказалась бы «не соседом» при том же регионе.
//! 3. **Центр зоны — полуклетка компоненты, ближайшая к центроиду**, а не сам
//!    центроид: армия ходит «на центр следующей зоны» (спека §6.4 п. 9), и
//!    центроид зоны-подковы попал бы в стену.
//! 4. **Буферы пересчитываются целиком раз в 2 с**, а не накапливаются
//!    дельтами `changeDanger`/`changeAttract` с личным тиком юнита
//!    (`gc_top_UnitTick`, 4.975 с + случайная фаза, спека §5.4). Сумма та же —
//!    накопление дельт и есть отложенный полный пересчёт, — но у нас она
//!    СВЕЖЕЕ на один тик юнита и не требует ни поля `TObj.topzone`, ни
//!    случайной фазы в снапшоте. Побочная выгода: буфер не «повисает» на
//!    старом номере зоны, когда стена перекроила разбиение.
//! 5. **Опасность считают только миры С БОТАМИ.** Пересчёт зовётся из
//!    [`crate::ai::run`], у которого мгновенный выход без ботов, поэтому
//!    голден-сценарии и бенч не платят ни за граф, ни за буферы.
//! 6. **`danger` от офицера и барабанщика.** `_unit_GetDanger`
//!    (`unit.script:158-171`) исключает крестьянина, священника, барабанщика и
//!    офицера; в ядре у класса есть `usage` и `bpriest`, а флагов
//!    `bofficer`/`bdrummer` нет — они живут только в строю
//!    (`data::formation`). Офицер и барабанщик пока дают опасность 1 вместо 0
//!    (долг).
//! 7. **`path_distance` меряется по ломаной центров зон**, а не настоящим
//!    путём по полуклеткам (`TopologyGetPathDistance`, спека §6.3). Точную
//!    длину дал бы Дейкстра [`crate::flowfield`], но он строит поле на всю
//!    карту от КАЖДОЙ цели, а экономический ИИ спрашивает дистанцию до
//!    каждого склада из каждой ячейки ресурсов. Аргумент
//!    `bIncludeBuildings` не перенесён вовсе: граф один, с порогом 90, где
//!    здание (тег 80) препятствием не считается.
//!
//! # Края, названные иначе, чем у оригинала (потребителя пока нет)
//!
//! Маршрут из ОДНОЙ зоны (цель там же, где мы) у оригинала разбирается так:
//! `_misc_TopZonePathLerp` при `tpCount <= 1` возвращает `false` — точки нет
//! вовсе, — а `_ai_GetNextZone` в той же ситуации отдаёт `stZone`, СВОЮ зону
//! (`progresswarai.inc:1206-1212`). У нас наоборот: [`ZoneGraph::path_lerp`]
//! отдаёт `Some(центр единственной зоны)` («идти некуда — стой где стоишь»
//! полезнее пустоты), а [`ZoneGraph::next_zone`] при `from == to` — [`None`],
//! чтобы вызывающий отличал «дальше идти незачем» от «шаг вот сюда». Разница
//! видна только тому, кто на неё смотрит; когда такой потребитель появится
//! (движение армии по зонам), край придётся свести к оригиналу.
//!
//! # Что состояние, а что производное
//!
//! [`ZoneGraph`] — ЧИСТАЯ функция карты (как [`crate::topology::Topology`]):
//! живёт в `Scratch`, в снапшот не идёт, пересчитывается лениво и гасится там
//! же, где регионы. [`ZoneState`] (буферы зон) — СОСТОЯНИЕ ИИ: лежит в
//! [`World`], едет в снапшоте и в state-hash (CLAUDE.md п. 4).
//!
//! Связаны они гашением: буферы адресуются НОМЕРАМИ зон, поэтому перекройка
//! карты СТЕНОЙ (тег 95 — единственное, что режет топологию: порог 90
//! пропускает здания с тегом 80) выбрасывает и граф, и буферы одним движением
//! ([`World::invalidate_passability_cells`]), а заход ИИ того же тика считает буферы
//! заново — ровно как `_misc_BaseTopologyUpdate` зовёт `TopologyUpdate` и
//! СРАЗУ следом `_misc_CalcPlayerZonesDist(-1)` (`misc.script:5265-5266`), не
//! дожидаясь таймера разноса. Обычное здание зон не касается вовсе, поэтому и
//! буферы у него не отнимаются: иначе бот, заложивший котлован посреди
//! собственного захода, дочитывал бы заход по пустым буферам.

use crate::fx::{Fx, V2};
use crate::map::{half_cell_center, half_cell_of, Map};
use crate::topology::Topology;
use crate::world::{World, MAX_PLAYERS};
use serde::{Deserialize, Serialize};

/// Номер зоны. Сплошной `0..count`, как `GetZonesCount` оригинала.
pub type ZoneId = u16;

/// «Точка вне всех зон»: `TopologyGetZoneIndex` возвращает −1, и все
/// вызывающие это проверяют (спека §4.2).
pub const NONE_ZONE: ZoneId = ZoneId::MAX;

/// `SetConnectionRadius(gc_top_EffectDist) = 3` (`init.script:92`, `global:148`)
/// — глубина списка связей в шагах графа.
pub const CONNECTION_RADIUS: u8 = 3;

/// `gc_top_ZoneWeight = 10` (`global:141`) — базовая цена шага по зоне в
/// безопасном маршруте (`player.script:2073-2086`).
pub const ZONE_WEIGHT: i32 = 10;

/// `gc_top_UnitDanger = 1` (`global:142`) — вклад боевого юнита.
const UNIT_DANGER: i32 = 1;

/// `gc_top_BuildAttract = 1` (`global:143`) — вклад захватываемого объекта или
/// башни.
const BUILD_ATTRACT: i32 = 1;

/// `gc_progress_TimeProgressTopZones = 100·0.02 = 2 с` = 40 тиков
/// (`global:145, 1496`, спека §5.4) — период разноса опасности.
pub const GLOBAL_TICK: u64 = 40;

/// `gc_obj_usage_tower = 5` (`_unit_GetAttract`, `unit.script:178`) — число
/// живёт в [`crate::building::USAGE_TOWER`], здесь только имя.
pub(crate) use crate::building::USAGE_TOWER;

/// Восемь соседей полуклетки; порядок фиксирован ради детерминизма (тот же,
/// что у заливки регионов [`crate::topology`]).
const NB8: [(i32, i32); 8] = [
    (1, 0),
    (-1, 0),
    (0, 1),
    (0, -1),
    (1, 1),
    (1, -1),
    (-1, 1),
    (-1, -1),
];

/// Размер зоны в ТАЙЛАХ: `Round(√(W·H)·15/320)` (`miscext2.script:1613-1623`).
///
/// Считается нацело: `√(W·H)·15 = √(W·H·225)`, поэтому искомое — округление
/// `√a / 320` при `a = W·H·225`. `Round` Паскаля банковский (спека §11.7),
/// значит ровная половина (`√a = 320k + 160`, карта 480) идёт к ЧЁТНОМУ: 22, а
/// не 23. Ниже единицы размер не опускается — иначе решётка выродилась бы.
pub fn zone_size_tiles(width: u32, height: u32) -> i32 {
    let a = u64::from(width) * u64::from(height) * 225;
    let s = a.isqrt(); // floor(√a)
    let mut k = (s + 160) / 320;
    // Ровно .5: √a целое и равно 320·(k−1) + 160.
    if s * s == a && (s + 160) % 320 == 0 && k > 0 {
        let lower = k - 1;
        if lower % 2 == 0 {
            k = lower;
        }
    }
    (k as i32).max(1)
}

/// Одна зона: связная компонента проходимых полуклеток внутри ячейки решётки.
#[derive(Clone, Debug)]
pub struct Zone {
    /// Регион ([`crate::topology`]), которому принадлежит зона целиком.
    pub region: u16,
    /// Центр (`GetZoneCenterByIndex`) — центр полуклетки зоны, ближайшей к
    /// центроиду (расхождение 3 в шапке модуля). Всегда проходим.
    pub center: V2,
    /// Габарит в полуклетках (`GetZoneExtents`): `(min_hx, min_hz)`.
    pub min: (i32, i32),
    /// Габарит в полуклетках: `(max_hx, max_hz)` включительно.
    pub max: (i32, i32),
    /// Число полуклеток зоны.
    pub cells: u32,
    /// Смежные зоны (`GetZoneNeighbour*`), по возрастанию номера.
    pub neighbours: Vec<ZoneId>,
    /// Связи (`GetZoneConnection*`) — зоны в радиусе [`CONNECTION_RADIUS`] с
    /// целой дистанцией, отсортированы по `(conDist, номер)`; первая — сама
    /// зона с `conDist = 0` (спека §4.3).
    pub connections: Vec<(ZoneId, u8)>,
}

/// Граф зон карты. Производные данные: чистая функция [`Map`] и
/// [`Topology`], в снапшот не идёт.
#[derive(Clone, Debug, Default)]
pub struct ZoneGraph {
    half_w: i32,
    half_h: i32,
    /// Сторона ячейки решётки в ПОЛУКЛЕТКАХ (= `2 · zone_size_tiles`).
    side: i32,
    built: bool,
    /// Номер зоны полуклетки; [`NONE_ZONE`] у непроходимой. Row-major `2W×2H`.
    zone_of: Vec<ZoneId>,
    zones: Vec<Zone>,
}

impl ZoneGraph {
    /// Пометить недействительным: проходимость карты изменилась. Зовётся там
    /// же, где [`Topology::invalidate`].
    pub fn invalidate(&mut self) {
        self.built = false;
    }

    /// Пересчитать, если устарел. Идемпотентна.
    pub fn ensure(&mut self, map: &Map, topo: &Topology) {
        if !self.built || self.half_w != map.half_width() || self.half_h != map.half_height() {
            self.rebuild(map, topo);
        }
    }

    /// Полный пересчёт: разбиение → габариты и центры → соседи → связи.
    fn rebuild(&mut self, map: &Map, topo: &Topology) {
        let (w, h) = (map.half_width(), map.half_height());
        self.half_w = w;
        self.half_h = h;
        self.side = 2 * zone_size_tiles(map.width(), map.height());
        self.zone_of = vec![NONE_ZONE; map.half_cells()];
        self.zones = Vec::new();
        self.split(topo);
        self.place_centers();
        self.link_neighbours();
        self.build_connections();
        self.built = true;
    }

    /// Разбиение (вариант (а) спеки §11.1): по ячейкам решётки в порядке
    /// `cz` снаружи, `cx` внутри; внутри ячейки — обход `hz` снаружи, `hx`
    /// внутри, каждая непомеченная проходимая полуклетка открывает зону, и
    /// волна не выходит ни за ячейку решётки, ни за свой регион. Отсюда
    /// стабильность нумерации.
    fn split(&mut self, topo: &Topology) {
        let (w, h) = (self.half_w, self.half_h);
        let side = self.side;
        let mut stack: Vec<(i32, i32)> = Vec::new();
        let mut cz0 = 0;
        while cz0 < h {
            let cz1 = (cz0 + side).min(h);
            let mut cx0 = 0;
            while cx0 < w {
                let cx1 = (cx0 + side).min(w);
                for z0 in cz0..cz1 {
                    for x0 in cx0..cx1 {
                        let i0 = self.idx(x0, z0);
                        if self.zone_of[i0] != NONE_ZONE {
                            continue;
                        }
                        let Some(region) = topo.region_at_cell(x0, z0) else {
                            continue;
                        };
                        // Потолок нумерации: [`NONE_ZONE`] занят под «нет
                        // зоны». Недостижим на любой играбельной карте.
                        if self.zones.len() >= NONE_ZONE as usize {
                            return;
                        }
                        let id = self.zones.len() as ZoneId;
                        let mut zone = Zone {
                            region,
                            center: V2::ZERO,
                            min: (x0, z0),
                            max: (x0, z0),
                            cells: 0,
                            neighbours: Vec::new(),
                            connections: Vec::new(),
                        };
                        self.zone_of[i0] = id;
                        stack.push((x0, z0));
                        while let Some((cx, cz)) = stack.pop() {
                            zone.cells += 1;
                            zone.min.0 = zone.min.0.min(cx);
                            zone.min.1 = zone.min.1.min(cz);
                            zone.max.0 = zone.max.0.max(cx);
                            zone.max.1 = zone.max.1.max(cz);
                            for (dx, dz) in NB8 {
                                let (nx, nz) = (cx + dx, cz + dz);
                                if nx < cx0 || nx >= cx1 || nz < cz0 || nz >= cz1 {
                                    continue;
                                }
                                let ni = self.idx(nx, nz);
                                if self.zone_of[ni] != NONE_ZONE {
                                    continue;
                                }
                                if topo.region_at_cell(nx, nz) != Some(region) {
                                    continue;
                                }
                                self.zone_of[ni] = id;
                                stack.push((nx, nz));
                            }
                        }
                        self.zones.push(zone);
                    }
                }
                cx0 += side;
            }
            cz0 += side;
        }
    }

    /// Центр зоны: полуклетка компоненты, ближайшая к центроиду (расхождение 3
    /// в шапке модуля). Сравнение целочисленное — расстояние до центроида
    /// `sum/count` умножено на `count`, порядок тот же.
    fn place_centers(&mut self) {
        let n = self.zones.len();
        if n == 0 {
            return;
        }
        // Суммы координат полуклеток зоны.
        let mut sum: Vec<(i64, i64)> = vec![(0, 0); n];
        for hz in 0..self.half_h {
            for hx in 0..self.half_w {
                let z = self.zone_of[self.idx(hx, hz)];
                if z != NONE_ZONE {
                    let s = &mut sum[z as usize];
                    s.0 += i64::from(hx);
                    s.1 += i64::from(hz);
                }
            }
        }
        // Второй проход: ближайшая к центроиду клетка (ничья — первой по
        // обходу `hz` снаружи, `hx` внутри).
        let mut best: Vec<Option<(i64, i32, i32)>> = vec![None; n];
        for hz in 0..self.half_h {
            for hx in 0..self.half_w {
                let z = self.zone_of[self.idx(hx, hz)];
                if z == NONE_ZONE {
                    continue;
                }
                let zi = z as usize;
                let count = i64::from(self.zones[zi].cells);
                let (sx, sz) = sum[zi];
                let dx = i64::from(hx) * count - sx;
                let dz = i64::from(hz) * count - sz;
                let d = dx * dx + dz * dz;
                if best[zi].is_none_or(|(bd, _, _)| d < bd) {
                    best[zi] = Some((d, hx, hz));
                }
            }
        }
        for (zi, b) in best.iter().enumerate() {
            if let Some((_, hx, hz)) = *b {
                self.zones[zi].center = half_cell_center(hx, hz);
            }
        }
    }

    /// Соседи: пара 8-смежных полуклеток из разных зон ОДНОГО региона.
    /// Проверяются четыре направления из восьми (остальные дают ту же пару).
    fn link_neighbours(&mut self) {
        const HALF: [(i32, i32); 4] = [(1, 0), (0, 1), (1, 1), (1, -1)];
        let mut links: Vec<Vec<ZoneId>> = vec![Vec::new(); self.zones.len()];
        for hz in 0..self.half_h {
            for hx in 0..self.half_w {
                let a = self.zone_of[self.idx(hx, hz)];
                if a == NONE_ZONE {
                    continue;
                }
                for (dx, dz) in HALF {
                    let (nx, nz) = (hx + dx, hz + dz);
                    if nx < 0 || nz < 0 || nx >= self.half_w || nz >= self.half_h {
                        continue;
                    }
                    let b = self.zone_of[self.idx(nx, nz)];
                    if b == NONE_ZONE || b == a {
                        continue;
                    }
                    if self.zones[a as usize].region != self.zones[b as usize].region {
                        continue;
                    }
                    links[a as usize].push(b);
                    links[b as usize].push(a);
                }
            }
        }
        for (zi, mut l) in links.into_iter().enumerate() {
            l.sort_unstable();
            l.dedup();
            self.zones[zi].neighbours = l;
        }
    }

    /// Связи: волна по соседям на глубину [`CONNECTION_RADIUS`], своя зона
    /// первой с `conDist = 0`; порядок — по возрастанию `(conDist, номер)`
    /// (спека §4.3).
    fn build_connections(&mut self) {
        let n = self.zones.len();
        let mut dist: Vec<u8> = vec![u8::MAX; n];
        for start in 0..n {
            let mut out: Vec<(ZoneId, u8)> = vec![(start as ZoneId, 0)];
            dist[start] = 0;
            let mut head = 0;
            while head < out.len() {
                let (z, d) = out[head];
                head += 1;
                if d >= CONNECTION_RADIUS {
                    continue;
                }
                for &nb in &self.zones[z as usize].neighbours {
                    if dist[nb as usize] == u8::MAX {
                        dist[nb as usize] = d + 1;
                        out.push((nb, d + 1));
                    }
                }
            }
            for &(z, _) in &out {
                dist[z as usize] = u8::MAX;
            }
            // Волна кладёт зоны по неубыванию `conDist`; внутри одной
            // дистанции упорядочиваем по номеру — детерминизм не зависит от
            // порядка соседей.
            out.sort_unstable_by_key(|&(z, d)| (d, z));
            self.zones[start].connections = out;
        }
    }

    fn idx(&self, hx: i32, hz: i32) -> usize {
        hz as usize * self.half_w as usize + hx as usize
    }

    /// Число зон (`GetZonesCount`).
    pub fn count(&self) -> usize {
        self.zones.len()
    }

    /// Зона по номеру; [`None`] — номера нет
    /// (`TopologyGetZoneBufferByIndex = nil`).
    pub fn zone(&self, id: ZoneId) -> Option<&Zone> {
        self.zones.get(id as usize)
    }

    /// Сторона ячейки решётки в полуклетках (для тестов и отладки).
    pub fn lattice_side(&self) -> i32 {
        self.side
    }

    /// Зона полуклетки; [`None`] у непроходимой.
    pub fn zone_at_cell(&self, hx: i32, hz: i32) -> Option<ZoneId> {
        if hx < 0 || hz < 0 || hx >= self.half_w || hz >= self.half_h {
            return None;
        }
        let z = self.zone_of[self.idx(hx, hz)];
        (z != NONE_ZONE).then_some(z)
    }

    /// Зона точки (`TopologyGetZoneIndex`, спека §4.2): [`None`] = −1
    /// оригинала.
    pub fn zone_at(&self, pos: V2) -> Option<ZoneId> {
        let (hx, hz) = half_cell_of(pos);
        self.zone_at_cell(hx, hz)
    }

    /// Центр зоны точки — куда идти армии «на центр зоны» (спека §6.4 п. 9).
    pub fn center_of(&self, id: ZoneId) -> Option<V2> {
        self.zone(id).map(|z| z.center)
    }

    /// Маршрут по зонам: `[from … to]`, включая оба конца; [`None`] —
    /// недостижимо. Волна по соседям, списки соседей отсортированы, поэтому
    /// маршрут детерминирован.
    ///
    /// **Порядок наш, не оригинала.** У движка track-points зоны идут от цели
    /// запроса к своей зоне (спека §6.2, вывод средней уверенности), и
    /// `_ai_GetNextZone` берёт предпоследнюю точку. У нас список идёт от СВОЕЙ
    /// зоны к цели, а «следующий шаг» — [`ZoneGraph::next_zone`]: та же
    /// величина без зависимости от невыясненного порядка (спека §11.9).
    pub fn zone_path(&self, from: ZoneId, to: ZoneId) -> Option<Vec<ZoneId>> {
        if self.zone(from).is_none() || self.zone(to).is_none() {
            return None;
        }
        if from == to {
            return Some(vec![from]);
        }
        let n = self.zones.len();
        let mut prev: Vec<ZoneId> = vec![NONE_ZONE; n];
        let mut queue: Vec<ZoneId> = vec![from];
        prev[from as usize] = from;
        let mut head = 0;
        while head < queue.len() {
            let z = queue[head];
            head += 1;
            for &nb in &self.zones[z as usize].neighbours {
                if prev[nb as usize] != NONE_ZONE {
                    continue;
                }
                prev[nb as usize] = z;
                if nb == to {
                    // Разворот цепочки предков: [from … to].
                    let mut path = vec![to];
                    let mut cur = to;
                    while cur != from {
                        cur = prev[cur as usize];
                        path.push(cur);
                    }
                    path.reverse();
                    return Some(path);
                }
                queue.push(nb);
            }
        }
        None
    }

    /// Следующая зона на пути к цели (`_ai_GetNextZone`, `warai.inc:1205-1212`):
    /// сама цель, если она соседняя; [`None`], если недостижима или уже здесь.
    pub fn next_zone(&self, from: ZoneId, to: ZoneId) -> Option<ZoneId> {
        if from == to {
            return None;
        }
        self.zone_path(from, to)?.get(1).copied()
    }

    /// `TopologyGetZoneSize` — сторона зоны в ТАЙЛАХ (у нас решётка хранит её
    /// в полуклетках, отсюда деление).
    ///
    /// Единицы — открытый вопрос спеки (`topology.md` §11.2: «тайлы или
    /// полуклетки не установлено»); ядро с самого начала считает
    /// [`zone_size_tiles`] тайлами, и здесь та же трактовка.
    pub fn zone_size(&self) -> i32 {
        self.side / 2
    }

    /// `gc_ai_ApproachDist` (`WAI:8`) = `1 · gc_ai_ZoneSizeFactor · ZoneSize`,
    /// для воды `gc_ai_WaterApproachDist` (`WAI:9`) = `2 · Factor · ZoneSize`,
    /// где `gc_ai_ZoneSizeFactor = 2` (`WAI:5`).
    pub fn approach_dist(&self, water: bool) -> Fx {
        let k = if water { 2 } else { 1 };
        Fx::from_num(k * 2 * self.zone_size())
    }

    /// `_ai_GetNextZone(stZone, endZone, water, reduce = false)`
    /// (`WAI:1193-1227`) — СЛЕДУЮЩАЯ зона марша армии.
    ///
    /// ```text
    /// stZone = endZone -> вернуть stZone                       WAI:1196-1197
    /// пути нет         -> −1 (армия стои́т)                     WAI:1195, 1200
    /// иначе: точка = PathLerp(endZone, ApproachDist, flip)     WAI:1222
    ///        вернуть зону этой точки                           WAI:1223
    /// ```
    ///
    /// **Куда отмеряется `ApproachDist` — от ЦЕЛИ, а не от меня.** Доказывает
    /// это БЛИЗНЕЦ с `flip = false`, а не соображения о смысле имён:
    /// `_ai_GetNextSafeZone` (`WAI:1342-1358`) помечает `NeedPath` ровно у
    /// `endZone` (`:1350`), гонит волну ОТ `stZone` (`:1353`) и лерпит с
    /// `flip = false` (`:1357`), а `flip = false` стартует с трек-точки 0
    /// (`misc.script:535-537`). Функция обязана вернуть следующую зону РЯДОМ С
    /// АРМИЕЙ, значит точка 0 — мой конец, значит `tpCount-1` — конец ЦЕЛИ,
    /// значит `flip = true` здесь отмеряет от цели. То же чтение подтверждает
    /// второй `flip = false` (`WAI:1327-1332`).
    ///
    /// Поэтому ломаная передаётся в [`Self::path_lerp`] РАЗВЁРНУТОЙ: наша
    /// функция отмеряет от `path[0]`.
    pub fn next_zone_toward(&self, from: ZoneId, to: ZoneId, water: bool) -> Option<ZoneId> {
        if from == to {
            return Some(from);
        }
        let mut path = self.zone_path(from, to)?;
        path.reverse();
        let p = self.path_lerp(&path, self.approach_dist(water))?;
        self.zone_at(p)
    }

    /// `TopologyGetZonesGraphDist(a, b, maxDist)` (спека §6.3): число шагов по
    /// графу зон, `−1` = недостижимо. `max_dist < 0` — без ограничения; иначе
    /// волна не идёт глубже `max_dist` и «дальше» тоже даёт `−1`.
    ///
    /// **Шаг — по СОСЕДЯМ, а не по связям.** Спека §11.8 честно говорит, что
    /// из скриптов не выводится, по чему движок ведёт волну: по смежным зонам
    /// (`GetZoneNeighbour*`) или по списку связей (`conDist`, радиус
    /// [`CONNECTION_RADIUS`]). Выбраны соседи: у нас связь и есть волна по
    /// соседям, обрезанная радиусом (`build_connections`), так
    /// что внутри радиуса 3 обе метрики совпадают ЧИСЛО В ЧИСЛО, а соседи
    /// вдобавок дают осмысленный ответ дальше него. Цена ошибки — только на
    /// дистанциях > 3: волна по спискам связей (шаг = одна связь) дала бы там
    /// примерно втрое меньше, а прямое чтение `conDist` — `−1`.
    pub fn graph_dist(&self, a: ZoneId, b: ZoneId, max_dist: i32) -> i32 {
        if self.zone(a).is_none() || self.zone(b).is_none() {
            return -1;
        }
        if a == b {
            return 0;
        }
        let n = self.zones.len();
        let mut seen = vec![false; n];
        let mut queue: Vec<(ZoneId, i32)> = vec![(a, 0)];
        seen[a as usize] = true;
        let mut head = 0;
        while head < queue.len() {
            let (z, d) = queue[head];
            head += 1;
            if max_dist >= 0 && d >= max_dist {
                continue;
            }
            for &nb in &self.zones[z as usize].neighbours {
                if seen[nb as usize] {
                    continue;
                }
                if nb == b {
                    return d + 1;
                }
                seen[nb as usize] = true;
                queue.push((nb, d + 1));
            }
        }
        -1
    }

    /// Пройти по ломаной центров зон маршрута `dist` МИРОВЫХ единиц от своего
    /// конца (`_misc_TopZonePathLerp(…, flip = true)`, `misc.script:514-582`):
    /// «отойти от моей позиции в сторону цели». Короткий маршрут отдаёт
    /// последнюю точку (`misc.script:571-579`); точка, попавшая вне всех зон,
    /// заменяется узлом ломаной (`:553-557`).
    pub fn path_lerp(&self, path: &[ZoneId], dist: Fx) -> Option<V2> {
        let mut pts = path.iter().filter_map(|&z| self.center_of(z));
        let mut cur = pts.next()?;
        let mut left = dist.max(Fx::ZERO);
        for next in pts {
            let seg = (next - cur).len();
            if seg <= Fx::ZERO {
                cur = next;
                continue;
            }
            if left <= seg {
                let p = cur + (next - cur).scale(left / seg);
                // Точка между центрами могла лечь на стену — тогда узел.
                return Some(if self.zone_at(p).is_some() { p } else { next });
            }
            left -= seg;
            cur = next;
        }
        Some(cur)
    }

    /// `TopologyGetPathDistance(x1,z1,x2,z2)` (спека §6.3) — длина пути в
    /// МИРОВЫХ единицах; [`None`] = пути нет.
    ///
    /// Меряется по ломаной «точка → центры промежуточных зон → точка»
    /// (расхождение 7 в шапке модуля). Внутри одной зоны — прямая, потому что
    /// зона связна.
    pub fn path_distance(&self, from: V2, to: V2) -> Option<Fx> {
        let (a, b) = (self.zone_at(from)?, self.zone_at(to)?);
        if a == b {
            return Some((to - from).len());
        }
        let path = self.zone_path(a, b)?;
        let mut total = Fx::ZERO;
        let mut cur = from;
        // Центр СВОЕЙ зоны пропускаем (мы уже в ней), центр целевой — тоже
        // (цель конкретнее её центра).
        for &z in &path[1..path.len() - 1] {
            let c = self.center_of(z)?;
            total += (c - cur).len();
            cur = c;
        }
        Some(total + (to - cur).len())
    }
}

/// Буфер одной зоны (`TTopZone`, `classes.script:4530-4537`).
///
/// У оригинала массивы на 13 слотов (`gc_MaxPlayerCount = 12`, индексы 0..12);
/// у нас — [`MAX_PLAYERS`] = 12, столько же, сколько слотов в партии.
/// Полей `changeDanger`/`changeAttract`/`changed` нет: дельты не копятся, буфер
/// пересчитывается целиком (расхождение 4 в шапке модуля).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZoneInfo {
    /// `danger[pl]` — опасность от юнитов игрока `pl`, с затуханием по связям.
    pub danger: [Fx; MAX_PLAYERS],
    /// `attract[pl]` — привлекательность (захватываемое, башни); не растекается.
    pub attract: [Fx; MAX_PLAYERS],
    /// `centerDist[pl]` — шагов по графу до зоны центра игрока; `−1`, если
    /// центра нет или он недостижим (у оригинала это `tpCount−1 = −1` при
    /// пустом маршруте, `misc.script:5251-5252`).
    pub center_dist: [i16; MAX_PLAYERS],
}

impl Default for ZoneInfo {
    fn default() -> Self {
        ZoneInfo {
            danger: [Fx::ZERO; MAX_PLAYERS],
            attract: [Fx::ZERO; MAX_PLAYERS],
            center_dist: [-1; MAX_PLAYERS],
        }
    }
}

/// Буферы всех зон — СОСТОЯНИЕ ИИ (в снапшоте и state-hash). Длина равна числу
/// зон текущего графа; при перекройке карты пересчитывается целиком.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZoneState {
    #[serde(default)]
    zones: Vec<ZoneInfo>,
}

impl ZoneState {
    /// Буфер зоны; [`None`] — `TopologyGetZoneBufferByIndex = nil`.
    pub fn get(&self, id: ZoneId) -> Option<&ZoneInfo> {
        self.zones.get(id as usize)
    }

    /// Число буферов (= числу зон после последнего пересчёта).
    pub fn len(&self) -> usize {
        self.zones.len()
    }

    /// Пуст ли (мир без ботов не считает зоны вовсе).
    pub fn is_empty(&self) -> bool {
        self.zones.is_empty()
    }

    /// Выбросить буферы: стена перекроила карту, номера зон поехали, и старые
    /// буферы описывают чужие зоны. Зовётся из
    /// [`World::invalidate_passability_cells`] вместе с гашением графа — как у
    /// оригинала `_misc_BaseTopologyUpdate` считает `_misc_CalcPlayerZonesDist`
    /// сразу за `TopologyUpdate` (`misc.script:5265-5266`), а не по таймеру.
    /// Заполнит их обратно [`refresh`] в заходе ИИ того же тика.
    pub(crate) fn invalidate(&mut self) {
        self.zones.clear();
    }
}

/// Пересчёт буферов зон: опасность, привлекательность, `centerDist`.
///
/// Зовётся из [`crate::ai::run`] раз в [`GLOBAL_TICK`] тиков и при
/// рассинхроне длины (первый заход, перекроенная карта). Полный пересчёт
/// вместо накопления дельт — расхождение 4 в шапке модуля.
pub(crate) fn refresh(w: &mut World) {
    let mut graph = std::mem::take(&mut w.scratch.zones);
    let mut topo = std::mem::take(&mut w.scratch.topology);
    topo.ensure(&w.map);
    graph.ensure(&w.map, &topo);

    let n = graph.count();
    let mut info = vec![ZoneInfo::default(); n];

    // ---- Вклады: опасность юнитов и привлекательность объектов -------------
    // Сначала копим по СВОЕЙ зоне (`changeDanger` оригинала), потом разносим
    // по связям — так цена не зависит от числа юнитов в одной зоне.
    let mut src: Vec<[i32; MAX_PLAYERS]> = vec![[0; MAX_PLAYERS]; n];
    for u in &w.units {
        if !u.is_playable() {
            continue;
        }
        let owner = u.owner as usize;
        if owner >= MAX_PLAYERS {
            continue;
        }
        let class = &w.classes[u.class as usize];
        // `_unit_GetDanger` (`unit.script:158-171`): крестьянин и священник —
        // ноль (офицер и барабанщик — долг, расхождение 6).
        if class.usage == crate::class::USAGE_PEASANT || class.bpriest {
            continue;
        }
        if let Some(z) = graph.zone_at(u.pos) {
            src[z as usize][owner] += UNIT_DANGER;
        }
        // `_unit_GetAttract` (`unit.script:175-182`): захватываемый юнит.
        // Привлекательность не растекается по связям
        // (`misc.script:2861-2866`) — она прибавляется только своей зоне.
        if class.bcapture {
            if let Some(z) = graph.zone_at(u.pos) {
                info[z as usize].attract[owner] += Fx::from_num(BUILD_ATTRACT);
            }
        }
    }
    for b in &w.buildings {
        if !b.alive {
            continue;
        }
        let owner = b.owner as usize;
        if owner >= MAX_PLAYERS {
            continue;
        }
        let bc = &w.building_classes[b.class as usize];
        if !(bc.bcapture || bc.usage == USAGE_TOWER) {
            continue;
        }
        if let Some(z) = graph.zone_at(b.pos()) {
            info[z as usize].attract[owner] += Fx::from_num(BUILD_ATTRACT);
        }
    }

    // ---- Разнос опасности по связям: `Δ·0.5^conDist` ----------------------
    for (zi, delta) in src.iter().enumerate() {
        if delta.iter().all(|&d| d == 0) {
            continue;
        }
        let Some(zone) = graph.zone(zi as ZoneId) else {
            continue;
        };
        for &(con, dist) in &zone.connections {
            let factor = decay(dist);
            for (pl, &d) in delta.iter().enumerate() {
                if d != 0 {
                    info[con as usize].danger[pl] += Fx::from_num(d) * factor;
                }
            }
        }
    }

    // ---- `centerDist[pl]` — шагов до зоны центра игрока -------------------
    // Центр есть только у бота (`aidata.centerX/centerZ`, у нас
    // [`crate::ai::AiState::center`]); у человека остаётся −1.
    for pl in 0..MAX_PLAYERS {
        let p = w.player(pl as u8);
        if !p.is_bot() || !p.ai().center_found {
            continue;
        }
        let Some(center_zone) = graph.zone_at(p.ai().center) else {
            continue;
        };
        // Волна от зоны центра: расстояние до неё и есть `centerDist`.
        let mut queue: Vec<(ZoneId, i16)> = vec![(center_zone, 0)];
        info[center_zone as usize].center_dist[pl] = 0;
        let mut head = 0;
        while head < queue.len() {
            let (z, d) = queue[head];
            head += 1;
            let Some(zone) = graph.zone(z) else { continue };
            for &nb in &zone.neighbours {
                if info[nb as usize].center_dist[pl] < 0 {
                    info[nb as usize].center_dist[pl] = d + 1;
                    queue.push((nb, d + 1));
                }
            }
        }
    }

    w.set_zone_state(ZoneState { zones: info });
    w.scratch.topology = topo;
    w.scratch.zones = graph;
}

/// `0.5^conDist` (`gc_top_DangerDecFactor = 0.5`, `global:146`) — точные
/// величины Q32.32 для дистанций 0..[`CONNECTION_RADIUS`].
fn decay(dist: u8) -> Fx {
    let mut f = Fx::ONE;
    for _ in 0..dist {
        f /= 2;
    }
    f
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::{Map, TAG_WATER};

    fn graph(map: &Map) -> ZoneGraph {
        let mut topo = Topology::default();
        topo.ensure(map);
        let mut g = ZoneGraph::default();
        g.ensure(map, &topo);
        g
    }

    fn at(x: i32, z: i32) -> V2 {
        V2::new(Fx::from_num(x), Fx::from_num(z))
    }

    /// Формула `Round(√(W·H)·15/320)` (`miscext2.script:1616-1618`, спека §4.2)
    /// на четырёх табличных картах §8 + банковское округление 22.5 (§11.7).
    #[test]
    fn zone_size_matches_table() {
        assert_eq!(zone_size_tiles(256, 256), 12);
        assert_eq!(zone_size_tiles(320, 320), 15);
        assert_eq!(zone_size_tiles(480, 480), 22, "Round(22.5) банковский → 22");
        assert_eq!(zone_size_tiles(640, 640), 30);
        // Прямоугольная карта: считается по площади, а не по стороне.
        assert_eq!(zone_size_tiles(320, 640), zone_size_tiles(640, 320));
        // Крошечная карта не вырождает решётку.
        assert_eq!(zone_size_tiles(4, 4), 1);
    }

    /// Разбиение варианта (а) §11.1: открытое поле режется решёткой
    /// `zonesize × zonesize` тайлов, по одной зоне на ячейку, и число зон
    /// равно числу ячеек.
    #[test]
    fn open_field_splits_into_lattice() {
        // 8×8 тайлов: zonesize = 1 тайл = 2 полуклетки → 8×8 = 64 зоны.
        let map = Map::open(8, 8);
        let g = graph(&map);
        assert_eq!(g.lattice_side(), 2);
        assert_eq!(g.count(), 64);
        // Зона точки — та же, что у соседней полуклетки того же тайла.
        let z = g.zone_at(at(3, 4)).expect("зона есть");
        assert_eq!(g.zone_at_cell(6, 8), Some(z));
        assert_eq!(g.zone_at_cell(7, 9), Some(z));
        // И другая у следующего тайла.
        assert_ne!(g.zone_at_cell(8, 8), Some(z));
        // Габарит зоны — ровно ячейка решётки (`GetZoneExtents`).
        let zone = g.zone(z).expect("буфер зоны");
        assert_eq!((zone.min, zone.max), ((6, 8), (7, 9)));
        assert_eq!(zone.cells, 4);
        // Вне карты зоны нет (−1 оригинала).
        assert_eq!(g.zone_at(at(-1, 0)), None);
    }

    /// Одна ячейка решётки может дать НЕСКОЛЬКО зон (§11.1, вариант (а)):
    /// стена поперёк ячейки делит её на две компоненты, и обе — свои зоны.
    #[test]
    fn wall_splits_one_lattice_cell_in_two() {
        let map = Map::open(48, 48); // zonesize = 2 тайла = 4 полуклетки
        let before = graph(&map);
        assert_eq!(before.lattice_side(), 4);
        let cells = before.count();

        let mut wmap = Map::open(48, 48);
        // Стена по всей высоте столбца полуклеток hx = 2 — он лежит ВНУТРИ
        // первого столбца ячеек решётки (0..3).
        for hz in 0..wmap.half_height() {
            wmap.add_occupancy_tagged(2, hz, 1, true);
        }
        let after = graph(&wmap);
        // Каждая ячейка первого столбца решётки распалась надвое (клетки
        // hx=0,1 и hx=3), стена съела столбец hx=2.
        assert_eq!(after.count(), cells + wmap.half_height() as usize / 4);
        assert_ne!(after.zone_at_cell(0, 0), after.zone_at_cell(3, 0));
        assert_eq!(after.zone_at_cell(2, 0), None, "клетка стены вне зон");
    }

    /// Соседи (`GetZoneNeighbour*`) — только смежные зоны ОДНОГО региона;
    /// стена соседство разрывает (спека §4.3: волна не пересекает
    /// непроходимое).
    #[test]
    fn neighbours_are_adjacent_and_stop_at_wall() {
        let map = Map::open(8, 8); // зона = тайл
        let g = graph(&map);
        let z = g.zone_at(at(3, 3)).unwrap();
        let nb = &g.zone(z).unwrap().neighbours;
        assert_eq!(
            nb.len(),
            8,
            "внутренняя зона — восемь соседей (8-связность)"
        );
        assert!(nb.windows(2).all(|w| w[0] < w[1]), "соседи по возрастанию");
        let corner = g.zone_at(at(0, 0)).unwrap();
        assert_eq!(g.zone(corner).unwrap().neighbours.len(), 3);

        // Стена поперёк всей карты: зоны по разные стороны — не соседи.
        let mut wmap = Map::open(8, 8);
        for hz in 0..wmap.half_height() {
            wmap.add_occupancy_tagged(8, hz, 1, true);
        }
        let wg = graph(&wmap);
        let left = wg.zone_at(at(3, 3)).unwrap();
        let right = wg.zone_at(at(5, 3)).unwrap();
        assert!(!wg.zone(left).unwrap().neighbours.contains(&right));
        assert_eq!(wg.graph_dist(left, right, -1), -1, "через стену пути нет");
    }

    /// Связи (`GetZoneConnection*`): радиус 3, своя зона первой с `conDist = 0`,
    /// порядок по возрастанию `conDist` (спека §4.3).
    #[test]
    fn connections_within_radius_sorted_by_dist() {
        let map = Map::open(16, 16); // zonesize = 1 тайл → решётка 16×16 зон
        let g = graph(&map);
        let z = g.zone_at(at(7, 7)).unwrap();
        let cons = &g.zone(z).unwrap().connections;
        assert_eq!(cons[0], (z, 0), "своя зона первая, conDist = 0");
        assert!(
            cons.windows(2).all(|w| w[0].1 <= w[1].1),
            "связи по возрастанию conDist"
        );
        assert!(
            cons.iter().all(|&(_, d)| d <= CONNECTION_RADIUS),
            "глубже радиуса связей нет"
        );
        // 8-связная решётка: в радиусе 3 — квадрат 7×7 вокруг своей зоны.
        assert_eq!(cons.len(), 7 * 7);
        // Дистанция связи = дистанции в графе.
        for &(c, d) in cons {
            assert_eq!(g.graph_dist(z, c, -1), i32::from(d));
        }
    }

    /// Маршрут по зонам и `graph_dist` с потолком (`maxDist` из §6.3).
    #[test]
    fn path_and_graph_dist() {
        let map = Map::open(8, 8); // зона = тайл
        let g = graph(&map);
        let a = g.zone_at(at(0, 0)).unwrap();
        let b = g.zone_at(at(7, 0)).unwrap();
        let path = g.zone_path(a, b).expect("маршрут есть");
        assert_eq!(path.first(), Some(&a), "маршрут начинается СВОЕЙ зоной");
        assert_eq!(path.last(), Some(&b));
        assert_eq!(path.len(), 8);
        assert_eq!(g.graph_dist(a, b, -1), 7);
        // Потолок волны: дальше `maxDist` — «недостижимо» (−1).
        assert_eq!(g.graph_dist(a, b, 4), -1);
        assert_eq!(g.graph_dist(a, b, 7), 7);
        assert_eq!(g.graph_dist(a, a, -1), 0);
        // Следующий шаг — соседняя зона, а не цель.
        let next = g.next_zone(a, b).expect("следующая зона");
        assert_eq!(next, path[1]);
        assert_eq!(g.graph_dist(a, next, -1), 1);
        assert_eq!(g.next_zone(a, a), None);
    }

    /// Вода и суша — разные регионы, значит разные зоны и НЕ соседи; путь
    /// сухопутной армии через пролив не строится.
    #[test]
    fn water_zones_are_separate() {
        let mut map = Map::open(12, 6);
        for hz in 0..map.half_height() {
            for hx in 10..=13 {
                map.set_tag_both(hx, hz, TAG_WATER);
            }
        }
        let g = graph(&map);
        let land = g.zone_at(at(2, 2)).unwrap();
        let far = g.zone_at(at(9, 2)).unwrap();
        let water = g.zone_at(at(6, 2)).unwrap();
        assert_ne!(g.zone(land).unwrap().region, g.zone(water).unwrap().region);
        assert_eq!(g.graph_dist(land, water, -1), -1);
        assert_eq!(g.graph_dist(land, far, -1), -1, "берег режет граф");
    }

    /// Нумерация зон стабильна: пересчёт от той же карты даёт те же номера
    /// (детерминизм реджойна — граф в снапшот не едет, а восстанавливается).
    #[test]
    fn numbering_is_stable_across_rebuilds() {
        let mut map = Map::open(16, 12);
        map.add_occupancy_tagged(5, 5, 1, true);
        let a = graph(&map);
        let b = graph(&map);
        assert_eq!(a.count(), b.count());
        for hz in 0..map.half_height() {
            for hx in 0..map.half_width() {
                assert_eq!(a.zone_at_cell(hx, hz), b.zone_at_cell(hx, hz));
            }
        }
    }

    /// Центр зоны всегда ПРОХОДИМ (расхождение 3): даже когда центроид
    /// компоненты лежит на стене.
    #[test]
    fn zone_center_is_passable() {
        let mut map = Map::open(16, 16);
        // Дырка в середине ячейки решётки: центроид подковы попадёт в стену.
        map.add_occupancy_tagged(5, 5, 1, true);
        map.add_occupancy_tagged(5, 6, 1, true);
        let g = graph(&map);
        for id in 0..g.count() as ZoneId {
            let c = g.zone(id).unwrap().center;
            assert_eq!(g.zone_at(c), Some(id), "центр зоны {id} лежит в ней самой");
        }
    }

    /// `path_distance`: в своей зоне — прямая, через стену — длиннее прямой,
    /// за глухой стеной — `None`.
    #[test]
    fn path_distance_respects_walls() {
        let map = Map::open(16, 16);
        let g = graph(&map);
        let straight = g.path_distance(at(1, 1), at(1, 3)).expect("путь есть");
        assert!(straight >= Fx::from_num(2), "не короче прямой");

        let mut wmap = Map::open(16, 16);
        // Стена с проходом у нижнего края: обход обязан удлинить путь.
        for hz in 0..wmap.half_height() - 4 {
            wmap.add_occupancy_tagged(16, hz, 1, true);
        }
        let wg = graph(&wmap);
        let around = wg.path_distance(at(7, 1), at(9, 1)).expect("обход есть");
        assert!(
            around > Fx::from_num(10),
            "путь в обход стены (={around}) много длиннее прямой (2)"
        );

        // Глухая стена во всю карту — пути нет.
        let mut cut = Map::open(16, 16);
        for hz in 0..cut.half_height() {
            cut.add_occupancy_tagged(16, hz, 1, true);
        }
        assert_eq!(graph(&cut).path_distance(at(7, 1), at(9, 1)), None);
    }

    /// `gc_ai_ApproachDist` (`WAI:8`) и `gc_ai_WaterApproachDist` (`WAI:9`) от
    /// `gc_ai_ZoneSizeFactor = 2` (`WAI:5`): `2·ZoneSize` и `4·ZoneSize`.
    #[test]
    fn approach_dist_is_two_zone_sizes() {
        let g = graph(&Map::open(64, 64));
        let side = Fx::from_num(g.zone_size());
        assert_eq!(g.approach_dist(false), side * 2, "пехота — 2 · ZoneSize");
        assert_eq!(g.approach_dist(true), side * 4, "вода — 4 · ZoneSize");
        assert_eq!(
            g.zone_size(),
            zone_size_tiles(64, 64),
            "сторона зоны в ТАЙЛАХ"
        );
    }

    /// `_ai_GetNextZone` (`WAI:1193-1227`): своя зона отдаёт саму себя
    /// (`:1196-1197`), недостижимая — [`None`] (`:1195`).
    #[test]
    fn next_zone_toward_handles_the_degenerate_cases() {
        let mut cut = Map::open(32, 32);
        for hz in 0..cut.half_height() {
            cut.add_occupancy_tagged(32, hz, 1, true);
        }
        let g = graph(&cut);
        let a = g.zone_at(at(4, 4)).expect("зона слева");
        let b = g.zone_at(at(28, 4)).expect("зона справа");
        assert_eq!(g.next_zone_toward(a, a, false), Some(a), "сам себе сосед");
        assert_eq!(g.next_zone_toward(a, b, false), None, "за глухой стеной");
    }

    /// Главное: шаг марша отмеряется `ApproachDist` ОТ ЦЕЛИ, значит на ДЛИННОМ
    /// маршруте следующая зона — не целевая, а «не доходя» до неё; на коротком
    /// (цель ближе `ApproachDist`) — сама целевая.
    ///
    /// Сцена стои́т РЯДОМ с границей: обе точки на одной прямой, различаются
    /// только расстоянием.
    #[test]
    fn the_step_stops_short_of_a_far_target() {
        let map = Map::open(96, 96);
        let g = graph(&map);
        let approach = g.approach_dist(false);
        let me = g.zone_at(at(4, 4)).expect("своя зона");
        let far = g.zone_at(at(90, 4)).expect("дальняя зона");
        let next = g.next_zone_toward(me, far, false).expect("шаг есть");
        assert_ne!(next, far, "до дальней цели за один шаг не ходят");
        assert_ne!(next, me, "и на месте не стоят");
        // Шаг — «не доходя» до цели: центр следующей зоны дальше от цели, чем
        // `ApproachDist` минус размер зоны (точка лежит внутри своей зоны).
        let (c_next, c_far) = (
            g.center_of(next).expect("центр"),
            g.center_of(far).expect("центр"),
        );
        assert!(
            (c_next - c_far).len() > approach - Fx::from_num(g.zone_size()),
            "следующая зона держится примерно в ApproachDist от цели"
        );

        // Обратный край: цель БЛИЖЕ, чем `ApproachDist`. Отмеряя назад от
        // цели, лерп проходит весь маршрут и упирается в мой конец
        // (`misc.script:571-579` отдаёт последнюю точку), значит следующая
        // зона — МОЯ, и приказа не будет вовсе (`WAI:2496`). Так и должно
        // быть: армия уже «подошла» на `ApproachDist`, ей не маршировать, а
        // драться.
        let near = g.zone_at(at(4 + g.zone_size(), 4)).expect("соседняя зона");
        assert_ne!(near, me, "сцена: цель в СОСЕДНЕЙ зоне");
        assert_eq!(
            g.next_zone_toward(me, near, false),
            Some(me),
            "цель ближе ApproachDist — шага нет"
        );
    }

    /// `path_lerp` идёт по ломаной ОТ СВОЕЙ зоны к цели: нулевой отступ даёт
    /// центр своей зоны, чрезмерный — центр целевой (`misc.script:571-579`).
    #[test]
    fn path_lerp_walks_from_own_zone() {
        let map = Map::open(8, 8);
        let g = graph(&map);
        let a = g.zone_at(at(0, 0)).unwrap();
        let b = g.zone_at(at(7, 0)).unwrap();
        let path = g.zone_path(a, b).unwrap();
        assert_eq!(g.path_lerp(&path, Fx::ZERO), g.center_of(a));
        assert_eq!(g.path_lerp(&path, Fx::from_num(1000)), g.center_of(b));
        let mid = g.path_lerp(&path, Fx::from_num(3)).unwrap();
        assert!(mid.x > g.center_of(a).unwrap().x && mid.x < g.center_of(b).unwrap().x);
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;
    use crate::class::UnitClass;
    use crate::map::Map;

    fn unit_class(sid: &str, usage: i64) -> UnitClass {
        let mut c = crate::scenario::m1_classes()[0].clone();
        c.sid = sid.into();
        c.usage = usage;
        c
    }

    /// Мир с ботом (иначе зоны не считаются вовсе): [0] боец, [1] крестьянин,
    /// [2] священник. Карта 64×64 → zonesize 3 тайла, ячейка решётки 6
    /// полуклеток.
    fn bot_world() -> World {
        let classes = vec![
            unit_class("cav", 22),
            unit_class("pea", crate::class::USAGE_PEASANT),
            {
                let mut p = unit_class("priest", 20);
                p.bpriest = true;
                p
            },
        ];
        let mut w = World::new(7, Map::open(64, 64), classes);
        w.start_match(&[0, 1]);
        w.player_mut(0).bot = true;
        w
    }

    fn at(x: i32, z: i32) -> V2 {
        V2::new(Fx::from_num(x), Fx::from_num(z))
    }

    /// `_misc_UpdateTopZoneInfo` (`misc.script:2841-2856`): опасность юнита
    /// растекается по СВЯЗЯМ зоны как `1·0.5^conDist`, дальше радиуса связей
    /// (3) не уходит.
    #[test]
    fn danger_decays_by_connection_distance() {
        let mut w = bot_world();
        w.spawn(1, 0, at(30, 30)); // боец игрока 1
        refresh(&mut w);

        let g = w.zones();
        let home = g.zone_at(at(30, 30)).unwrap();
        // Зоны на шаге 1..4 от домашней вдоль оси X (ячейка решётки — 3 тайла).
        let steps: Vec<ZoneId> = (1..=4)
            .map(|k| g.zone_at(at(30 + 3 * k, 30)).unwrap())
            .collect();
        let dist: Vec<i32> = steps.iter().map(|&z| g.graph_dist(home, z, -1)).collect();
        assert_eq!(dist, vec![1, 2, 3, 4], "шаги графа вдоль оси");

        let danger = |z: ZoneId| w.zone_state().get(z).unwrap().danger[1];
        assert_eq!(danger(home), Fx::ONE, "своя зона — полный вклад");
        assert_eq!(danger(steps[0]), Fx::ONE / 2);
        assert_eq!(danger(steps[1]), Fx::ONE / 4);
        assert_eq!(danger(steps[2]), Fx::ONE / 8);
        assert_eq!(danger(steps[3]), Fx::ZERO, "за радиусом связей — ноль");
    }

    /// `_unit_GetDanger` (`unit.script:158-171`): крестьянин и священник
    /// опасности не создают.
    #[test]
    fn peasant_and_priest_are_not_dangerous() {
        let mut w = bot_world();
        w.spawn(1, 1, at(20, 20)); // крестьянин
        w.spawn(1, 2, at(20, 20)); // священник
        refresh(&mut w);
        let z = w.zones().zone_at(at(20, 20)).unwrap();
        assert_eq!(w.zone_state().get(z).unwrap().danger[1], Fx::ZERO);

        // Тот же боец в той же точке опасность даёт.
        w.spawn(1, 0, at(20, 20));
        refresh(&mut w);
        assert_eq!(w.zone_state().get(z).unwrap().danger[1], Fx::ONE);
    }

    /// `_player_GetTopologyZoneDanger` (`player.script:2283-2286`) складывает
    /// опасность ТОЛЬКО врагов спрашивающего.
    #[test]
    fn enemy_danger_ignores_own_units() {
        let mut w = bot_world();
        w.spawn(0, 0, at(10, 10)); // свой
        w.spawn(1, 0, at(10, 10)); // враг
        refresh(&mut w);
        let z = w.zones().zone_at(at(10, 10)).unwrap();
        assert_eq!(w.zone_enemy_danger(0, z), Fx::ONE, "видна только чужая");
        assert_eq!(w.zone_enemy_danger(1, z), Fx::ONE);
        // Несуществующая зона — ноль, а не паника.
        assert_eq!(w.zone_enemy_danger(0, NONE_ZONE), Fx::ZERO);
    }

    /// `_misc_CalcPlayerZonesDist` (`misc.script:5238-5253`): `centerDist` —
    /// число шагов по графу до зоны центра, 0 у самой зоны центра, `−1` там,
    /// куда хода нет.
    #[test]
    fn center_dist_counts_zone_steps() {
        let mut w = bot_world();
        // Центр бота — как его ставит первый заход экономики.
        w.player_mut(0).ai.center = at(6, 6);
        w.player_mut(0).ai.center_found = true;
        refresh(&mut w);

        let g = w.zones();
        let home = g.zone_at(at(6, 6)).unwrap();
        let far = g.zone_at(at(30, 6)).unwrap();
        let steps = g.graph_dist(home, far, -1);
        assert!(steps > 0);
        assert_eq!(w.zone_center_dist(0, home), 0);
        assert_eq!(w.zone_center_dist(0, far), steps);
        // У человека центра нет — остаётся −1 (`gc_MaxInt` у потребителя).
        assert_eq!(w.zone_center_dist(1, far), -1);
    }

    /// Буферы зон — СОСТОЯНИЕ: переживают снапшот и попадают в state-hash
    /// (CLAUDE.md п. 4). Граф зон, наоборот, восстанавливается сам.
    #[test]
    fn buffers_survive_snapshot() {
        let mut w = bot_world();
        w.spawn(1, 0, at(30, 30));
        refresh(&mut w);
        let z = w.zones().zone_at(at(30, 30)).unwrap();
        let before = w.zone_state().get(z).copied().unwrap();

        let bytes = crate::snapshot::save(&w).expect("снапшот");
        let mut back = crate::snapshot::load(&bytes).expect("загрузка");
        assert_eq!(back.zone_state().get(z).copied(), Some(before));
        assert_eq!(back.zones().count(), w.zones().count(), "граф пересчитан");
    }

    /// Мир без ботов зон не считает вовсе (расхождение 5): голден-сценарии и
    /// бенч не платят ни за граф, ни за буферы.
    #[test]
    fn world_without_bots_keeps_buffers_empty() {
        let mut w = bot_world();
        w.player_mut(0).bot = false;
        w.spawn(1, 0, at(30, 30));
        for _ in 0..GLOBAL_TICK + 1 {
            w.step(&[]);
        }
        assert!(w.zone_state().is_empty(), "буферов нет");
    }

    /// Тик мира с ботом буферы заполняет сам (пересчёт зовётся из
    /// [`crate::ai::run`]) и держит их согласованными с графом.
    #[test]
    fn tick_fills_buffers_for_bot_world() {
        let mut w = bot_world();
        w.spawn(1, 0, at(30, 30));
        w.step(&[]);
        assert_eq!(w.zone_state().len(), w.zones().count());
        let z = w.zones().zone_at(at(30, 30)).unwrap();
        assert_eq!(w.zone_state().get(z).unwrap().danger[1], Fx::ONE);
    }

    /// Стена, перекроившая карту, гасит буферы ВМЕСТЕ с графом, и заход ИИ
    /// ТОГО ЖЕ тика считает их заново — как `_misc_BaseTopologyUpdate` зовёт
    /// `_misc_CalcPlayerZonesDist(-1)` сразу за `TopologyUpdate`
    /// (`misc.script:5265-5266`). Ждать таймера (2 с) нельзя: стена меняет
    /// НУМЕРАЦИЮ зон, и переживший её буфер описывал бы чужую зону.
    #[test]
    fn wall_refreshes_buffers_without_waiting_for_timer() {
        let mut w = bot_world();
        // Стена шириной в тайл и высотой в ячейку решётки (6 полуклеток).
        let mut wall =
            crate::building::BuildingClass::simple("eurswa", 50_000, crate::Footprint::rect(2, 6));
        wall.bwall = true;
        w.building_classes = vec![wall];
        w.spawn(1, 0, at(30, 30)); // боец игрока 1
        w.step(&[]); // тик 0: буферы посчитаны
        let old_zone = w.zones().zone_at(at(30, 30)).unwrap();
        assert_eq!(w.zone_state().get(old_zone).unwrap().danger[1], Fx::ONE);

        // Стена внутри ПЕРВОЙ ячейки решётки: делит её надвое, зон становится
        // больше, и номера всех последующих зон уезжают на единицу.
        let before = w.zones().count();
        let half = Fx::from_num(3) / 2; // якорь = полуклетка (3, 3)
        w.place_building_forced(0, 0, V2::new(half, half))
            .expect("стена встала");
        assert!(w.zone_state().is_empty(), "буферы погашены вместе с графом");
        let new_zone = w.zones().zone_at(at(30, 30)).unwrap();
        assert_eq!(w.zones().count(), before + 1, "ячейка распалась надвое");
        assert_ne!(new_zone, old_zone, "нумерация зон уехала");

        // Тик, НЕ кратный периоду разноса: по таймеру пересчёта не было бы.
        assert!(!w.tick.is_multiple_of(GLOBAL_TICK));
        w.step(&[]);
        assert_eq!(w.zone_state().len(), w.zones().count());
        assert_eq!(
            w.zone_state().get(new_zone).unwrap().danger[1],
            Fx::ONE,
            "опасность адресована НОВЫМ номером зоны"
        );
    }

    /// А ОБЫЧНОЕ здание (тег 80) буферы не трогает: порог топологии 90 его
    /// пропускает, зоны от котлована не меняются. Иначе бот, заложивший
    /// котлован посреди своего же захода, дочитывал бы заход по пустым
    /// буферам — и терял бы место под вторую стройку.
    #[test]
    fn plain_building_keeps_buffers() {
        let mut w = bot_world();
        w.building_classes = vec![crate::scenario::m1_store_class()];
        w.spawn(1, 0, at(30, 30));
        w.step(&[]);
        let zones = w.zones().count();
        let z = w.zones().zone_at(at(30, 30)).unwrap();

        w.place_building_forced(0, 0, at(10, 10))
            .expect("склад встал");
        assert_eq!(w.zone_state().len(), zones, "буферы на месте");
        assert_eq!(w.zones().count(), zones, "зоны те же");
        assert_eq!(w.zones().zone_at(at(30, 30)), Some(z), "номера те же");
        assert_eq!(w.zone_state().get(z).unwrap().danger[1], Fx::ONE);
    }
}
