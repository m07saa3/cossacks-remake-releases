//! Здания: проверка и постановка (в том числе фундамента), занятость клеток
//! и ворот, урон и снос.

use super::*;

impl World {
    /// Достройка и захват добавляют объект в конец списка (unit.script:3768–3778,
    /// 3798, 3824, miscext.script:914–919). При обходе фильтруем по владельцу.
    pub(crate) fn register_building(&mut self, id: BuildingId) {
        let b = &self.buildings[id.index as usize];
        match self.building_classes[b.class as usize].usage {
            building::USAGE_PORT => self.ports.push(id),
            building::USAGE_TOWER => self.towers.push(id),
            _ => {}
        }
    }

    /// unit.script:3731–3746, 3928. Удаление сохраняет порядок остальных.
    pub(crate) fn unregister_building(&mut self, id: BuildingId) {
        let b = &self.buildings[id.index as usize];
        match self.building_classes[b.class as usize].usage {
            building::USAGE_PORT => self.ports.retain(|&port| port != id),
            building::USAGE_TOWER => self.towers.retain(|&tower| tower != id),
            _ => {}
        }
    }

    pub fn building(&self, id: BuildingId) -> Option<&Building> {
        self.buildings
            .get(id.index as usize)
            .filter(|b| b.alive && b.generation == id.generation)
    }

    /// Пара к [`World::building`] — те же гейты «жив и то же поколение».
    pub(crate) fn building_mut(&mut self, id: BuildingId) -> Option<&mut Building> {
        self.buildings
            .get_mut(id.index as usize)
            .filter(|b| b.alive && b.generation == id.generation)
    }

    pub fn buildings_alive(&self) -> usize {
        self.buildings.iter().filter(|b| b.alive).count()
    }

    /// Мешает ли живой юнит поставить здание: тело в клетке футпринта
    /// (`_misc_CanPlaceBuilding`, misc.script:5039-5058 — отказ, если тело
    /// ближе `unitRad = 0.26` по обеим осям от центра ячейки).
    pub(super) fn unit_in_way(&self, footprint: &building::Footprint, anchor: (i32, i32)) -> bool {
        let r = Fx::from_num(26) / 100;
        // Юнит внутри шахты снят с карты столкновений (visual_hide,
        // units/building.inc/ontagstates.inc:170-179) и месту не мешает.
        self.units.iter().filter(|u| u.is_playable()).any(|u| {
            footprint.cells_at(anchor).any(|(hx, hz)| {
                let c = building::half_cell_center(hx, hz);
                (u.pos.x - c.x).abs() < r && (u.pos.y - c.y).abs() < r
            })
        })
    }

    /// Свободно ли место для служебного объекта по правилам башни.
    /// При запуске шара проверяется маска 2×2 без класса здания, оплаты
    /// и обрезки координат по краю карты (misc.script:5112,5126).
    /// Порядок проходов: карта, окружение, тела (misc.script:4946–5058).
    pub fn check_tower_site(
        &self,
        footprint: &building::Footprint,
        anchor: (i32, i32),
    ) -> Result<(), PlaceError> {
        building::check_place(&self.map, footprint, anchor, building::CLEARANCE_DEFAULT)?;
        if construction::resource_in_way(self, footprint, anchor, building::USAGE_TOWER) {
            return Err(PlaceError::ResourceInWay);
        }
        if self.unit_in_way(footprint, anchor) {
            return Err(PlaceError::Blocked);
        }
        Ok(())
    }

    /// Полный вердикт постановки — ровно тот, что применит
    /// `Command::PlaceBuilding`: класс, место (карта, рельеф, чужие здания,
    /// запас вокруг), тела юнитов и оплата. Проверка чистая, без эффектов.
    ///
    /// Существует ради клиента: превью «можно/нельзя» рисуется по этому
    /// вызову, и потому не может разъехаться с решением ядра. Своей копии
    /// правил размещения в клиенте быть не должно — расхождение показало бы
    /// игроку «можно» там, где команда молча отвалится.
    pub fn can_place_building(&self, owner: u8, class: u16, pos: V2) -> Result<(), PlaceError> {
        let Some(bc) = self.building_classes.get(class as usize) else {
            return Err(PlaceError::BadClass);
        };
        self.check_site_wall(owner, class, self.map.clamp(pos), &[], &[])?;
        // В песочнице редактора цены нет вовсе (`editor-parity.md` §5):
        // спрашивать про ресурсы незачем, иначе превью красило бы место
        // «нельзя» там, где команда поставит здание.
        if !self.sandbox && !self.can_pay(owner, &bc.price) {
            return Err(PlaceError::NoResources);
        }
        Ok(())
    }

    /// Место под здание без учёта цены: карта, рельеф, чужие футпринты, запас
    /// вокруг, тела юнитов и соседство ресурсов (`_misc_CanPlaceBuilding`,
    /// misc.script:4946-5057).
    ///
    /// `pos` зажимать в карту НЕ обязан: за краем `check_place` вернёт
    /// `OutOfMap`, и это правильный ответ — оригинал в такой точке отказывает
    /// (misc.script:4964), а не двигает здание. Зажимает только редакторская
    /// `Command::PlaceBuilding` — её семантику мы не меняли.
    ///
    /// **Порядок двух последних проверок обратный оригинальному, и это не
    /// ошибка.** У нас тела юнитов (`unit_in_way`) идут перед ресурсами
    /// (`resource_in_way`), у оригинала наоборот: ресурсы — проход
    /// `tries = 1` (misc.script:5002-5037), юниты — `tries = 2`
    /// (misc.script:5039-5057). Ненаблюдаемо: оригинал возвращает `Boolean`,
    /// то есть при отказе вообще не сообщает, ЧТО помешало, а у нас разные
    /// варианты [`PlaceError`] никто не разбирает — ни ядро, ни клиент
    /// (различают их только тесты). Строка написана, чтобы следующий читатель
    /// не «починил» порядок в обратную сторону, приняв его за ошибку. Если же
    /// однажды `PlaceError` начнут показывать игроку («мешает лес» против
    /// «мешает юнит»), порядок придётся привести к оригинальному — тогда он
    /// станет наблюдаемым.
    ///
    /// # Стена
    ///
    /// Если класс — стена, перед общим циклом исполняется блок
    /// misc.script:4672-4943 ([`crate::wall::wall_block`]), а сам общий цикл
    /// идёт с послаблением `bwall` (занятая клетка не отклоняет место,
    /// misc.script:4974-4980). `owner` нужен только ему — запрету у ВРАЖЕСКОЙ
    /// стены (misc.script:4724-4733); для прочих зданий значение безразлично.
    ///
    /// `pending`/`sprites` — клетки СТРОЯЩЕГОСЯ кластера: в оригинале на них к
    /// этому моменту стоят призраки игрока `misc`
    /// (`_misc_PrepareWallClusterForLan`, miscext2.script:904-928), и
    /// `_misc_IsPlayerWallExists` их видит (misc.script:4406-4419) — иначе
    /// второй сегмент ломаной не прошёл бы проверку примыкания. Для одиночной
    /// постановки списки пустые.
    pub(crate) fn check_site_wall(
        &self,
        owner: u8,
        class: u16,
        pos: V2,
        pending: &[(i32, i32)],
        sprites: &[i8],
    ) -> Result<(), PlaceError> {
        let Some(bc) = self.building_classes.get(class as usize) else {
            return Err(PlaceError::BadClass);
        };
        let anchor = building::half_cell_of(pos);
        // ВЕРФЬ: точка воды обязана найтись, иначе места нет вовсе
        // (`bport` → `_misc_GetPortResourcePoint`, misc.script:4665-4670).
        // Проверка идёт ДО общего цикла и до блока стен — в том же порядке,
        // что у оригинала; `Result := False` там уже не переигрывается
        // (дальше всё под `if (Result)`, misc.script:4719).
        //
        // Точка считается от ПРЕДПОЛАГАЕМОГО центра здания: у оригинала
        // `buildHnd` — призрак под курсором, уже стоящий в кандидате
        // (misc.script:4668). Берём центр СНАПНУТОЙ полуклетки — ровно то,
        // что вернёт [`crate::building::Building::pos`] у поставленного
        // здания, иначе проверка и найм считали бы точку от разных центров.
        if bc.usage == crate::building::USAGE_PORT
            && crate::naval::port_resource_point(
                &self.map,
                crate::map::half_cell_center(anchor.0, anchor.1),
            )
            .is_none()
        {
            return Err(PlaceError::NoWater);
        }
        // Блок стен исполняется ДО общего цикла (misc.script:4672).
        if bc.is_wall()
            && !crate::wall::wall_block(self, owner, &bc.footprint, anchor, pending, sprites)
        {
            return Err(PlaceError::Blocked);
        }
        building::check_place_bwall(&self.map, &bc.footprint, anchor, bc.clearance, bc.is_wall())?;
        if self.unit_in_way(&bc.footprint, anchor) {
            return Err(PlaceError::Blocked);
        }
        if construction::resource_in_way(self, &bc.footprint, anchor, bc.usage) {
            return Err(PlaceError::ResourceInWay);
        }
        Ok(())
    }

    /// Поставить здание (без списания цены — как прямой [`World::spawn`]).
    /// `pos` снапится к полутайловой сетке ровно как в оригинале
    /// (`floor(2*p)`, gui/menu.inc/onmousedown.inc:244-247).
    pub fn place_building(
        &mut self,
        owner: u8,
        class: u16,
        pos: V2,
    ) -> Result<BuildingId, PlaceError> {
        self.insert_building(owner, class, pos, true, true)
    }

    /// Поставить здание БЕЗ проверки места — так работает генератор карты:
    /// `CreateUnit` стартового набора создаёт объект и `_misc_CanPlaceBuilding`
    /// не спрашивает вовсе (dogenerate.inc:92-103). Маски наборов ставят
    /// здания теснее, чем допускает наш ЗАПАС ВОКРУГ (`clearance`), и отказ
    /// съедал бы часть набора: обычная постановка теряет вторую казарму
    /// набора 10 «Казармы 17 века» (`ausbar`/`turbar`) и кузницу украинского
    /// набора 11 «Деревня» (`ukrbla`). Сами футпринты при этом не
    /// пересекаются ни в одном наборе — мешает только зазор.
    ///
    /// Безопасно: занятость полуклеток — СЧЁТЧИК (`Map::add_occupancy`),
    /// поэтому пересечение футпринтов корректно снимается при сносе каждого из
    /// зданий. Единственный вход — стартовая расстановка ([`crate::start`]).
    pub fn place_building_forced(&mut self, owner: u8, class: u16, pos: V2) -> Option<BuildingId> {
        self.insert_building(owner, class, pos, true, false).ok()
    }

    /// Заложить ФУНДАМЕНТ: `bbuilt = False`, `buildprogress = 0`, `hp = 10`
    /// (player.script:1496-1499). Цену не списывает — это делает
    /// `Command::Construct` (см. `construction::construct`).
    pub fn place_foundation(
        &mut self,
        owner: u8,
        class: u16,
        pos: V2,
    ) -> Result<BuildingId, PlaceError> {
        self.insert_building(owner, class, pos, false, true)
    }

    pub(super) fn insert_building(
        &mut self,
        owner: u8,
        class: u16,
        pos: V2,
        built: bool,
        checked: bool,
    ) -> Result<BuildingId, PlaceError> {
        self.insert_building_var(owner, class, pos, built, checked, 0)
    }

    /// То же с явной вариацией стены/ворот ([`Building::variation`]): она
    /// обязана быть проставлена ДО [`World::set_gate_occupancy`], иначе проём
    /// свежих ворот не попал бы в карту.
    pub(crate) fn insert_building_var(
        &mut self,
        owner: u8,
        class: u16,
        pos: V2,
        built: bool,
        checked: bool,
        variation: u8,
    ) -> Result<BuildingId, PlaceError> {
        let Some(bc) = self.building_classes.get(class as usize) else {
            return Err(PlaceError::BadClass);
        };
        let (maxhp, exit) = (bc.maxhp, bc.exit_point);
        let cid = bc.initial_cid(self.player(owner).nation);
        let anchor = building::half_cell_of(pos);
        if checked {
            self.check_site_wall(owner, class, pos, &[], &[])?;
        }
        // Порядок бросков — как у юнита (`_unit_InitObj` зовётся и из
        // `bld/initial.inc:190`, спека `object-state-cadence.md` §11): сперва
        // фаза такта `floor(RandomExt*32)` (unit.script:2707), потом
        // `TObj.uniqrnd := RandomExt` (:2726).
        let progress_tick = crate::cadence::birth_phase(self);
        let uniqrnd = crate::projectile::random_unit(self);

        let b = Building {
            generation: 0,
            alive: true,
            owner,
            cid,
            class,
            anchor,
            hp: if built {
                maxhp
            } else {
                construction::FOUNDATION_HP
            },
            built,
            build_progress: if built { Fx::ONE } else { Fx::ZERO },
            orders: Vec::new(),
            // Rally при постройке = точка выхода (initial.inc:207-232).
            rally: self
                .map
                .clamp(building::half_cell_center(anchor.0, anchor.1) + exit),
            // `arg_obj.rallytmpx := arg_obj.rallyx` (initial.inc:230-231):
            // временная точка рождается равной постоянной.
            rally_tmp: self
                .map
                .clamp(building::half_cell_center(anchor.0, anchor.1) + exit),
            progress_tick,
            sm_acc: 0,
            sm_ticks: 0,
            // `obj.brally := false` (unit.script:2697): точку ставит игрок.
            rally_set: false,
            inside: Vec::new(),
            add_peasant_absorber: 0,
            add_transport: 0,
            attack_rate: crate::fx::Fx::ONE,
            upg_level: 0,
            exit_amount: 0,
            exit_delay: 0,
            upgrade: None,
            cooldown: 0,
            chase: None,
            attack_point: None,
            // `obj.bsearchenemy := True` (unit.script:2693) — башня ищет цель
            // с рождения (N-K112).
            search_enemy: true,
            // Ворота рождаются ЗАКРЫТЫМИ: `initial.inc:287` зовёт
            // `_misc_OpenCloseGates(myHnd, False, true)`.
            gate_open: false,
            variation,
            uniqrnd,
            capture_timer: crate::capture::building_period_ticks(uniqrnd),
            // `obj.kill := 0` (unit.script:2686): у зданий тот же `TObj`, и
            // башня копит фраги наравне с юнитом.
            kills: 0,
        };
        let id = match self.free_buildings.pop() {
            Some(i) => {
                let slot = &mut self.buildings[i as usize];
                let generation = slot.generation + 1;
                *slot = Building { generation, ..b };
                BuildingId {
                    index: i,
                    generation,
                }
            }
            None => {
                self.buildings.push(b);
                BuildingId {
                    index: (self.buildings.len() - 1) as u32,
                    generation: 0,
                }
            }
        };
        self.set_building_occupancy(id, 1);
        // Закрытые ворота дополнительно перекрывают свой проём — с ПЕРВОГО
        // кадра, недострой в том числе: `initial.inc:285-287` зовёт
        // `_misc_OpenCloseGates(myHnd, False, true)` безусловно при рождении
        // любого объекта с `bgate`. Ветка «открыть» из ontagstates.inc:224-225
        // вложена в `essential_none` (:196) — у недостроя `essential = birth`
        // (unit.script:6605), она недостижима; это реакция КНОПКИ у готовых
        // ворот (см. walls-build.md §12.4).
        self.set_gate_occupancy(id, 1);
        // Здание попадает в `produced` и в очки ТОЛЬКО достроенным: у
        // оригинала при рождении зовётся
        // `_unit_AddObjToPlayerCounters(myHnd, False, …)`
        // (units/building.inc/initial.inc:194), и внешний гейт :3798 его
        // отбрасывает; засчитывается оно позже, тегом «построено»
        // (units/building.inc/ontagstates.inc:138) — у нас это
        // [`crate::construction`].
        if built {
            crate::stats::building_added(self, owner, class, false);
            self.register_building(id);
        }
        Ok(id)
    }

    /// Пометить/снять занятость ПОЛУКЛЕТОК ПРОЁМА ворот
    /// (`_misc_OpenCloseGates`, miscext2.script:1754-1765). Вызывается при
    /// рождении/сносе ворот и при переключении створок.
    ///
    /// Состояние створок ЗДЕСЬ НЕ ПРОВЕРЯЕТСЯ — им управляет вызывающий:
    /// иначе переключение «закрыть» не смогло бы занять клетки (флаг ещё
    /// старый), а «открыть» — освободить (флаг уже новый).
    pub(crate) fn set_gate_occupancy(&mut self, id: BuildingId, delta: i8) {
        let Some(b) = self.buildings.get(id.index as usize) else {
            return;
        };
        let bc = &self.building_classes[b.class as usize];
        if !bc.bgate {
            return;
        }
        // Вариация ЭКЗЕМПЛЯРА старше классовой: справочник зданий приходит
        // одним sid `<com>sga` без вариаций (`gate_variation = 0`), а ворота,
        // выросшие из сегмента, знают её из спрайта клетки кластера.
        let variation = b.wall_variation(bc);
        let (ax, az) = b.anchor;
        let cells: Vec<(i32, i32)> = building::gate_passage(variation)
            .into_iter()
            .map(|(dx, dz)| (ax + dx, az + dz))
            .collect();
        let old_tags: Vec<u8> = cells
            .iter()
            .map(|&(hx, hz)| self.map.tag(hx, hz, crate::map::Layer::Units))
            .collect();
        for &(hx, hz) in &cells {
            self.map.add_occupancy_tagged(hx, hz, delta, true);
        }
        // Проход ворот пишется тегом СТЕНЫ — топология (а с ней зоны) меняется.
        self.invalidate_passability_cells(&cells, &old_tags, true);
    }

    /// Пометить/снять занятость ПОЛУКЛЕТОК футпринтом здания — ровно тех, что
    /// перечисляет маска `.prop` (`coWrite = True`, ref/refbuilding.prop:60-63).
    /// До пакета Ф1 занятость огрублялась до тайла; теперь хранение честное,
    /// и два здания могут стоять с зазором в одну полуклетку.
    pub(super) fn set_building_occupancy(&mut self, id: BuildingId, delta: i8) {
        let Some(b) = self.buildings.get(id.index as usize) else {
            return;
        };
        let (anchor, class) = (b.anchor, b.class);
        let variation = b.wall_variation(&self.building_classes[class as usize]);
        self.set_footprint_occupancy(class, variation, anchor, delta);
    }

    /// То же по ЯКОРЮ И КЛАССУ, без живого слота здания: так снимает занятость
    /// руина, пережившая покойника ([`crate::ruins`]).
    fn set_footprint_occupancy(
        &mut self,
        class: u16,
        variation: u8,
        anchor: (i32, i32),
        delta: i8,
    ) {
        // Стена пишет свой тег (95), здание — свой (80): см. `Map::tag`.
        let wall = self.building_classes[class as usize].is_wall();
        let cells: Vec<(i32, i32)> = self.building_classes[class as usize]
            .footprint_for_variation(variation)
            .cells_at(anchor)
            .collect();
        // Теги ДО правки: по ним точечное обесценивание понимает, что именно
        // сменилось, и держит уцелевшее (`perf-plan.md` §10.18).
        let old_tags: Vec<u8> = cells
            .iter()
            .map(|&(hx, hz)| self.map.tag(hx, hz, crate::map::Layer::Units))
            .collect();
        for &(hx, hz) in &cells {
            self.map.add_occupancy_tagged(hx, hz, delta, wall);
        }
        // Топологию (регионы и зоны) режет только стена: порог 90 тег 80
        // пропускает.
        self.invalidate_passability_cells(&cells, &old_tags, wall);
    }

    /// Руины на карте (`DeathStage1`/`DeathStage2` оригинала): их клетки
    /// непроходимы и застроить их нельзя. Клиенту — рисовать обломки.
    pub fn ruins(&self) -> &[crate::ruins::Ruin] {
        &self.ruins
    }

    pub(crate) fn push_ruin(&mut self, ruin: crate::ruins::Ruin) {
        self.ruins.push(ruin);
    }

    /// `DeathStage2`: руина исчезла — клетки маски свободны.
    pub(crate) fn free_ruin_footprint(&mut self, class: u16, anchor: (i32, i32)) {
        self.set_footprint_occupancy(class, 0, anchor, -1);
    }

    /// Урон зданию; hp <= 0 — снос (клетки остаются под руиной, см.
    /// [`World::demolish_building`] и [`crate::ruins`]).
    pub fn damage_building(&mut self, id: BuildingId, damage: i32) {
        let Some(b) = self.buildings.get_mut(id.index as usize) else {
            return;
        };
        if !b.alive || b.generation != id.generation {
            return;
        }
        b.hp -= damage.max(0);
        if b.hp <= 0 {
            self.demolish_building(id);
        }
        // Здание сносится тут же, но пометка кандидата (кирпич N-P9) ставится
        // всё равно: инвариант «список — надмножество павших» не должен
        // зависеть от того, кто именно снёс объект.
        crate::combat::mark_hurt_building(self, id.index as usize);
    }

    /// Снести здание: вернуть очередь найма владельцу (`ondeath.inc:8-24`),
    /// отменить апгрейд (miscext.script:1129-1130), убить всех, кто внутри
    /// (`_unit_DoUnitsGoOutside(bDead = True)`, miscext2.script:4232-4243 →
    /// unit.script:4559-4564), освободить клетки и слот.
    pub fn demolish_building(&mut self, id: BuildingId) {
        if self.building(id).is_none() {
            return;
        }
        let bi = id.index as usize;
        production::refund_queue(self, bi);
        crate::upgrade::cancel_at(self, bi);
        // Все сидящие внутри погибают вместе с шахтой.
        let inside = std::mem::take(&mut self.buildings[bi].inside);
        for u in inside {
            if let Some(unit) = self.unit_mut(u) {
                unit.inside = None;
            }
            self.kill(u);
        }
        // При смерти ворота ОТКРЫВАЮТСЯ (`ontagstates.inc:89-90`,
        // `writedeath.inc:34-35`) — проём освобождается вместе с футпринтом
        // (если он вообще был занят, то есть створки были закрыты). Недострой
        // ворот тоже держит проём закрытым (`initial.inc:287`), поэтому гейта
        // по `built` здесь нет.
        if !self.buildings[bi].gate_open {
            self.set_gate_occupancy(id, -1);
        }
        // Клетки футпринта освобождает не смерть, а `DeathStage2`
        // (units/building.inc/deathstage2.inc:15) — через 60 с, у шахты через
        // 120 с, у недостроя через 30 с. Стена и ворота теряют коллизию
        // НЕМЕДЛЕННО (`_misc_PrepareDestroyGameObject` из ontagstates.inc:318,
        // `SetGameObjectMyCollisionDetection(False)` :320), поэтому руины у
        // них нет: дыра в стене проходима сразу. Разбор — [`crate::ruins`].
        let (owner, class, anchor, built) = {
            let b = &self.buildings[bi];
            (b.owner, b.class, b.anchor, b.built)
        };
        if self.building_classes[class as usize].is_wall() {
            self.set_building_occupancy(id, -1);
        } else {
            crate::ruins::spawn(self, owner, class, anchor, built);
        }
        // `TWallSystem.RemoveHandle` (unit.script:3953-3954): клетка кластера
        // теряет хендл, но остаётся — дыра в стене не схлопывается.
        crate::wall::remove_handle(self, id);
        self.buildings[bi].alive = false;
        self.free_buildings.push(id.index);
        // Снесённый НЕДОСТРОЙ в статистику не попадает: гейт
        // `(not bbuilding) or bbuilt` (unit.script:3884), спека §10.15.
        if built {
            crate::stats::building_removed(self, owner, class, false);
            self.unregister_building(id);
        }
    }
}
