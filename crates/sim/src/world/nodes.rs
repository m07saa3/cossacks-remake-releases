//! Объекты окружения (лес, камень, еда, поля): рождение и удаление узлов,
//! решётка окружения и обход по радиусу, топология проходимости.

use super::*;

impl World {
    pub fn node(&self, id: NodeId) -> Option<&ResourceNode> {
        self.nodes
            .get(id.index as usize)
            .filter(|n| n.alive && n.generation == id.generation)
    }

    /// Создать объект ресурса. `hits` — сколько ударов он выдержит
    /// (TRes.hp оригинала: дерево 10..16000 по random, камень 10 млн —
    /// env/env.inc/initial.inc:75-97; в ядре запас задаёт вызывающий).
    pub fn spawn_resource_node(&mut self, kind: u8, pos: V2, hits: i64) -> NodeId {
        let pos = self.map.clamp(pos);
        let node = ResourceNode {
            matrix: None,
            generation: 0,
            alive: true,
            kind,
            art: 0,
            pos,
            hits: hits.max(1),
            field: None,
            grid_cell: self.res_grid_cell(pos),
            stump: false,
        };
        self.insert_node(node)
    }

    /// Принять готовый список объектов ресурсов (реплей, редактор): каждому
    /// проставляется ячейка решётки окружения по правилам рождения
    /// (`_res_ResGridAdd`, res.script:80-104), потому что она зависит от карты
    /// и не может лежать в описании сценария.
    pub fn adopt_nodes(&mut self, nodes: Vec<ResourceNode>) {
        self.nodes = nodes;
        for i in 0..self.nodes.len() {
            let pos = self.nodes[i].pos;
            self.nodes[i].grid_cell = self.res_grid_cell(pos);
        }
        self.touch_nodes();
        self.rebuild_node_grid();
    }

    /// Пересборка решётки окружения. Стои́т рядом с пересборкой решётки
    /// юнитов, но нужна и ВНЕ тика: `can_place_building` зовут из клиента
    /// (превью постановки) на мире, который между тиками не менялся, а после
    /// восстановления из снапшота решётки нет вовсе. Пересборка идеmпотентна и
    /// стоит O(ячейки + ноды).
    ///
    /// Публично, потому что клиент зовёт [`World::can_place_building`] между
    /// тиками (превью постановки), а после массовой загрузки нод редактором
    /// или сценарием решётку надо пересобрать до первого запроса.
    pub fn rebuild_node_grid(&mut self) {
        // Пересборка ПО НУЖДЕ (кирпич N-P5, `perf-plan.md` §6.4): решётка
        // производна от списка нод, а он меняется только рождением и
        // удалением объекта. Сторож двойной — флаг [`Scratch::node_grid_built`]
        // и длина списка: первый ловит удаление (длина не меняется), вторая —
        // добавление мимо API прямо в `World::nodes`.
        if self.scratch.node_grid_built && self.scratch.node_grid_len == self.nodes.len() {
            return;
        }
        let mut g = std::mem::take(&mut self.scratch.node_grid);
        g.rebuild(&self.map, &self.nodes);
        self.scratch.node_grid = g;
        self.scratch.node_grid_built = true;
        self.scratch.node_grid_len = self.nodes.len();
    }

    /// Список объектов ресурса изменился — решётку окружения пересобрать в
    /// ближайшем запросе. Зовут рождение и удаление объекта; наружу открыто
    /// для тех, кто набивает [`World::nodes`] напрямую (тесты, редактор).
    pub fn touch_nodes(&mut self) {
        self.scratch.node_grid_built = false;
    }

    /// Регионы и острова карты ([`crate::topology`]), пересчитанные под текущую
    /// проходимость. Derived-данные: чистая функция [`World::map`], в снапшот не
    /// идут. Публично, чтобы потребители (ИИ, тесты, будущий выбор цели) могли
    /// спросить «до чего можно дойти».
    pub fn topology(&mut self) -> &crate::topology::Topology {
        let mut topo = std::mem::take(&mut self.scratch.topology);
        topo.ensure(&self.map);
        self.scratch.topology = topo;
        &self.scratch.topology
    }

    /// Регион точки (`_misc_GetRegionByPos`); [`None`] на непроходимой клетке.
    pub fn region_at(&mut self, pos: V2) -> Option<u16> {
        self.topology().region_at(pos)
    }

    /// Граф зон ([`crate::zones`]) под текущую проходимость. Как и топология —
    /// derived: в снапшот не идёт, пересчитывается лениво, гасится вместе с
    /// регионами. Буферы зон, наоборот, состояние: [`World::zone_state`].
    pub fn zones(&mut self) -> &crate::zones::ZoneGraph {
        let mut topo = std::mem::take(&mut self.scratch.topology);
        topo.ensure(&self.map);
        let mut zg = std::mem::take(&mut self.scratch.zones);
        zg.ensure(&self.map, &topo);
        self.scratch.topology = topo;
        self.scratch.zones = zg;
        &self.scratch.zones
    }

    /// Зона точки (`TopologyGetZoneIndex`); [`None`] = −1 оригинала.
    pub fn zone_at(&mut self, pos: V2) -> Option<crate::zones::ZoneId> {
        self.zones().zone_at(pos)
    }

    /// Буферы зон (`TTopZone`) — состояние ИИ, живёт в мире и в снапшоте.
    pub fn zone_state(&self) -> &crate::zones::ZoneState {
        &self.zone_state
    }

    /// Заменить буферы зон целиком — единственный вход, и зовёт его только
    /// пересчёт [`crate::zones::refresh`].
    pub(crate) fn set_zone_state(&mut self, s: crate::zones::ZoneState) {
        self.zone_state = s;
    }

    /// Занятость полуклеток изменилась (здание встало, ворота открылись, стена
    /// снесена) — выбросить то, что от неё производно. `cells` — клетки,
    /// которых правка коснулась, `old_tags` — их теги ДО правки.
    ///
    /// `cuts_topology` = правка перекроила ТОПОЛОГИЮ, то есть писала тег
    /// СТЕНЫ (95). Обычное здание — тег 80, а порог топологии
    /// `gc_top_TopologyPriority = 90` (`global:150`) его пропускает: ни
    /// регионы, ни зоны от здания не меняются (см. [`crate::topology`]),
    /// поэтому графу зон и его буферам такая правка безразлична. Полям потока
    /// она, наоборот, важна: они ходят по обычной занятости, а не по порогу 90.
    ///
    /// Буферы зон гасятся здесь не «за компанию»: они адресуются НОМЕРАМИ зон,
    /// а перекройка номера меняет — переживший её буфер описывал бы чужую
    /// зону, и бот выбирал бы стройплощадку и склад по чужим числам. У
    /// оригинала то же одним движением: `_misc_BaseTopologyUpdate` зовёт
    /// `TopologyUpdate` и СРАЗУ следом `_misc_CalcPlayerZonesDist(-1)`
    /// (`misc.script:5265-5266`), не дожидаясь таймера разноса. Пересчёт у нас
    /// делает [`crate::zones::refresh`] в заходе ИИ ТОГО ЖЕ тика (он стои́т
    /// после стройки и видит `zone_state().len() != zones().count()`), так что
    /// снаружи тика пустых буферов не видно. Останется дыра, если ИИ начнёт
    /// ставить стены ПОСРЕДИ собственного захода: остаток захода прочтёт
    /// пустые буферы — тогда пересчёт придётся звать из места постановки.
    ///
    /// Выброшено РОВНО производное от изменившихся клеток, а не весь кэш;
    /// оба отступления от прежней полной очистки доказаны тем, что
    /// уцелевшее пересчиталось бы в те же биты (кирпич N-P19):
    ///
    /// 1. поля потока обесцениваются точечно
    ///    ([`crate::flowfield::FlowCache::invalidate_cells`]);
    /// 2. топология трогается, только если предикат суши или воды где-то
    ///    ДЕЙСТВИТЕЛЬНО сменил значение. У обычного здания тег 80, а порог
    ///    `gc_top_TopologyPriority = 90` (`global:150`) его пропускает: на
    ///    суше `land_passable` до и после одинаков, и три заливки карты
    ///    (~9 мс) были чистой потерей. Здание НА ВОДЕ (тег 87 → 80) предикат
    ///    меняет — там пересчёт остаётся.
    ///
    /// Зоны гасятся ровно по тому же признаку `cuts_topology`, что и раньше:
    /// `zone_state` — это состояние мира, и трогать условие его сброса значит
    /// менять поведение, а не скорость.
    pub(crate) fn invalidate_passability_cells(
        &mut self,
        cells: &[(i32, i32)],
        old_tags: &[u8],
        cuts_topology: bool,
    ) {
        let World { map, scratch, .. } = self;
        scratch.flow.invalidate_cells(map, cells, old_tags);
        scratch.flow_water.invalidate_cells(map, cells, old_tags);
        let mut topo = false;
        for (&(hx, hz), &t0) in cells.iter().zip(old_tags.iter()) {
            let t1 = map.tag(hx, hz, crate::map::Layer::Units);
            if t0 != t1
                && (crate::topology::land_passable(t0) != crate::topology::land_passable(t1)
                    || crate::topology::water_passable(t0) != crate::topology::water_passable(t1))
            {
                topo = true;
                break;
            }
        }
        if topo {
            self.scratch.topology.invalidate();
        }
        if cuts_topology {
            self.scratch.zones.invalidate();
            self.zone_state.invalidate();
        }
    }

    /// `_player_GetTopologyZoneDanger(plHnd, zone)` (`player.script:2275-2288`):
    /// сумма `danger[i]` по ВРАГАМ игрока. Нет зоны или буфера — ноль.
    pub fn zone_enemy_danger(&self, player: u8, zone: crate::zones::ZoneId) -> crate::fx::Fx {
        let Some(info) = self.zone_state.get(zone) else {
            return crate::fx::Fx::ZERO;
        };
        let mut sum = crate::fx::Fx::ZERO;
        for (i, d) in info.danger.iter().enumerate() {
            if self.is_enemy(player, i as u8) {
                sum += *d;
            }
        }
        sum
    }

    /// `TTopZone.centerDist[pl]` — шагов по графу зон до зоны центра игрока;
    /// `−1`, если зоны, буфера или маршрута нет.
    pub fn zone_center_dist(&self, player: u8, zone: crate::zones::ZoneId) -> i32 {
        self.zone_state
            .get(zone)
            .map_or(-1, |i| i32::from(i.center_dist[player as usize]))
    }

    /// `TopologyGetPathDistance` — длина пути между точками по графу зон;
    /// [`None`], если пути нет (спека §6.3, расхождения — [`crate::zones`]).
    pub fn path_distance(&mut self, from: V2, to: V2) -> Option<crate::fx::Fx> {
        self.zones().path_distance(from, to)
    }

    /// Обход кандидатов-объектов окружения в радиусе `r` вокруг точки через
    /// решётку (`_misc_MakeListEnvironmentInRadius`, misc.script:2684-2729).
    ///
    /// Если решётка ещё не собрана (мир только что создан либо восстановлен из
    /// снапшота, а тика ещё не было), обход идёт по всему списку объектов —
    /// результат тот же, цена выше. Молча возвращать пусто нельзя: на этом
    /// держится вердикт постановки здания.
    pub(crate) fn for_each_node_near(&self, at: V2, r: Fx, mut f: impl FnMut(u32)) {
        if self.scratch.node_grid.is_empty() {
            for i in 0..self.nodes.len() {
                f(i as u32);
            }
            return;
        }
        self.scratch.node_grid.for_each_in_radius(at, r, &mut f);
    }

    /// Ячейка решётки окружения для рождающегося объекта — `_res_ResGridAdd`
    /// (`res.script:80-104`): непроходимый тайл ⇒ `resgrid := -1`, то есть
    /// объекта в индексе нет вовсе.
    ///
    /// Проверяется РЕЛЬЕФ (`is_terrain_blocked`), а не занятость зданиями: у
    /// оригинала `GetMapCollisionTag(x, z, False)` — тег КАРТЫ, и если бы он
    /// считал сами объекты, ни одно дерево в решётку не попало бы (у деревьев
    /// коллизия есть). Здания к моменту генерации леса ещё не стоят.
    pub(super) fn res_grid_cell(&self, pos: V2) -> Option<(i32, i32)> {
        let (tx, ty) = Map::tile_of(pos);
        if self.map.is_terrain_blocked(tx, ty) {
            return None;
        }
        Some(crate::grid::NodeGrid::cell_of(pos))
    }

    /// Создать ПОЛЕ ПШЕНИЦЫ: запас 0, `brised = False`, `worktransorm = 1`,
    /// фаза роста (env/env.inc/initial.inc:98-104). Обычный
    /// [`World::spawn_resource_node`] с `RES_FOOD` даёт «еду без жизненного
    /// цикла» — так задаются сценарные кормушки, а полем это не является.
    pub fn spawn_field(&mut self, pos: V2) -> NodeId {
        let pos = self.map.clamp(pos);
        let mut node = crate::field::new_node(0, pos);
        node.grid_cell = self.res_grid_cell(pos);
        self.insert_node(node)
    }

    pub(super) fn insert_node(&mut self, node: ResourceNode) -> NodeId {
        self.touch_nodes();
        match self.free_nodes.pop() {
            Some(i) => {
                let slot = &mut self.nodes[i as usize];
                let generation = slot.generation + 1;
                *slot = ResourceNode { generation, ..node };
                NodeId {
                    index: i,
                    generation,
                }
            }
            None => {
                self.nodes.push(node);
                NodeId {
                    index: (self.nodes.len() - 1) as u32,
                    generation: 0,
                }
            }
        }
    }

    pub fn nodes_alive(&self) -> usize {
        self.nodes.iter().filter(|n| n.alive).count()
    }

    /// Убрать объект ресурса с карты (дерево под фундаментом,
    /// player.script:1511-1554); слот уходит в free-list.
    pub fn remove_node(&mut self, id: NodeId) {
        if self.node(id).is_none() {
            return;
        }
        self.nodes[id.index as usize].alive = false;
        self.free_nodes.push(id.index);
        self.touch_nodes();
    }
}
