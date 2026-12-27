//! Выдача приказов группе: движение, атака, охрана, добыча, а также сборка
//! отрядов и построений под приказ (`_group_*`, `WriteMove` оригинала).

use super::*;

/// Проверка цели кисти (onmousedown.inc:822–858) относится только к
/// приказу игрока. Внутренние построения идут сразу в WriteMove.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum MovePlacement {
    Player,
    Internal,
    Landing,
    Centered,
}

/// Move и Guard очищают очередь отдельно, затем добавляют приказ в хвост
/// (writemove.inc:122–125, readmove.inc:35–37, player.script:2425–2427,
/// unit.script:4422, 5611). Сохранённая static-атака продолжает замах.
fn issue_move_or_guard(u: &mut Unit, order: Order, clear: bool) {
    let previous = u.order;
    if clear {
        crate::orders::clear_orders(u);
    }
    crate::orders::add(u, order, false, false);
    if u.order != previous || (clear && !crate::orders::is_static(u, 0)) {
        u.chase = None;
        crate::orders::interrupt_attack(u);
    }
    u.stand_ground = false;
}

impl World {
    /// Разброс WriteMove (writemove.inc:100–116). Два броска на занятую
    /// клетку, длина со знаком зависит от радиуса самого бойца.
    fn slot_offset(&mut self, id: UnitId) -> V2 {
        let radius = self.class_of(&self.units[id.index as usize]).radius;
        let length = (Fx::ONE / 2 - crate::projectile::random_unit(self)) * (radius * 11 / 10);
        let angle = crate::projectile::random_unit(self) * 360;
        crate::rotate::rotate_y(length, angle)
    }

    /// Приказ движения от ИИ (внутренний вход в [`World::order_move`] для
    /// [`crate::ai`]): ИИ живёт ВНУТРИ сима и отдаёт приказы напрямую, а не
    /// командой извне.
    pub(crate) fn ai_order_move(&mut self, units: &[UnitId], goal: V2, attack: bool) {
        // Направления ИИ не задаёт: `_ai_SetSquadListPosition` зовётся с
        // нулевым `dir` и сам берёт `normalize(точка − центр)`
        // (ai.script:630-649).
        self.order_move(units, goal, V2::ZERO, attack, MovePlacement::Internal, true);
    }

    /// Приказ движения группе. `clear` — `bClearOrders` оригинала: ПКМ без
    /// Shift сносит очередь (`writemove.inc:122-123`), ПКМ с Shift
    /// дописывает приказ в хвост (`addord = GetGUIShiftStateShift`,
    /// `onmousedown.inc:858`).
    ///
    /// Отряды двигаются ЦЕЛИКОМ (в оригинале отряд всегда выделяется
    /// целиком): собираем отряды из списка, остальным (свободным) юнитам —
    /// клетки сетки `_group_CalcColsRows`.
    ///
    /// `dir` — фронт из жеста протяжки, [`V2::ZERO`] = «не задан»
    /// ([`Command::Move`]). Каждая группа (каждый отряд и сборная толпа)
    /// разбирается со своим центром отдельно — у оригинала `WriteMove`
    /// исполняется по группе (`onmousedown.inc:779-861` идёт циклом по
    /// группам игрока), а `dir` у всех групп один и тот же.
    pub(super) fn order_move(
        &mut self,
        units: &[UnitId],
        goal: V2,
        dir: V2,
        attack: bool,
        placement: MovePlacement,
        clear: bool,
    ) {
        let goal = self.map.clamp(goal);
        let mut squad_ids: Vec<u16> = Vec::new();
        let mut loose: Vec<UnitId> = Vec::new();
        for id in units {
            match self.unit(*id).and_then(|u| u.squad) {
                Some(s) => {
                    if !squad_ids.contains(&s) {
                        squad_ids.push(s);
                    }
                }
                None => {
                    if self.unit(*id).is_some() {
                        loose.push(*id);
                    }
                }
            }
        }
        // N-K111. Для смешанного выделения параметры временной группы
        // неизвестны. Проверяем только отдельный сформированный отряд.
        let placement =
            if placement == MovePlacement::Player && (squad_ids.len() != 1 || !loose.is_empty()) {
                MovePlacement::Internal
            } else {
                placement
            };
        for s in squad_ids {
            self.squad_move(s as usize, goal, dir, attack, placement, clear);
        }
        self.loose_move(
            &loose,
            goal,
            dir,
            attack,
            placement == MovePlacement::Landing,
            clear,
        );
    }

    /// Фронт приказа движения: явный `dir` жеста побеждает; нулевой —
    /// `normalize(точка приказа − центр группы)`; совпали и они — `fallback`
    /// (`ai.script:630-651`: у ИИ это `(1, 0)`, у отряда — его текущий
    /// `TSquad.fDirX/fDirZ`).
    pub(super) fn order_front(dir: V2, goal: V2, center: V2, fallback: V2) -> V2 {
        if dir != V2::ZERO {
            return dir.norm();
        }
        let march = goal - center;
        if march == V2::ZERO {
            fallback
        } else {
            march.norm()
        }
    }

    /// group.script:170–187; onmousedown.inc:822–858. Проекция центра
    /// с возвращением сдвига сохраняет геометрию личных мест. Общий ключ
    /// поля может отличаться от передней кромки; он тоже должен быть свободен.
    fn move_group_anchor(
        &self,
        goal: V2,
        dir: V2,
        pitch: i64,
        cols: u32,
        rows: u32,
        placement: MovePlacement,
    ) -> (V2, V2) {
        let pitch = formation::px(pitch);
        let shift = V2::new(
            dir.x * pitch * i64::from(cols) / 2,
            dir.y * pitch * i64::from(rows) / 2,
        );
        let center = goal - shift;
        let anchor = if placement == MovePlacement::Player {
            // onmousedown.inc:823,848–855: при отказе сохраняется P,
            // после проверки сухопутной группы возвращается сдвиг S.
            self.map
                .project_group_center(center, -1, crate::map::Locomotion::Land)
                .map_or(goal, |free| free + shift)
        } else {
            self.map
                .nearest_free(center, crate::movement::FREE_SEARCH_R)
                .map_or(goal, |free| self.map.clamp(free + shift))
        };
        let field = self
            .map
            .nearest_free(anchor, crate::movement::FREE_SEARCH_R)
            .unwrap_or(anchor);
        (anchor, field)
    }

    /// Приказ атаковать конкретную цель (`_player_OrderUnitsToAttack`,
    /// player.script:1396-1420 → `_unit_OrderAttack`, unit.script:5273-5286).
    ///
    /// Цель обязана быть живой, вражеской и «убиваемой» этим юнитом —
    /// `_unit_CanKill` (unit.script:7332), `_unit_SelectedUnitsCanAttack`
    /// (:10137). Приказ насильно снимает «держать позицию» и включает
    /// «атаковать» (player.script:1404-1405, 1412-1413) и всегда идёт в
    /// режиме **lock-target** (`bLockTrg = True`, player.script:1415, 1417).
    pub(super) fn order_attack(&mut self, units: &[UnitId], target: Target, clear: bool) {
        if !self.target_alive(target) {
            return;
        }
        let material = self.target_material(target);
        let Some(t_owner) = self.target_owner(target) else {
            return;
        };
        for id in units {
            let Some(u) = self.unit(*id) else { continue };
            if Target::Unit(*id) == target || !self.is_enemy(u.owner, t_owner) {
                continue;
            }
            if !self.classes[u.class as usize].can_kill(material) {
                continue;
            }
            let Some(unit) = self.unit_mut(*id) else {
                continue;
            };
            unit.stand_ground = false;
            unit.search_enemy = true;
            let previous = unit.order;
            crate::orders::add(unit, Order::Attack { target, lock: true }, clear, false);
            // Обычный Attack заменяет текущий приказ (player.script:1415–1417),
            // Shift добавляет его в очередь. При фактической смене цели
            // старая фаза не переносится (orders-interruptions.md §7).
            if unit.order != previous && unit.chase != Some(target) {
                crate::orders::interrupt_attack(unit);
            }
        }
    }

    /// Приказ «обстрел точки» (`_player_OrderUnitsToAttackPoint`,
    /// player.script:2446-2481 → `_unit_OrderAttackPoint`, unit.script:5266-5269).
    ///
    /// ```text
    /// for i := list.GetCount-1 downto 0 do                       // :2450
    ///    if objprop.bartprepare then                             // :2456
    ///       obj.bstandground := False;                           // :2458
    ///       obj.bsearchenemy := True;                            // :2459
    ///       if bClearOrders then _unit_ClearOrders(goHnd);       // :2460-2461
    ///       _unit_OrderAttackPoint(goHnd, trgx, trgz, False, bClearOrders)
    /// ```
    ///
    /// Три буквальности оригинала:
    ///
    /// 1. **гейт один — `bartprepare`**: ни живости приказа, ни `bbuilt`, ни
    ///    «не здание», ни владельца процедура не проверяет (сравните с
    ///    `_player_OrderUnitsToGuard`, :2422). Здания у нас в другом массиве,
    ///    а флаг у класса юнита стои́т ровно у трёх орудий;
    /// 2. **точка не валидируется**: ни карта, ни проходимость, ни туман — по
    ///    точке за краем мира приказ выдаётся и просто не исполняется;
    /// 3. `bDoFirst = False` — приказ идёт в ХВОСТ очереди (`:2462`), а
    ///    `bClearOrders` приходит из Shift (`not Shift`, onmousedown.inc:419)
    ///    и сносит очередь целиком.
    ///
    /// Цель (`chase`) здесь не трогается: её обнуляет диспетчер приказа
    /// (`_unit_SetSTO(hnd, 0)`, miscext.script:353-354) — у нас
    /// [`crate::combat::acquire`] на каждом тике исполнения.
    pub(super) fn order_attack_point(&mut self, units: &[UnitId], point: V2, clear: bool) {
        for id in units {
            let Some(u) = self.unit(*id) else { continue };
            if !self.classes[u.class as usize].bartprepare {
                continue;
            }
            let Some(unit) = self.unit_mut(*id) else {
                continue;
            };
            unit.stand_ground = false;
            unit.search_enemy = true;
            let previous = unit.order;
            crate::orders::add(unit, Order::AttackPoint { point }, clear, false);
            // player.script:2460–2462, проектный критерий §7.
            if unit.order != previous {
                crate::orders::interrupt_attack(unit);
            }
        }
    }

    /// Тот же `_player_OrderUnitsToAttackPoint` (player.script:2447-2481) для
    /// ЗДАНИЙ (кирпич N-K84).
    ///
    /// Гейт один и тот же — `objprop.bartprepare` (`:2456`): у зданий он стои́т
    /// у башни (`unit.script:2240`) и у португальского порта (`:2171`).
    /// `bstandground` у здания смысла не имеет (двигаться ему некуда, и в
    /// `Building` такого поля нет), `bsearchenemy` у здания всегда True
    /// (`unit.script:2693`) и снимается только кнопкой панели, которой у нас
    /// нет; остаётся сам приказ.
    ///
    /// Боевая цель гасится ЗДЕСЬ, а не в исполнении: `_unit_BuildingTryAttack`
    /// зовёт `_unit_SetSTO(goHnd, trgHnd)` при `bNewSTO`
    /// (`unit.script:8485-8487`), а `trgHnd` в точечной ветке нулевой —
    /// то есть первый же такт приказа сбрасывает STO. Наш `acquire` в тот же
    /// тик всё равно не ищет: у здания с приказом поиск закрыт
    /// (`units/building.inc/nothing.inc:429`).
    ///
    /// `clear` у зданий не поддержан (см. [`crate::command::Command::AttackPointBuildings`]):
    /// новый приказ обстрела всегда замещает прежний.
    pub(super) fn order_attack_point_buildings(&mut self, buildings: &[BuildingId], point: V2) {
        for id in buildings {
            let Some(b) = self.building(*id) else {
                continue;
            };
            if !self.building_classes[b.class as usize].bartprepare {
                continue;
            }
            let Some(b) = self.building_mut(*id) else {
                continue;
            };
            b.attack_point = Some(point);
            b.chase = None;
        }
    }

    /// Приказ ОХРАНЫ (`_player_OrderUnitsToGuard`, player.script:2399-2444 →
    /// `_unit_OrderGuard`, unit.script:5608-5615).
    ///
    /// Кого выбрать — [`crate::guard::recipients`] (лимит два ближайших,
    /// гейты, сортировка оригинала). Здесь остаются только два действия
    /// самой раздачи: снять «держать позицию» (`bstandground := False`,
    /// `:2424`) и положить приказ (`bDoFirst = False` — В ХВОСТ очереди,
    /// `unit.script:5611`; без Shift сначала очищаются нестатические
    /// приказы, `:2425-2426`).
    ///
    /// `bsearchenemy` приказ охраны НЕ включает — в отличие от атаки
    /// (`player.script:1405`) и обстрела точки (`:2459`); в
    /// `_player_OrderUnitsToGuard` этой строки нет вовсе.
    pub(super) fn order_guard(&mut self, units: &[UnitId], target: Target, clear: bool) {
        for id in crate::guard::recipients(self, units, target) {
            let Some(u) = self.unit_mut(id) else { continue };
            let goal = u.pos;
            issue_move_or_guard(
                u,
                Order::Guard {
                    target,
                    goal,
                    moving: false,
                },
                clear,
            );
        }
    }

    /// Приказ добывать (`_unit_OrderGainResource`, unit.script:5535-5551).
    ///
    /// **Цели в приказе НЕТ**: `_unit_AddOrder` получает `itrghnd = 0`
    /// (`unit.script:5546`), а из кликнутого объекта берутся только ТОЧКА
    /// (`:5547`) и ВИД ресурса (`:5548`). Кто какое дерево рубит — решает
    /// каждый крестьянин сам, на своём тике (`economy::run`, спека
    /// `wood-stone-gathering.md` §3.3-3.5). Здесь мы поэтому кладём
    /// [`NodeId::NONE`].
    ///
    /// СМЕНА ВИДА ресурса теряет набитую ношу (`obj.resamount := 0`,
    /// `unit.script:5541-5545`), а повторный приказ по тому же виду её
    /// СОХРАНЯЕТ: `resamount` живёт на юните ([`Unit::carry`]), а не в приказе,
    /// и переживает как отмену приказа, так и прогулку по чужому приказу.
    pub(crate) fn order_gather(&mut self, units: &[UnitId], node: NodeId, clear: bool) {
        let Some((point, kind)) = self.node(node).map(|n| (n.pos, n.kind)) else {
            return;
        };
        for id in units {
            let Some(u) = self.unit_mut(*id) else {
                continue;
            };
            // `if (TRes.itype <> obj.restype) then restype := …; resamount := 0`
            // (unit.script:5541-5545): ноша ТОГО ЖЕ вида остаётся как есть.
            if !u.carry.same_kind(kind) {
                u.carry = crate::economy::Carry {
                    kind: Some(kind),
                    amount: 0,
                };
            }
            let order = Order::Gather {
                node: NodeId::NONE,
                point,
                kind,
                phase: GatherPhase::ToNode,
                cooldown: 0,
                goal: point,
                stop: false,
                hitting: false,
                stand: 0,
            };
            let previous = u.order;
            crate::orders::add(u, order, clear, false);
            // _unit_OrderGainResource записывает приказ (unit.script:5546),
            // цель выбирается при исполнении (miscext.script:290–304).
            if clear || u.order != previous {
                u.chase = None;
            }
            u.stand_ground = false;
        }
    }

    /// Свободная группа (без отряда) встаёт в СЕТКУ, а не переносит своё
    /// исходное построение: `_group_Initialize` при `pSquad = nil` считает
    /// размеры `_group_CalcColsRows` (group.script:43-88, 127-128), шаг
    /// `GroupSetMinX = unitRadius*4` (`:141-142`), и `WriteMove` кладёт
    /// каждого в свою клетку по общей формуле `writemove.inc:88-89`.
    ///
    /// Точка приказа — ПЕРЕДНЯЯ КРОМКА строя (`bCenter = false`,
    /// onmousedown.inc:858): первая шеренга стоит на полшага ЗА точкой, а
    /// сетка растёт назад против `dir`. Смещение `_group_GetShiftByDir`
    /// (`group.script:168-187`) сюда не входит: у оригинала оно нужно только
    /// проверке «влезает ли строй» (`GetGroupUncollidedPositionByHandle(клик −
    /// shift)`, onmousedown.inc:823) и тут же прибавляется обратно
    /// (`:848-855`), то есть в `WriteMove` уезжает ровно точка курсора.
    ///
    /// Кто в какую клетку — как у `_squad_FullRebuildGrid`
    /// (squad.script:229-249): список сортируется по проекции на `−dir`, то
    /// есть передняя шеренга достаётся тем, кто уже впереди, а внутри шеренги
    /// — по проекции на `hdir = RotateY(dir, −90°)`, чтобы юниты не шли
    /// крест-накрест. Сама раздача в оригинале сидит в движке
    /// (`GroupGameObjectsGridRebuildExtByHandle`, group.script:151,
    /// writemove.inc:33), скриптов у неё нет; берём скриптовый аналог, которому
    /// движковая функция передаёт те же аргументы `(pos, dir)`.
    ///
    /// [`formation::sort_by_tag`] разворачивает список и устойчиво сортирует
    /// его по возрастанию проекции. Равные ключи идут в обратном порядке
    /// относительно входа, как при двоичной вставке `_misc_SortListByTagFloat`
    /// (misc.script:1834-1880, строгое сравнение на строке 1869).
    /// Ничьи здесь не экзотика: группа, уже стоящая прямоугольником, даёт
    /// целые столбцы с равной проекцией, поэтому «кто из двух одинаково
    /// продвинутых встанет в переднюю шеренгу» — вопрос не теоретический.
    /// Решение владельца 2026-08-15: следовать единственному свидетельству
    /// (сама раздача сборной толпе сидит в движке, скриптов у неё нет).
    ///
    /// Клетки в последней шеренге кончаются раньше строки: клеток всегда не
    /// меньше, чем юнитов ([`formation::group_cols_rows`]), поэтому без слота
    /// не остаётся никто, а хвост последней шеренги просто пустует.
    pub(super) fn loose_move(
        &mut self,
        units: &[UnitId],
        goal: V2,
        dir: V2,
        attack: bool,
        landing: bool,
        clear: bool,
    ) {
        // Живые в порядке команды; при равных проекциях этот порядок
        // ПЕРЕВОРАЧИВАЕТСЯ (`sort_by_tag`, misc.script:1869 — вставка перед
        // равными).
        let live: Vec<(UnitId, V2)> = units
            .iter()
            .filter_map(|id| self.unit(*id).map(|u| (*id, u.pos)))
            .collect();
        let n = live.len();
        if n == 0 {
            return;
        }
        let sum = live.iter().fold(V2::ZERO, |a, (_, p)| a + *p);
        let inv = Fx::from_num(n as i64);
        let centroid = V2::new(sum.x / inv, sum.y / inv);
        // Вырожденный случай (приказ в собственный центр) у сборной группы
        // разрешается как у ИИ — `dirX := 1; dirZ := 0` (ai.script:646-647):
        // общего «текущего фронта» у толпы, в отличие от отряда, нет.
        let dir = Self::order_front(dir, goal, centroid, V2::new(Fx::ONE, Fx::ZERO));
        let hdir = V2::new(dir.y, -dir.x); // RotateY(dir, −90°), writemove.inc:27

        // Шаг сетки — по САМОМУ КРУПНОМУ юниту группы
        // (`_group_GetMaxUnitRadius`, group.script:27-39, 123).
        let radius = live
            .iter()
            .filter_map(|(id, _)| {
                self.unit(*id)
                    .map(|u| self.classes[u.class as usize].radius)
            })
            .max()
            .unwrap_or_else(|| formation::px(formation::RADIUS_DEFAULT_PX));
        let pitch = formation::group_pitch_px(radius);
        let (cols, rows) = formation::group_cols_rows(n as u32);
        let (goal, field) = if !landing
            && live.iter().all(|(id, _)| {
                self.unit(*id)
                    .is_some_and(|u| !self.classes[u.class as usize].is_water())
            }) {
            self.move_group_anchor(goal, dir, pitch, cols, rows, MovePlacement::Internal)
        } else {
            (goal, goal)
        };

        let mut order: Vec<usize> = (0..n).collect();
        // Весь список — по проекции на `−dir` ПО ВОЗРАСТАНИЮ (squad.script:229):
        // впереди списка тот, кто дальше всех продвинут по фронту.
        let back = V2::new(-dir.x, -dir.y);
        formation::sort_by_direction(&mut order, goal, back, |i| live[i].1);
        let scatter = attack
            && n > 1
            && !landing
            && live.iter().any(|(id, _)| {
                let u = &self.units[id.index as usize];
                let class = self.class_of(u);
                !self.is_bot(u.owner)
                    && !class.is_water()
                    && !class.is_artillery()
                    && class.max_attack_radius() > crate::combat::melee_radius()
            });
        for (row, rank) in order.chunks_mut(cols.max(1) as usize).enumerate().rev() {
            // Шеренга — по проекции на `hdir` (squad.script:247), чтобы юниты
            // не шли крест-накрест.
            formation::sort_by_direction(rank, goal, hdir, |i| live[i].1);
            for (col, idx) in rank.iter().enumerate().rev() {
                let cell = (row as u32, col as u32);
                let mut slot = formation::slot(goal, dir, pitch, cols, rows, cell, false);
                if scatter {
                    slot = slot + self.slot_offset(live[*idx].0);
                }
                let slot = self.map.clamp(slot);
                let Some(u) = self.unit_mut(live[*idx].0) else {
                    continue;
                };
                issue_move_or_guard(
                    u,
                    Order::Move {
                        goal: slot,
                        field,
                        loose_slot: n > 1,
                        attack,
                        arrived: false,
                        dir,
                        landing,
                        runaway: false,
                    },
                    clear,
                );
            }
        }
    }

    /// Центр масс живых членов отряда (None — живых нет).
    pub(super) fn squad_center(&self, s: usize) -> Option<V2> {
        let (mut sum, mut n) = (V2::ZERO, 0i32);
        for id in self.squads[s].members(self) {
            sum = sum + self.unit(id).map(|u| u.pos).unwrap_or(V2::ZERO);
            n += 1;
        }
        (n > 0).then(|| {
            let inv = Fx::from_num(n);
            V2::new(sum.x / inv, sum.y / inv)
        })
    }

    /// Приказ отряду: фронт берётся ИЗ ПРИКАЗА, когда жест его задал
    /// (`_player_SetGroupPosition(..., dirX, dirZ, ...)` ←
    /// onmousedown.inc:858), иначе — авторазворот по вектору движения
    /// `normalize(goal − текущий центр)` (ai.script:642-643). Вырожденный
    /// приказ в свой центр без жеста сохраняет фронт. Порогов «не крутить на
    /// микро-сдвиг» у оригинала нет.
    ///
    /// Путь «стопа» через эту процедуру НЕ идёт: там своя цепочка с
    /// `bCenter = True` и последующим `_player_StopSquad` — см.
    /// [`World::stop_units`] (player.script:581-583).
    pub(super) fn squad_move(
        &mut self,
        s: usize,
        goal: V2,
        dir: V2,
        attack: bool,
        placement: MovePlacement,
        clear: bool,
    ) {
        if !self.squads[s].alive {
            return;
        }
        let Some(center) = self.squad_center(s) else {
            return;
        };
        let dir = Self::order_front(dir, goal, center, self.squads[s].dir);
        self.squad_form_up(s, goal, dir, attack, placement, clear);
    }

    /// Переформирование отряда (WriteMove оригинала, writemove.inc:32-56):
    /// фронт — dir, сетка отряда пересобирается
    /// ([`squad::rebuild_grid`] = `_squad_RebuildGrid`, squad.script:322-576),
    /// и каждый занятый её элемент получает приказ на свою клетку маски;
    /// сбрасывается standground и hold (writemove.inc:42-44).
    ///
    /// Три правила пересборки, ради которых сетка вообще хранится в отряде:
    /// уплотнение дыр из последней занятой строки, полная пересборка по
    /// позициям у свежего отряда и у несимметричных масок, зеркалирование при
    /// развороте больше 90° вместе с обменом клеток командиров.
    ///
    /// `MovePlacement::Centered` — `bCenter` оригинала: у приказа движения `false` (точка
    /// приказа = передняя кромка строя, `onmousedown.inc:858`), у остановки и
    /// поворота на месте `true` (`player.script:582`).
    ///
    /// Юниты сверх вместимости маски клетку не получают и приказа тоже
    /// (`writemove.inc:81-83` идёт по ячейкам сетки) — бонус строя при них
    /// остаётся (`docs/spec/formations.md` §11.3). В отряд такие юниты попасть
    /// могут только смены строя ради: сборка берёт ровно `countunits`.
    ///
    /// Клетки `O` достаются только НАСТОЯЩИМ командирам; у отряда без них
    /// (конница, артиллерия, «безофицерская» пехота) эти клетки пустуют, как и
    /// в оригинале (`_squad_GetOfficer` вернёт 0, `player.script:845-858`).
    pub(super) fn squad_form_up(
        &mut self,
        s: usize,
        goal: V2,
        dir: V2,
        attack: bool,
        placement: MovePlacement,
        clear: bool,
    ) {
        let center = placement == MovePlacement::Centered;
        let landing = placement == MovePlacement::Landing;
        // `angle = VectorAngle(старый фронт, новый) > 90` (squad.script:335-337)
        // — то же самое, что отрицательное скалярное произведение единичных
        // векторов; ровно 90° разворотом НЕ считается.
        let old = self.squads[s].dir;
        let reflect = old.x * dir.x + old.y * dir.y < Fx::ZERO;
        self.squads[s].dir = dir;
        self.squads[s].stand_ground = false;
        self.squads[s].hold = false;
        self.squads[s].hold_progress = 0;

        // Шаг сетки — по САМОМУ КРУПНОМУ юниту группы (`_group_GetMaxUnitRadius`,
        // group.script:123): 32 px у пехоты, 48 px у конницы и артиллерии.
        let radius = self.squads[s]
            .members(self)
            .filter_map(|id| self.unit(id).map(|u| self.classes[u.class as usize].radius))
            .max()
            .unwrap_or_else(|| formation::px(formation::RADIUS_DEFAULT_PX));
        let pitch = formation::pitch_px(radius);
        let layout = formation::layout(self.squads[s].formation);
        let (cols, rows) = (layout.cols, layout.rows);
        let (goal, field) = if !center
            && !landing
            && self.squads[s].members(self).all(|id| {
                self.unit(id)
                    .is_none_or(|u| !self.classes[u.class as usize].is_water())
            }) {
            self.move_group_anchor(goal, dir, pitch, cols, rows, placement)
        } else {
            (goal, goal)
        };

        let place = |world: &mut World, id: UnitId, cell: (u32, u32)| {
            // Разброс цели бойца (`writemove.inc:100-116`, кирпич N-K121):
            // `dispradius := unitradius·1.1` (`:101`; ветка `bsquad` мертва —
            // локальная `var bsquad` не инициализируется, `:102`), два броска
            // на бойца — `dispx := (0.5 − random)·dispradius` (`:112`) и
            // `VectorRotateY(dispx, …, random·360)` (`:114`), смещение
            // прибавляется к клетке (`:115-116`). Броски идут В ПОРЯДКЕ
            // обхода клеток `rows-1 downto 0 × cols-1 downto 0` (`:79-80`),
            // и юнит без клетки бросков не делает.
            let disp = world.slot_offset(id);
            let slot = world
                .map
                .clamp(formation::slot(goal, dir, pitch, cols, rows, cell, center) + disp);
            if let Some(u) = world.unit_mut(id) {
                issue_move_or_guard(
                    u,
                    Order::Move {
                        goal: slot,
                        field,
                        loose_slot: false,
                        attack,
                        arrived: false,
                        // Фронт строя — общий на весь отряд
                        // (writemove.inc:51-52, TSquad.fDirX/fDirZ).
                        dir,
                        landing,
                        runaway: false,
                    },
                    clear,
                );
            }
        };
        let (officer, drummer) = (self.squads[s].officer, self.squads[s].drummer);
        // Сетка правится вне отряда: пересборке нужны позиции юнитов, то есть
        // чтение всего мира.
        let mut grid = std::mem::take(&mut self.squads[s].grid);
        // Павшие и выбывшие (смена владельца, capture.rs) стираются из сетки —
        // оригинал делает это в момент смерти (classes.script:1010-1026).
        for cell in grid.iter_mut() {
            if let Some(id) = *cell {
                if self.unit(id).map(|u| u.squad) != Some(Some(s as u16)) {
                    *cell = None;
                }
            }
        }
        let mut need_rebuild = self.squads[s].need_rebuild;
        squad::rebuild_grid(
            &mut grid,
            layout.def(),
            &mut need_rebuild,
            reflect,
            officer,
            drummer,
            goal,
            dir,
            |id| self.unit(id).map(|u| u.pos).unwrap_or(V2::ZERO),
        );
        self.squads[s].grid = grid;
        self.squads[s].need_rebuild = need_rebuild;

        // Приказ получает КАЖДАЯ занятая клетка сетки — ровно как WriteMove
        // обходит клетки группы, С ЗАДНЕЙ шеренги и с правого края
        // (`for j := rows-1 downto 0`, `for i := cols-1 downto 0`,
        // `writemove.inc:79-80`): порядок обхода — это порядок бросков ГПСЧ
        // разброса, то есть часть состояния (N-K121). Юнит без клетки (сверх
        // вместимости маски) приказа не получает и остаётся стоять.
        for row in (0..rows).rev() {
            for col in (0..cols).rev() {
                let Some(id) = self.squads[s].at(row, col) else {
                    continue;
                };
                place(self, id, (row, col));
            }
        }
    }

    /// Формирование отряда (`_unit_MakeSquadList` + `_player_CreateSquad`,
    /// unit.script:6278-6315, player.script:908-975).
    ///
    /// Валидации оригинала: все живы, один владелец, никто уже не в отряде,
    /// солдаты ОДНОГО класса (`unit.script:6221`), пара «офицер + барабанщик»
    /// перечислена в `country.script` и принимает этот тип рядового
    /// ([`data::formation::entry`]). Под число юнитов подбирается готовая
    /// маска (`showunitcontrol.inc:1563-1570`); юнитов меньше самой малой —
    /// команда игнорируется целиком, как выключенная кнопка оригинала.
    ///
    /// Лишние сверх вместимости в отряд НЕ берутся: `_unit_MakeSquadList`
    /// набирает ровно `countunits` юнитов (`unit.script:6293`), остальные
    /// остаются свободными.
    ///
    /// **Командиры есть не у всякого отряда.** Настоящими офицером и
    /// барабанщиком пара становится только у пехотных записей с отдельными
    /// классами: `WriteSquadNew` обнуляет `officerHnd`/`drummerHnd`, если
    /// `_unit_IsOfficer`/`_unit_IsDrummer` ложны (`writesquadnew.inc:47-56`), а
    /// `_unit_MakeSquadList` в этом случае и в список их не дописывает
    /// (`unit.script:6303-6309`). У конницы, артиллерии и «безофицерской»
    /// пехоты (`officersid = drummersid = сам рядовой`) командиров нет вовсе:
    /// назначенная интерфейсом пара — обычные рядовые, они идут В СЧЁТ
    /// вместимости и занимают клетки `*`. Отсюда решение владельца от
    /// 2026-08-14: кавалерийский отряд — ровно 40 лошадей, офицер не нужен
    /// (`docs/port/tz-2026-08-14.md` §1, строка 7).
    ///
    /// Отсюда же следствие для ПУСТОГО списка рядовых (кирпич N-K143): у
    /// записи без командиров назначенная пара и есть весь состав, поэтому
    /// `soldiers = []` — законная команда, как только её принимает маска.
    /// Самая малая маска пушек `LINE2PUS` — это `*.*`, ровно две клетки
    /// рядовых (`data/game/var/formations.cfg:1818-1826`), и пара пушек ей
    /// подходит. Гейта на пустоту на входе поэтому нет: решает `pick`.
    pub(super) fn form_squad(
        &mut self,
        officer: UnitId,
        drummer: UnitId,
        soldiers: &[UnitId],
        kind: FormationKind,
    ) {
        let Some(owner) = self.unit(officer).map(|u| u.owner) else {
            return;
        };
        let ok_commanders = [officer, drummer].iter().all(|id| {
            self.unit(*id)
                .is_some_and(|u| u.owner == owner && u.squad.is_none())
        });
        // Класс состава у ПУСТОГО списка рядовых берётся у «офицера» (кирпич
        // N-K143). Пуст он по определению у записи без командиров, чья самая
        // малая маска вмещает ровно пару: `LINE2PUS` — это `*.*`, две клетки
        // рядовых и ни одной `O` (`data/game/var/formations.cfg:1818-1826`;
        // вместимость — число звёздочек маски, `lib/init.script:58-63`).
        // Оригинал такой развилки не знает вовсе: весь состав набирает поиск
        // по радиусу вокруг «офицера», и сам «офицер» попадает в список
        // первым (ветка `(itry=1) and (dist=0)`, `unit.script:6227`), а
        // годность строя — это `count >= reqcount` по длине ЭТОГО списка
        // (`unit.script:6301-6302`); настоящие офицер с барабанщиком
        // дописываются сверх него (`unit.script:6303-6309`). Поэтому пустоту
        // состава проверяет не гейт на входе, а маска: `formation::pick` по
        // длине `roster` ниже. У записи С командирами пустые рядовые дают
        // пустой `roster`, `pick` вернёт `None`, и команда игнорируется —
        // ровно как `count = 0 >= reqcount` ложно в оригинале.
        let class_src = *soldiers.first().unwrap_or(&officer);
        let soldier_class = match self.unit(class_src).map(|u| u.class) {
            Some(c) => c,
            None => return,
        };
        let ok_soldiers = soldiers.iter().all(|id| {
            self.unit(*id)
                .is_some_and(|u| u.owner == owner && u.squad.is_none() && u.class == soldier_class)
        });
        // Один и тот же юнит дважды в составе невозможен. В оригинале пару
        // приносит ОДИН поиск: тело `_unit_FindNearestUnit` себя не исключает
        // (`unit.script:6155-6175`), а у артиллерии `drummerid` совпадает с id
        // «офицера», то есть `drummerhnd == officerhnd` — штатный случай, и
        // отряд всё равно собирается по списку радиуса. Наш отказ на
        // `officer == drummer` отвечает случаю ОДНОГО юнита, который
        // отвергается как `count = 1 >= reqcount = 2` ложно
        // (`unit.script:6301-6302`). Без него «безофицерский» отряд получил бы
        // одного всадника в двух клетках сразу.
        if !ok_commanders
            || !ok_soldiers
            || officer == drummer
            || soldiers.contains(&officer)
            || soldiers.contains(&drummer)
        {
            return;
        }
        // Кто с кем строится — таблица country.script:2512-2566.
        let sid_of = |id: UnitId| {
            self.unit(id)
                .map(|u| self.classes[u.class as usize].sid.as_str())
        };
        let (Some(off_sid), Some(drum_sid), Some(sol_sid)) =
            (sid_of(officer), sid_of(drummer), sid_of(class_src))
        else {
            return;
        };
        let Some(entry) = data::formation::entry(off_sid, drum_sid) else {
            return;
        };
        if !data::formation::accepts(entry, sol_sid) {
            return;
        }
        // Состав, претендующий на клетки `*`. Без настоящих командиров пара
        // идёт первой: в оригинале список набирается вокруг «офицера», и он сам
        // попадает в него первым (ветка `dist = 0`, `unit.script:6227`).
        let commanders = data::formation::has_commanders(entry);
        let roster: Vec<UnitId> = if commanders {
            soldiers.to_vec()
        } else {
            [officer, drummer]
                .into_iter()
                .chain(soldiers.iter().copied())
                .collect()
        };
        let Some(formation) = formation::pick(entry, kind, roster.len() as u32) else {
            return;
        };
        let capacity = formation::CATALOG[formation as usize].count_units() as usize;
        let members: Vec<UnitId> = roster.into_iter().take(capacity).collect();
        let (officer, drummer) = if commanders {
            (Some(officer), Some(drummer))
        } else {
            (None, None)
        };
        self.create_squad(owner, kind, formation, members, officer, drummer);
    }

    /// **Набор состава радиусом и создание отряда** — `_unit_MakeSquadList`
    /// (`data/scripts/lib/unit.script:6280-6315`) плюс ветка `offhnd<>0`
    /// приёмника `WriteSquadNew`
    /// (`data/scripts/units/global.inc/writesquadnew.inc:37-77`). Это модель
    /// сборки ОРИГИНАЛА: состав ядро набирает само, команда несёт только
    /// офицера, тип рядового и маску ([`Command::AssembleSquad`]).
    ///
    /// Порядок дословно:
    ///
    /// 1. Запись строя — по ОДНОМУ офицеру, первое совпадение по `officersid`
    ///    (`_country_GetOfficersIndexByOfficerSID`, `country.script:2236-2246`;
    ///    у нас [`data::formation::entry_by_officer`]). Барабанщик берётся ИЗ
    ///    ЗАПИСИ (`unit.script:6289`), а не из команды.
    /// 2. `drummerhnd := _unit_FindNearestUnit(..., rad, ..., drummerid, ...,
    ///    bCheckNotInSquad = True)` (`:6290`). Не нашёлся — выход, отряда нет
    ///    (`:6291`, `:6313-6314`), и это молчаливый отказ: `ErrorLog` там
    ///    закомментирован (`:6311-6312`). У конницы, артиллерии и
    ///    «безофицерской» пехоты `drummersid` — тот же sid, что у «офицера»,
    ///    а тело `_unit_FindNearestUnit` себя не исключает, поэтому
    ///    «барабанщиком» находится сам офицер (dist 0) и гейт проходит всегда.
    /// 3. `reqcount := gFormation[formInd].countunits` (`:6293`) — маску
    ///    выбрал КЛИЕНТ (счётчик размера, `onshortcut.inc:77`, `:87`), ядро её
    ///    не подбирает.
    /// 4. Набор `_unit_FindUnitsAndFillList` кольцами радиусом
    ///    [`crate::squad::ASSEMBLY_RADIUS_TILES`] = 30
    ///    (`writesquadnew.inc:42`), `bClearLess = True` (`:6297`).
    /// 5. `Result := (count >= reqcount)` (`:6301-6302`); при `offDrum`
    ///    (у игрока всегда True) в КОНЕЦ списка дописываются офицер и
    ///    барабанщик — но только если они настоящие (`_unit_IsOfficer` /
    ///    `_unit_IsDrummer`, `:6305-6308`).
    /// 6. `WriteSquadNew` вынимает из хвоста `Get(count-2)`/`Get(count-1)` и
    ///    удаляет их из списка ТОЛЬКО если они настоящие командиры, иначе
    ///    обнуляет хендлы (`writesquadnew.inc:47-56`). У «безофицерской»
    ///    записи в хвосте лежат обычные рядовые: они остаются в составе, а
    ///    `officerHnd = drummerHnd = 0`. Итог тот же, что у нас даёт
    ///    [`data::formation::has_commanders`].
    ///
    /// РАЗЛИЧИЯ С ОРИГИНАЛОМ, взятые сознательно:
    ///
    /// * настоящность командиров у нас — свойство ЗАПИСИ строя
    ///   (`officersid <> drummersid`), а у оригинала — флаги класса
    ///   `bOfficer`/`bDrummer` (`_unit_IsOfficer`, `unit.script:377-384`, флаг
    ///   читается на `:381`; `_unit_IsDrummer`, `:388-395`, флаг на `:392`;
    ///   ставятся флаги на `:1073`, `:1110` и `:1121`), которых в
    ///   наших данных нет. Так уже устроен [`World::form_squad`];
    /// * тип рядового проверяется по `units[]` записи
    ///   ([`data::formation::accepts`]). Оригинал этой проверки в мире не
    ///   делает — её несёт панель, которая иных иконок не рисует; у нас она
    ///   отсекает подделанный пакет, а на честном вводе неотличима;
    /// * маска обязана лежать в тройке ЭТОЙ записи: слот тройки — это
    ///   [`crate::formation::FormationKind`] отряда, а его надо чем-то
    ///   заполнить ([`data::formation::mask_slot`]).
    ///
    /// Мёртвый к моменту исполнения офицер (`unit.script:6284` разыменует
    /// `nil` — в оригинале это сбой) у нас просто no-op, как требует спека
    /// `docs/spec/squad-assembly.md` §8 п. 9.
    pub(super) fn assemble_squad(&mut self, officer: UnitId, soldier: u16, formation: u16) {
        let Some(off) = self.unit(officer) else {
            return;
        };
        let (owner, at, off_class) = (off.owner, off.pos, off.class);
        let Some(cid) = self.players.get(owner as usize).map(|p| p.nation) else {
            return;
        };
        let off_sid = self.classes[off_class as usize].sid.clone();
        let Some(entry) = data::formation::entry_by_officer(&off_sid, cid) else {
            return;
        };
        let Some(sol_class) = self.classes.get(soldier as usize) else {
            return;
        };
        if !data::formation::accepts(entry, sol_class.sid.as_str()) {
            return;
        }
        let Some(def) = formation::CATALOG.get(formation as usize) else {
            return;
        };
        let Some(kind) = data::formation::mask_slot(entry, def.sid)
            .and_then(crate::formation::FormationKind::from_slot)
        else {
            return;
        };
        let reqcount = def.count_units() as usize;
        if reqcount == 0 {
            return;
        }
        let rad = squad::ASSEMBLY_RADIUS_TILES;
        // Класс барабанщика — по sid ИЗ ЗАПИСИ (`unit.script:6289`). Линейный
        // поиск, а не `classgen::class_index`: вектор классов сортирован по
        // sid только у сборки из данных, а сценарные наборы кладут классы в
        // своём порядке (`scenario::m1_classes`).
        let Some(drum_class) = self
            .classes
            .iter()
            .position(|c| c.sid == entry.drummer)
            .map(|i| i as u16)
        else {
            return;
        };
        let Some(drummer) = squad::find_nearest_unit(self, at, rad, owner, drum_class) else {
            return;
        };
        let members =
            squad::find_units_and_fill_list(self, at, rad, owner, soldier, reqcount, true);
        if members.len() < reqcount {
            return;
        }
        let (officer, drummer) = if data::formation::has_commanders(entry) {
            (Some(officer), Some(drummer))
        } else {
            (None, None)
        };
        self.create_squad(owner, kind, formation, members, officer, drummer);
    }

    /// `_player_CreateSquad` (`data/scripts/lib/player.script:910-975`) плюс
    /// хвост `WriteSquadNew` — постановка свежего отряда в строй
    /// (`writesquadnew.inc:126-129`). Общее тело двух путей сборки:
    /// [`World::form_squad`] (состав пришёл готовым) и
    /// [`World::assemble_squad`] (состав набран радиусом).
    fn create_squad(
        &mut self,
        owner: u8,
        kind: FormationKind,
        formation: u16,
        members: Vec<UnitId>,
        officer: Option<UnitId>,
        drummer: Option<UnitId>,
    ) {
        let capacity = formation::CATALOG[formation as usize].count_units() as usize;
        let members: Vec<UnitId> = members.into_iter().take(capacity).collect();
        let s = self.squads.len();
        if s > u16::MAX as usize {
            return;
        }
        // Первичная раскладка по маске — с задней шеренги
        // (`_player_SetSquadFormation`, player.script:824-859). Флаг
        // `fNeedRebuild` свежего отряда (`classes.script:887`) означает, что
        // первый же приказ раздаст клетки заново, по фактическим позициям.
        let grid = squad::fill_grid(
            &formation::CATALOG[formation as usize],
            &members,
            officer,
            drummer,
        );
        self.squads.push(Squad {
            alive: true,
            owner,
            kind,
            formation,
            base_count: capacity as u32,
            soldiers: members,
            officer,
            drummer,
            // Фронт свежего отряда — НОЛЬ. `TSquad` заводится
            // `FillMem(result, SizeOf(TSquad), 0)` (`classes.script:1122-1123`), а
            // у `fDirX/fDirZ` РОВНО ОДИН ВЫЧИСЛЯЮЩИЙ источник — конец WriteMove
            // (`writemove.inc:51-52`), уже ПОСЛЕ `_squad_RebuildGrid`
            // (`writemove.inc:46`); остальные две записи только переносят готовое
            // значение (копия в `TSquad.Assign`, `classes.script:975-976`, и чтение
            // сейва, `serial.script:1119-1120`). Создание (`player.script:955-966`)
            // их не трогает: там ставится направление ГРУППЫ
            // (`GroupSetDirectPosAndDirByHandle`, `player.script:966`), а не поля
            // отряда. Отсюда следствие, ради которого ноль и нужен:
            // `angle := VectorAngle(fDirX, 0, fDirZ, dirX, 0, dirZ)`
            // (`squad.script:335`) на ПЕРВОЙ постановке считается от НУЛЕВОГО
            // вектора. Что `VectorAngle` при этом не вернёт > 90, из скриптов НЕ
            // выводится (`docs/spec/lib-orphans.md` §8) — но на поведение это не
            // влияет: у свежего отряда взведён `need_rebuild`, и первая постановка
            // всё равно уходит в полную пересборку (`squad.rs:552`, `:560`), где
            // `reflect` не участвует.
            dir: V2::ZERO,
            grid,
            need_rebuild: true,
            stand_ground: false,
            aggressive: false,
            hold: false,
            hold_progress: 0,
            moving: false,
            bonus: formation::CATALOG[formation as usize].bonus,
        });
        let ids: Vec<UnitId> = self.squads[s]
            .soldiers
            .iter()
            .copied()
            .chain([officer, drummer].into_iter().flatten())
            .collect();
        for id in ids {
            if let Some(u) = self.unit_mut(id) {
                u.squad = Some(s as u16);
            }
        }
        // Встать в строй вокруг текущего центра масс. Постановка строя —
        // `_player_SetSquadFormation` с `bCenter = false`
        // (player.script:867-869), то есть строй уходит ЗА центр отряда.
        let (mut sum, mut n) = (V2::ZERO, 0i32);
        for id in self.squads[s].members(self).collect::<Vec<_>>() {
            sum = sum + self.unit(id).map(|u| u.pos).unwrap_or(V2::ZERO);
            n += 1;
        }
        let inv = Fx::from_num(n.max(1));
        let center = self.map.clamp(V2::new(sum.x / inv, sum.y / inv));
        // Фронт постановки — НЕ `Squad::dir` (он сейчас нулевой) и не запасной
        // север: сборка заканчивается вызовом
        // `_player_SetSquadFormation(plhnd, sqind, formind, bposition, True)`
        // (`writesquadnew.inc:129`) с `bposition = True` (жест панели,
        // `gui/menu.inc/eventunitcontrol.inc:413`), а тот берёт фронт из
        // `_squad_GetCentralPosAndDir` (`player.script:863` →
        // `squad.script:605-643`) — по сумме разворотов САМИХ бойцов, с запасным
        // `(1, 0)` при нулевой сумме (`squad.script:638-639`). Ветка
        // `writesquadnew.inc:133-138`, где тот же фронт считается вручную,
        // ЗАКОММЕНТИРОВАНА и не работает.
        let dir = self.squad_central_dir(s);
        self.squad_move(s, center, dir, false, MovePlacement::Internal, true);
    }

    /// Смена строя УЖЕ СОБРАННОГО отряда — `_player_SetSquadFormation`
    /// (data/scripts/lib/player.script:792-886) под ветку клавиш `J`/`K`/`L` при показанном в
    /// панели отряде (data/gui/menu.inc/onshortcut.inc:427-464).
    ///
    /// Состав НЕ меняется: процедура пишет `fFormation`, `fWidth/fHeight`,
    /// четыре бонуса и заново раскладывает `arGrid` (:801-812, :819-859), а
    /// `fList` и `fBaseCount` не трогает вовсе. Поэтому у нас остаются теми же
    /// [`Squad::soldiers`], [`Squad::officer`], [`Squad::drummer`] и
    /// [`Squad::base_count`], а меняются `formation`, `kind`, `bonus` и сетка.
    ///
    /// Три правила ветки оригинала, воспроизведённые здесь буквально:
    ///
    /// 1. **Маска считается ОДИН раз** — `GetFormationInfo` зовётся до цикла и
    ///    для отряда ИЗ ПАНЕЛИ (data/gui/menu.inc/onshortcut.inc:435, :441), а полученный
    ///    `formInd` уходит каждому выделенному отряду (:450). Отряда «из
    ///    панели» у ядра нет, поэтому его роль играет ПЕРВЫЙ отряд списка
    ///    `units`; отряд с другим офицером получит ту же маску, как и в
    ///    оригинале (спека §7, строка «офицер не владеет маской»).
    /// 2. **Порог маски — `fBaseCount`**, вместимость сборки, а НЕ число живых
    ///    (`TSquad(psquad).fBaseCount>=...count[k]`, data/gui/menu.inc/onshortcut.inc:69):
    ///    полудохлый отряд получает маску на исходный штат и оставляет клетки
    ///    пустыми.
    /// 3. **`bSetPosition = True`** (data/gui/menu.inc/onshortcut.inc:450) — после раскладки
    ///    отряд получает приказ движения в собственный центр
    ///    (data/scripts/lib/player.script:860-867), поэтому перестроение видимо.
    ///
    /// Фронт берётся из `_squad_GetCentralPosAndDir`
    /// (data/scripts/lib/squad.script:605-643) — из РАЗВОРОТОВ САМИХ ЮНИТОВ
    /// (`World::squad_central_dir`), а НЕ из
    /// `TSquad.fDirX/fDirZ`: на марше и сразу после ближнего боя они разные, и
    /// рота у оригинала перестраивается лицом туда, куда смотрят бойцы.
    /// Разбор — `docs/design/ya5-formations.md` §12.2.
    pub(super) fn set_squad_formation(&mut self, units: &[UnitId], kind: FormationKind) {
        // Отряды выделения — в порядке присланного списка, без повторов.
        let mut squads: Vec<usize> = Vec::new();
        for id in units {
            let Some(s) = self.unit(*id).and_then(|u| u.squad) else {
                continue;
            };
            let s = s as usize;
            if self.squads[s].alive && !squads.contains(&s) {
                squads.push(s);
            }
        }
        let Some(&first) = squads.first() else {
            return;
        };
        // Чужой отряд в цикл оригинала попасть не может: он идёт по
        // `gPlayer[plInd].squads` нажавшего (data/gui/menu.inc/onshortcut.inc:443).
        let owner = self.squads[first].owner;
        squads.retain(|s| self.squads[*s].owner == owner);
        // Запись офицера — по маске отряда из панели: `fOfficerID` мы не
        // храним, набор масок от подмены записи не меняется
        // ([`data::formation::entry_of_mask`]).
        let Some(entry) = data::formation::entry_of_mask(self.squads[first].def().sid) else {
            return;
        };
        // Пустой слот строя (у артиллерии живёт только слот 0,
        // data/gui/menu.inc/showunitcontrol.inc:1548) и маска мельче штата дают пустой `s2` —
        // ветка `if s2<>''` не срабатывает, и НИ ОДИН отряд не перестраивается
        // (data/gui/menu.inc/onshortcut.inc:438).
        let Some(formation) = formation::pick(entry, kind, self.squads[first].base_count) else {
            return;
        };
        let def = &formation::CATALOG[formation as usize];
        for s in squads {
            // Список отряда держит только живых (`TSquad.Remove`,
            // data/scripts/lib/classes.script:1010-1026), поэтому павшие клеток не занимают.
            let soldiers: Vec<UnitId> = self.squads[s]
                .soldiers
                .iter()
                .copied()
                .filter(|id| self.unit(*id).is_some())
                .collect();
            let officer = self.squads[s].officer.filter(|id| self.unit(*id).is_some());
            let drummer = self.squads[s].drummer.filter(|id| self.unit(*id).is_some());
            let sq = &mut self.squads[s];
            sq.kind = kind;
            sq.formation = formation;
            sq.bonus = def.bonus;
            // `arGrid` обнуляется и раздаётся заново, с задней шеренги
            // (data/scripts/lib/player.script:819-859); клетки `O` снова достаются офицеру и
            // барабанщику (:845-858).
            sq.grid = squad::fill_grid(def, &soldiers, officer, drummer);
            // bSetPosition: приказ движения в СВОЙ центр масс, `bAddOrder =
            // false`, `bCenter = false` (data/scripts/lib/player.script:863-867).
            let Some(center) = self.squad_center(s) else {
                continue;
            };
            // Фронт — из разворотов членов (data/scripts/lib/squad.script:620-640), а не
            // `Squad::dir`: `order_front` берёт явный dir как есть
            // (issue.rs, ветка `dir != V2::ZERO`).
            let dir = self.squad_central_dir(s);
            let goal = self.map.clamp(center);
            self.squad_move(s, goal, dir, false, MovePlacement::Internal, true);
        }
    }

    /// Отряд, на который действуют ПОПОЛНЕНИЕ и РОСПУСК —
    /// `_player_GetFirstSelectedSquad` (data/scripts/lib/player.script:728-738).
    ///
    /// Оригинал перебирает `gPlayer[plInd].squads` ПО ИНДЕКСУ и берёт первый с
    /// `fSelected`, поэтому «первый выделенный» — это отряд с НАИМЕНЬШИМ
    /// индексом, а не первый в порядке выделения. У нас индекс отряда — слот
    /// `World::squads`, значит то же самое даёт минимум по слотам юнитов
    /// списка. Этим `FillSquad`/`DisbandSquad` отличаются от
    /// [`World::set_squad_formation`], которая идёт по ВСЕМ отрядам списка
    /// (data/gui/menu.inc/onshortcut.inc:443-448 против `:470`, `:482`).
    fn first_selected_squad(&self, units: &[UnitId]) -> Option<usize> {
        units
            .iter()
            .filter_map(|id| self.unit(*id).and_then(|u| u.squad))
            .map(|s| s as usize)
            .filter(|s| self.squads[*s].alive)
            .min()
    }

    /// **Пополнение отряда** — `_player_FillSquad`
    /// (data/scripts/lib/player.script:996-1050) под кнопку панели и клавишу
    /// `F` (data/gui/menu.inc/onshortcut.inc:467-477).
    ///
    /// **Состав — первый гейт процедуры** (кирпич N-K115): всё тело стои́т под
    /// `if goSquadHnd <> 0` (`:1006`), где `goSquadHnd :=
    /// _unit_GetSquadUnit(pSquad)` (`:1005`) при `TSquad.GetCount = 0`
    /// возвращает 0 (`data/scripts/lib/unit.script:9942-9945`). То есть отряд
    /// без живых членов и в оригинале не доходит до
    /// `_squad_GetCentralPosAndDir` (`:1020`), и поиска вокруг `(0, 0)` не
    /// бывает ни у него, ни у нас: наш ранний выход — тот же самый гейт.
    ///
    /// Порядок ровно как у оригинала:
    ///
    /// 1. `needCount := fBaseCount − GetCount`, и по единице обратно за
    ///    офицера и барабанщика (`:1011-1015`) — то есть штат считается по
    ///    РЯДОВЫМ. У нас настоящие командиры лежат вне
    ///    [`crate::squad::Squad::soldiers`], поэтому та же величина —
    ///    `base_count − base_units_alive`. `needCount <= 0` (отряд полон) —
    ///    выход без единого изменения (`:1017`).
    /// 2. Центр и фронт снимаются `_squad_GetCentralPosAndDir` ДО пополнения
    ///    (`:1020`) и тот же самый центр уходит в приказ уже ПОСЛЕ него
    ///    (`:1037`).
    /// 3. Класс добора — тип ПОСЛЕДНЕГО юнита списка отряда
    ///    (`_unit_GetSquadUnit`, data/scripts/lib/unit.script:9940-9945).
    ///    Список оригинала — офицер, барабанщик, затем рядовые, так что это
    ///    рядовой; у нас рядовые лежат отдельным вектором, и «последний» —
    ///    последний ЖИВОЙ рядовой. Отряд, у которого рядовых не осталось
    ///    вовсе, до сюда не доживает: авто-роспуск срабатывает раньше
    ///    (`progress.inc:15`, [`crate::squad::post`]).
    /// 4. Набор — `_unit_FindUnitsAndFillList`
    ///    (data/scripts/lib/unit.script:6189-6276) с
    ///    `bSearchNearest = True, bSearchSquad = False, precise = 1`: только
    ///    свои (`TObj.pl = plInd`), только того же класса, только
    ///    существующие (`gc_statetag_essential_none` — не в рождении и не в
    ///    смерти, у нас [`crate::world::Unit::is_playable`]), только НЕ
    ///    охраняющие (`_unit_IsGuard`, `:3491-3508`) и только СВОБОДНЫЕ
    ///    (`TObj.squad < 0`): из чужого отряда набор никого не переманивает
    ///    (`_squad_AddUnit(..., inSquad = false)`, squad.script:33-48).
    ///    Радиус — [`crate::squad::FILL_RADIUS_TILES`], набор обрывается ровно
    ///    на `needCount`.
    /// 5. Новобранцы дописываются в ХВОСТ списка (`:1026-1032`), затем
    ///    `_player_SetSquadFormation` с УЖЕ СТОЯЩИМ `fFormation` и
    ///    `bSetPosition = False` (`:1033`) — то есть сетка раскладывается
    ///    заново с задней шеренги, а маска, `base_count`, `kind` и бонусы
    ///    остаются прежними, — и отдельной строкой идёт приказ движения в
    ///    снятый заранее центр (`:1035-1037`, `bAddOrder = false`,
    ///    `bCenter = false`).
    ///
    /// **Порядок кандидатов** — кольцами шириной `24/25 = 0.96` тайла, внутри
    /// кольца по ячейкам скан-сетки: общий с набором нового отряда
    /// [`crate::squad::find_units_and_fill_list`] (кирпич N-K88, спека
    /// `docs/spec/squad-assembly.md` §4.4). До него здесь стояло «по
    /// возрастанию расстояния, ничья по индексу слота» — вариант (а)
    /// `squad-management.md` §11.1, взятый, когда кольцевой обход считался
    /// невыводимым.
    ///
    /// Пополнять некем — мир не меняется вовсе: ни приказа, ни отказа
    /// (`addCount = 0`, `:1023`).
    pub(super) fn fill_squad(&mut self, units: &[UnitId]) {
        let Some(s) = self.first_selected_squad(units) else {
            return;
        };
        let owner = self.squads[s].owner;
        // Штат считается по рядовым (player.script:1011-1015).
        let alive = self.squads[s].base_units_alive(self);
        let need = self.squads[s].base_count.saturating_sub(alive);
        if need == 0 {
            return;
        }
        // Тип добираемых — по последнему ЖИВОМУ рядовому
        // (`_unit_GetSquadUnit`, unit.script:9940-9945).
        let sample = self.squads[s]
            .soldiers
            .iter()
            .rev()
            .copied()
            .find(|id| self.unit(*id).is_some());
        let Some(class) = sample.and_then(|id| self.unit(id).map(|u| u.class)) else {
            return;
        };
        // Центр и фронт — ДО пополнения (player.script:1020).
        let Some(center) = self.squad_center(s) else {
            return;
        };
        let dir = self.squad_central_dir(s);

        // Тот же `_unit_FindUnitsAndFillList`, что у сборки, но с ДВУМЯ
        // другими аргументами (`player.script:1022`): радиус — 24 тайла без
        // множителя 1.25, и `bClearLess = False`, то есть пополнение добирает
        // сколько нашлось, а не отказывается целиком.
        let picked = squad::find_units_and_fill_list(
            self,
            center,
            squad::FILL_RADIUS_TILES,
            owner,
            class,
            need as usize,
            false,
        );
        if picked.is_empty() {
            return;
        }
        for id in picked {
            if let Some(u) = self.unit_mut(id) {
                u.squad = Some(s as u16);
            }
            self.squads[s].soldiers.push(id);
        }

        // `_player_SetSquadFormation(..., TSquad.fFormation, False, ...)`
        // (player.script:1033): та же маска, тот же `base_count` — только
        // сетка раскладывается заново, с задней шеренги (`:819-859`).
        let def = &formation::CATALOG[self.squads[s].formation as usize];
        let soldiers: Vec<UnitId> = self.squads[s]
            .soldiers
            .iter()
            .copied()
            .filter(|id| self.unit(*id).is_some())
            .collect();
        let officer = self.squads[s].officer.filter(|id| self.unit(*id).is_some());
        let drummer = self.squads[s].drummer.filter(|id| self.unit(*id).is_some());
        self.squads[s].grid = squad::fill_grid(def, &soldiers, officer, drummer);
        // `_player_SetSquadPosition(..., posX, posZ, dirX, dirZ, false, false,
        // mode_default, ...)` (player.script:1035-1037) — приказ в снятый
        // ЗАРАНЕЕ центр, фронтом из разворотов бойцов.
        let goal = self.map.clamp(center);
        self.squad_move(s, goal, dir, false, MovePlacement::Internal, true);
    }

    /// **Роспуск отряда** — `_misc_DisbandSquad`
    /// (data/scripts/lib/misc.script:2893-2935) под кнопку панели
    /// (data/gui/menu.inc/onshortcut.inc:478-497).
    ///
    /// Гейтов «в бою», «на марше», «в строю» у оригинала НЕТ; единственное
    /// исключение — обучающая миссия `tutcam/tutmis2` (`:479`), которой у нас
    /// нет. Тело роспуска у нас общее с авто-роспуском по потерям
    /// ([`crate::squad::disband`]): членам снимается `squad`, отряд гасится.
    /// Бонусы строя пропадают сами — они читаются по принадлежности к
    /// живому отряду, как `TObj.squad >= 0` у оригинала
    /// (`miscext2.script:343-355`).
    ///
    /// Приказы членов НЕ трогаются: процедура оригинала очередь приказов не
    /// открывает (`docs/spec/squad-management.md` §5.2), и юнит, шедший в свою
    /// клетку, продолжит идти.
    ///
    /// `TSquadList.Delete` оригинала сдвигает индексы отрядов ПОСЛЕ
    /// удалённого (classes.script:1140-1157); у нас слот остаётся на месте с
    /// `alive = false` — [`crate::world::Unit::squad`] хранит номер слота, а
    /// слоты не переиспользуются, так что сдвигать нечего.
    pub(super) fn disband_squad(&mut self, units: &[UnitId]) {
        let Some(s) = self.first_selected_squad(units) else {
            return;
        };
        squad::disband(self, s);
    }

    /// «Стоп» выделенным — `_player_StopSelectedUnits`
    /// (data/scripts/lib/player.script:559-605); переносится локальная ветка
    /// `:563-587`, сетевая половина (`:589-604`) в lockstep не нужна: команда
    /// и так едет всем.
    ///
    /// Порядок оригинала важен и повторён:
    ///
    /// 1. **Одиночки** — обход по УБЫВАНИЮ (`:566`), каждому `_unit_Stop`
    ///    (`:570`). Фильтр `:569` («здание слушает, только если башня») здесь
    ///    не нужен: постройки у нас лежат в отдельном массиве и приходят
    ///    отдельной командой [`crate::Command::StopBuildings`].
    /// 2. **Отряды** — обход по убыванию (`:573`): центр и фронт даёт
    ///    `_squad_GetCentralPosAndDir` (`:581` → squad.script:605-643), затем
    ///    `_player_SetSquadPosition(..., bAddOrder = False, bCenter = True,
    ///    ...)` (`:582`) и `_player_StopSquad` (`:583` → `:482-491`).
    ///
    /// Отдельного списка отрядов у команды нет: в оригинале члены отряда в
    /// `gSelectedObjects` не попадают вовсе — ветки выделения
    /// «в отряде» (`gui/menu.inc/onselection.inc:64-120`) и «сам по себе»
    /// (`:121-137`, добавление списку — `:135`) взаимоисключающие. У нас
    /// список один, и отрядных отбирает поле [`crate::Unit::squad`]. Отряды
    /// идут в порядке ПЕРВОГО вхождения с конца списка — наш аналог `downto`
    /// по `gSelectedSquads`; на исход он не влияет (отряды не делят
    /// состояния), только на порядок обхода.
    ///
    /// **Бойцы никуда не идут.** `_player_SetSquadPosition` выдаёт каждому
    /// занятому месту сетки приказ движения (`writemove.inc:125`), но строкой
    /// ниже `_player_StopSquad` зовёт `_unit_Stop` каждому члену
    /// (`player.script:489`), а тот начинается с `_unit_ClearOrders`
    /// (`unit.script:4769`): приказы раскладки не `static` и стираются
    /// целиком. Что состояние `WriteMove` отрабатывает СИНХРОННО (то есть
    /// успевает до строки `:583`), видно из `player.script:903-904` —
    /// `_player_WriteSquadNew` читает результат состояния строкой ниже вызова.
    ///
    /// Наблюдаемое у «стопа» отряда, стало быть, не марш, а новое СОСТОЯНИЕ:
    /// фронт по разворотам самих бойцов (`writemove.inc:51-52`), сброшенные
    /// `fHoldMode`, `fHoldModeProgress`, `fStandGround` (`:42-44`), снятый у
    /// каждого поставленного бойца `bstandground` (`:120`) и ПЕРЕПРИСВОЕННЫЕ
    /// клетки строя (`_squad_RebuildGrid`, `:46`) — последнее видно уже на
    /// СЛЕДУЮЩЕМ приказе движения: отряд собирается, не перекрещиваясь.
    ///
    /// `bCenter = True` (`player.script:582`) — не то же самое, что смена
    /// строя (`:867`, `bCenter = false`): сетка центрируется на текущем центре
    /// отряда по ОБЕИМ осям (`writemove.inc:93-94`), а не вешается позади
    /// точки приказа (`:88-89`). Все восемь вызовов
    /// `_player_SetSquadPosition` сведены в `docs/spec/stop-order.md` §4.1:
    /// `True` встречается только в паре со `StopSquad`.
    ///
    /// НЕ ПЕРЕНЕСЕНО (разбор — `docs/design/nk114-stop-order.md`):
    /// `fAttackMode := (mode = attack)` по среднему режиму прежних приказов
    /// (`writemove.inc:41`, `_misc_GetSquadMoveMode`, misc.script:2145-2174) —
    /// такого поля у [`crate::squad::Squad`] нет; и разброс раскладки
    /// `(0.5 − random)·radius·1.1` с двумя бросками ГПСЧ на бойца
    /// (`writemove.inc:101`, `:112-114`) — его у нас нет НИ В ОДНОМ пути
    /// WriteMove, а не только здесь. Отряд без живых членов сюда не приходит
    /// (замер кирпича N-K115): выделять его некем, а тот же гейт состава есть
    /// и у оригинала — `unit.script:3916-3922` распускает опустевший отряд на
    /// месте.
    pub(super) fn stop_units(&mut self, units: &[UnitId]) {
        // Отряды выделения — по первому вхождению С КОНЦА списка
        // (`for i := squads.GetCount-1 downto 0`, player.script:573).
        let mut squads: Vec<usize> = Vec::new();
        for id in units.iter().rev() {
            let Some(s) = self.unit(*id).and_then(|u| u.squad) else {
                continue;
            };
            let s = s as usize;
            if self.squads[s].alive && !squads.contains(&s) {
                squads.push(s);
            }
        }
        // 1. Одиночки (`player.script:566-571`).
        for id in units.iter().rev() {
            let in_squad = self
                .unit(*id)
                .and_then(|u| u.squad)
                .is_some_and(|s| squads.contains(&(s as usize)));
            if !in_squad {
                self.stop_unit(*id);
            }
        }
        // 2. Отряды (`player.script:573-584`).
        for s in squads {
            // `_squad_GetCentralPosAndDir` (`:581`): центр масс и средний
            // разворот живых членов.
            let Some(center) = self.squad_center(s) else {
                continue;
            };
            // Вольность 1: `clamp` — наш; оригинал `posx/posz` не проверяет
            // ничем (`player.script:581-582`). Центр масс живого отряда лежит
            // внутри карты по построению, так что клампу тут нечего делать.
            let goal = self.map.clamp(center);
            let dir = self.squad_central_dir(s);
            // Вольность 2: `order_front` нормирует ВТОРОЙ раз — оригинал
            // нормирует один (`squad.script:630-634`). Здесь это тождество:
            // `squad_central_dir` отдаёт либо единичный вектор, либо запасной
            // `(1, 0)`, поэтому ветка «фронт не задан» недостижима. Вызов
            // оставлен ради единой цепочки с N-K109 и сменой строя.
            let dir = World::order_front(dir, goal, center, self.squads[s].dir);
            // `_player_SetSquadPosition(..., bCenter = True)` (`:582`).
            self.squad_form_up(s, goal, dir, false, MovePlacement::Centered, true);
            // `_player_StopSquad` (`:583` → `:482-491`): `_unit_Stop` каждому
            // члену, и приказы раскладки исчезают, не начав исполняться.
            for id in self.squads[s].members(self).collect::<Vec<_>>() {
                self.stop_unit(id);
            }
        }
    }

    /// `_unit_Stop` (data/scripts/lib/unit.script:4767-4774): очередь сносится
    /// целиком (`_unit_ClearOrders`, `:4769`), STO обнуляется (`:4771`), юнит
    /// встаёт на месте (`STP := собственная позиция`, `:4772`) и покидает
    /// состояние атаки (`move_idle or action_none`, `:4773`). Флаги
    /// поведения (`bstandground`, `bsearchenemy`) и тег оружия не трогаются —
    /// их в процедуре нет.
    fn stop_unit(&mut self, id: UnitId) {
        if let Some(u) = self.unit_mut(id) {
            crate::orders::clear_orders(u);
            u.chase = None;
            crate::orders::interrupt_attack(u);
        }
    }

    /// Фронт отряда по `_squad_GetCentralPosAndDir`
    /// (data/scripts/lib/squad.script:605-643) — вторая половина процедуры,
    /// первую (центр масс) считает [`World::squad_center`].
    ///
    /// Складываются РАЗВОРОТЫ членов
    /// (`GetGameObjectTransformedVirtualDirection*ByHandle`, `:622-623`) —
    /// у нас [`crate::Unit::facing`], такая же часть состояния, как и там
    /// (движение выставляет её мгновенно, `movement::run`; артиллерия и бой
    /// доворачивают шагами). Сумма ДЕЛИТСЯ на число членов (`:628-629`) и лишь
    /// потом нормируется (`:630-634`): порядок сохранён, потому что у Fx от
    /// него зависит округление. Нулевая сумма — фронт `(1, 0)` (`:636-640`).
    ///
    /// Запасной восток лежит ВНУТРИ `if count > 0` (`squad.script:614`),
    /// поэтому отряд БЕЗ живых членов уносит наружу тот ноль, которым
    /// процедура начинается (`cDirX := 0; cDirZ := 0`, `squad.script:611-612`):
    /// на восток пустой отряд не разворачивается.
    ///
    /// Что дальше делают с этим нулём — у нас и в оригинале РАЗНОЕ. В
    /// оригинале он доезжает СЫРЫМ: `_player_SetSquadPosition` →
    /// `_player_SetGroupPosition` (`player.script:495-533`) ничего не
    /// подставляет — `fdirx/fdirz` кладутся как есть (`:522-523`) и уходят в
    /// `WriteMove` (`:531`), а тот пишет `TSquad.fDirX := dirX;
    /// TSquad.fDirZ := dirZ` (`units/global.inc/writemove.inc:51-52`). То
    /// есть у пустого отряда фронт стал бы `(0, 0)`, и цель приказа тоже
    /// `(0, 0)` (позицию даёт та же процедура и при `count = 0` она нулевая).
    /// У нас ноль — условленное «фронт приказом не задан»
    /// ([`World::order_front`] оставит прежний фронт или довернёт по вектору
    /// движения), но до этого дело не доходит НИ У КОГО (замер кирпича
    /// N-K115). У оригинала отряда без живых членов не существует вовсе:
    /// снятие мёртвого с учёта убирает его из отряда (`TSquad.Remove`,
    /// `data/scripts/lib/unit.script:3916`) и тут же распускает опустевший —
    /// `if TSquad(pSquad).GetCount <= 0 then _misc_DisbandSquad(plHnd, ind,
    /// true)` (`:3917-3922`); пополнение вдобавок стои́т под гейтом состава
    /// (`player.script:1005-1006`). У нас такой отряд живёт максимум до
    /// ближайшего [`crate::squad::post`], и ни один ЖИВОЙ юнит на него уже не
    /// ссылается — значит ни одна команда его не выбирает. Совпадает главное —
    /// на восток пустой отряд не разворачивается.
    pub(super) fn squad_central_dir(&self, s: usize) -> V2 {
        let east = V2::new(Fx::ONE, Fx::ZERO);
        let (mut sum, mut n) = (V2::ZERO, 0i32);
        for id in self.squads[s].members(self) {
            sum = sum + self.unit(id).map(|u| u.facing).unwrap_or(V2::ZERO);
            n += 1;
        }
        // `if count > 0` (`squad.script:614`): без членов ни складывать, ни
        // подставлять нечего — наружу идут нули `squad.script:611-612`.
        if n == 0 {
            return V2::ZERO;
        }
        let inv = Fx::from_num(n);
        let dir = V2::new(sum.x / inv, sum.y / inv).norm();
        if dir == V2::ZERO {
            east
        } else {
            dir
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formation::FormationKind;
    use crate::scenario::{self, CLASS_DRUMMER, CLASS_OFFICER, CLASS_PIKEMAN, CLASS_REITER};
    use crate::{Command, Map};

    /// N-K111. Сравнение сразу после выдачи, до правки личных целей
    /// движением. Одинаковый сид сохраняет разброс writemove.inc:79–116.
    #[test]
    fn squad_move_projects_the_whole_grid_before_personal_targets() {
        use crate::map::{half_cell_center, TAG_TERRAIN};

        let mut open = World::new(19, Map::open(32, 32), scenario::m1_classes());
        let officer = open.spawn(0, CLASS_OFFICER, Map::tile_center(3, 3));
        let drummer = open.spawn(0, CLASS_DRUMMER, Map::tile_center(4, 3));
        let soldiers = (0..15)
            .map(|k| open.spawn(0, CLASS_PIKEMAN, Map::tile_center(2 + k, 4)))
            .collect();
        open.apply(&Command::FormSquad {
            officer,
            drummer,
            soldiers,
            kind: FormationKind::Line,
        });
        let layout = formation::layout(open.squads[0].formation);
        let pitch = formation::cell_step(open.class_of(open.unit(officer).unwrap()).radius);
        let dir = V2::from_int(1, 0);
        let goal = half_cell_center(20, 20) + dir.scale(pitch * i64::from(layout.cols) / 2);
        for (attack, queued) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut clear = open.clone();
            let mut blocked = open.clone();
            blocked.map.set_tag_both(20, 20, TAG_TERRAIN);
            let units = vec![officer];
            let command = if queued {
                Command::Enqueue {
                    units,
                    order: crate::command::OrderRequest::Move { goal, dir, attack },
                }
            } else {
                Command::Move {
                    units,
                    goal,
                    dir,
                    attack,
                }
            };
            clear.apply(&command);
            blocked.apply(&command);
            let slot = usize::from(queued);
            for id in clear.squads[0].members(&clear) {
                let before = clear.unit(id).unwrap();
                let after = blocked.unit(id).unwrap();
                if queued {
                    assert_eq!(before.order, after.order);
                }
                let Order::Move { goal: before, .. } = crate::orders::slot(before, slot) else {
                    panic!("нет личной цели");
                };
                let Order::Move {
                    goal: after, field, ..
                } = crate::orders::slot(after, slot)
                else {
                    panic!("нет личной цели");
                };
                assert_eq!(after - before, V2::new(-Fx::ONE / 2, Fx::ZERO));
                assert!(!blocked.map.blocked_at(field));
            }
        }
    }

    /// Кирпич N-K113. У отряда, в котором не осталось живых членов, фронт для
    /// приказа — НОЛЬ, а не восток: запасное `(1, 0)` в оригинале лежит
    /// ВНУТРИ `if count > 0` (`data/scripts/lib/squad.script:614`, сами
    /// значения — `:638-639`), поэтому наружу уходят нули, которыми
    /// процедура начинается (`:611-612`).
    ///
    /// Проверяется не константа, а то, ЧТО ОТРЯД ДЕЛАЕТ с этим фронтом — по
    /// НАШЕЙ модели приказа: ноль в [`World::order_front`] значит «фронт
    /// приказом не задан», поэтому вырожденный приказ в собственный центр
    /// оставляет отряду ПРЕЖНИЙ фронт, тогда как восток развернул бы строй.
    /// Оригинал трактует тот же ноль ИНАЧЕ и никакой подстановки не делает:
    /// `_squad_GetCentralPosAndDir` → `_player_SetSquadPosition` →
    /// `_player_SetGroupPosition` (`player.script:495-533`, фронт кладётся
    /// как есть на `:522-523`) → `WriteMove`, где `fDirX := dirX;
    /// fDirZ := dirZ` (`data/scripts/units/global.inc/writemove.inc:51-52`) —
    /// у пустого отряда фронт и цель приказа стали бы `(0, 0)`. Общее у нас
    /// с ним ровно то, что закрепляет тест: на восток пустой отряд не
    /// разворачивается. Гейта состава нет у пути смены строя (`:863`, под
    /// `if (bSetPosition)` на `:860`) и у пути стопа (`:581`, под
    /// `psquad <> nil` на `:576`), а вот у пополнения он есть
    /// (`:1005-1006`, замер кирпича N-K115) — и, главное, самого пустого
    /// отряда в оригинале не бывает: смерть последнего члена распускает отряд
    /// на месте (`unit.script:3916-3922`). У нас он живёт до ближайшего
    /// [`crate::squad::post`] и командой недостижим, поэтому цепочка в тесте
    /// собрана вручную.
    #[test]
    fn squad_without_live_members_keeps_front_instead_of_turning_east() {
        let mut w = World::new(3, Map::open(96, 96), scenario::m1_classes());
        let soldiers: Vec<UnitId> = (0..36)
            .map(|k| w.spawn(0, CLASS_PIKEMAN, Map::tile_center(30 + k % 8, 30 + k / 8)))
            .collect();
        let officer = w.spawn(0, CLASS_OFFICER, Map::tile_center(28, 30));
        let drummer = w.spawn(0, CLASS_DRUMMER, Map::tile_center(28, 32));
        w.step(&[Command::FormSquad {
            officer,
            drummer,
            soldiers,
            kind: FormationKind::Line,
        }]);
        let s = 0;
        let front = w.squads[s].dir;
        assert_ne!(front, V2::ZERO, "у собранного отряда фронт есть");
        assert_ne!(
            front,
            V2::new(Fx::ONE, Fx::ZERO),
            "прежний фронт не должен совпасть с запасным востоком"
        );
        let center = w.squad_center(s).expect("отряд ещё жив");

        // Весь состав погиб, отряд остался.
        for id in w.squads[s].members(&w).collect::<Vec<_>>() {
            w.kill(id);
        }
        assert!(w.squad_center(s).is_none(), "живых членов не осталось");

        // Та же цепочка, что у смены строя: фронт из разворотов членов →
        // приказ в собственный центр (`player.script:860-868`).
        let dir = w.squad_central_dir(s);
        let goal = w.map.clamp(center);
        let ordered = World::order_front(dir, goal, center, w.squads[s].dir);
        w.squad_form_up(s, goal, ordered, false, MovePlacement::Centered, true);
        assert_eq!(
            w.squads[s].dir, front,
            "пустой отряд сохраняет фронт, а не разворачивается на восток"
        );
    }

    /// m1-набор классов плюс «пушка»: класс с sid `cannon`, у которого есть
    /// артиллерийская запись строя без командиров (`country.script:2564`,
    /// `crates/data/src/formation.rs:631`). Боевые числа взяты у рейтара —
    /// в этих тестах важен только sid.
    fn classes_with_cannon() -> (Vec<crate::class::UnitClass>, u16) {
        let mut classes = scenario::m1_classes();
        let mut cannon = classes[CLASS_REITER as usize].clone();
        cannon.sid = "cannon".into();
        classes.push(cannon);
        let id = (classes.len() - 1) as u16;
        (classes, id)
    }

    /// Кирпич N-K143. Пара пушек — законный отряд: у артиллерийской записи
    /// командиров нет (`officersid = drummersid = units[0]`,
    /// `country.script:2313-2315`; набор масок этой записи —
    /// `country.script:2564`), назначенная интерфейсом пара идёт в клетки
    /// `*`, а самая малая маска `LINE2PUS` — это `*.*`, ровно две таких
    /// клетки (`data/game/var/formations.cfg:1818-1826`; вместимость — число
    /// звёздочек, `lib/init.script:58-63`). В оригинале обе пушки приносит
    /// один и тот же поиск по радиусу, «офицер» попадает в список первым
    /// (`unit.script:6227`), и `count >= reqcount` выполняется на двух
    /// (`unit.script:6301-6302`). У нас клиент шлёт ту же пару как
    /// `officer`/`drummer` с ПУСТЫМ `soldiers` — третьего юнита у пары нет.
    #[test]
    fn gun_pair_without_soldiers_forms_squad() {
        let (classes, cannon) = classes_with_cannon();
        let mut w = World::new(2, Map::open(96, 96), classes);
        let a = w.spawn(0, cannon, Map::tile_center(30, 30));
        let b = w.spawn(0, cannon, Map::tile_center(31, 30));
        w.step(&[Command::FormSquad {
            officer: a,
            drummer: b,
            soldiers: Vec::new(),
            kind: FormationKind::Line,
        }]);
        assert_eq!(w.squads.len(), 1, "пара пушек обязана дать отряд");
        let s = &w.squads[0];
        assert_eq!(s.soldiers, vec![a, b], "обе пушки — рядовые в клетках `*`");
        assert_eq!(s.officer, None, "командиров у артиллерии нет");
        assert_eq!(s.drummer, None);
        assert_eq!(s.base_count, 2, "штат маски LINE2PUS — две клетки");
        assert_eq!(w.unit(a).map(|u| u.squad), Some(Some(0)));
        assert_eq!(w.unit(b).map(|u| u.squad), Some(Some(0)));
    }

    /// Обратная половина N-K143: гейт на пустоту снят, но пехотный строй с
    /// настоящими офицером и барабанщиком и пустыми рядовыми по-прежнему
    /// отвергается — теперь маской, а не входной проверкой. В оригинале это
    /// `count = 0 >= reqcount` (`reqcount = countunits` самой малой маски,
    /// `LINE15` — пятнадцать клеток) ложно на `unit.script:6301-6302`:
    /// офицер с барабанщиком в список поиска не попадают, они другого типа.
    #[test]
    fn infantry_pair_without_soldiers_is_rejected() {
        let mut w = World::new(2, Map::open(96, 96), scenario::m1_classes());
        let officer = w.spawn(0, CLASS_OFFICER, Map::tile_center(30, 30));
        let drummer = w.spawn(0, CLASS_DRUMMER, Map::tile_center(31, 30));
        w.step(&[Command::FormSquad {
            officer,
            drummer,
            soldiers: Vec::new(),
            kind: FormationKind::Line,
        }]);
        assert!(w.squads.is_empty(), "рядовых нет — строя нет");
        assert_eq!(w.unit(officer).map(|u| u.squad), Some(None));
    }

    /// Пара пушек в отряде состоит РАЗНАЯ: две пушки одного игрока, но уже
    /// занятые отрядом, второй раз не собираются (`u.squad.is_none()`), а
    /// один и тот же юнит дважды в паре — отказ (`officer == drummer`). В
    /// оригинале пару приносит ОДИН поиск, который себя не исключает
    /// (`unit.script:6155-6175`), и `drummerhnd == officerhnd` у артиллерии —
    /// штатный случай; наш отказ отвечает случаю ОДНОГО юнита, отвергаемого
    /// как `count = 1 >= reqcount = 2` ложно (`unit.script:6301-6302`).
    #[test]
    fn gun_pair_rejects_same_unit_twice_and_busy_guns() {
        let (classes, cannon) = classes_with_cannon();
        let mut w = World::new(2, Map::open(96, 96), classes);
        let a = w.spawn(0, cannon, Map::tile_center(30, 30));
        let b = w.spawn(0, cannon, Map::tile_center(31, 30));
        w.step(&[Command::FormSquad {
            officer: a,
            drummer: a,
            soldiers: Vec::new(),
            kind: FormationKind::Line,
        }]);
        assert!(w.squads.is_empty(), "один юнит дважды — не отряд");
        w.step(&[Command::FormSquad {
            officer: a,
            drummer: b,
            soldiers: Vec::new(),
            kind: FormationKind::Line,
        }]);
        assert_eq!(w.squads.len(), 1);
        w.step(&[Command::FormSquad {
            officer: a,
            drummer: b,
            soldiers: Vec::new(),
            kind: FormationKind::Line,
        }]);
        assert_eq!(w.squads.len(), 1, "занятые пушки второго отряда не дают");
    }
}
