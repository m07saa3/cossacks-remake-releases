//! Юниты и казна: начисление и списание ресурсов, рождение (`spawn`),
//! доступ по идентификатору, разбор `Target`, смерть и счётчики живых.

use super::types::default_facing;
use super::*;

/// Фаза первого захода «поискать лучшее место» —
/// `arg_obj.lasttimebestposition := random*gc_unit_TimeFindBestPosition`
/// (`units/unit.inc/initial.inc:324`), в тиках.
///
/// Сухопутная ветка поиска покоя использует уже разыгранный uniqrnd для
/// начальной фазы (адаптация M4-post-melee без нового броска при рождении).
/// Для водного класса оставляем самостоятельный исторический бросок.
fn best_position_phase(w: &mut World, class: u16, uniqrnd: Fx) -> u16 {
    // `random` ∈ [0,1) × 3.075 с → тики, вверх (тот же счёт, что у полного
    // периода — [`crate::naval::find_best_position_ticks`]).
    let r = if w.classes[class as usize].is_water() {
        crate::projectile::random_unit(w)
    } else {
        uniqrnd
    };
    crate::naval::find_best_position_phase_ticks(r)
}

/// Фаза ПЕРВОГО самопоиска врага при рождении — `arg_obj.lastsearchenemy :=
/// random` (`units/unit.inc/initial.inc:325`, кирпич N-K126).
///
/// Бросок всем классам (владелец 04.09, вариант A) задаёт абсолютный
/// момент в [0, 1) с. Округляем вверх до первого тика с gametime ≥ r.
/// Проверка остатка > 0.45 с зависит от текущего приказа и выполняется
/// после применения команд в combat::acquire (nothing.inc:170–174).
fn search_birth_phase(w: &mut World) -> u16 {
    let r = crate::projectile::random_unit(w);
    let due = (r * i64::from(crate::TICK_RATE)).ceil().to_num::<u64>();
    due.saturating_sub(w.tick) as u16
}

/// Вклад ОДНОГО юнита класса в `counter.resconsume` игрока, со знаком `sign`
/// (+1 — появился, −1 — выбыл): `consume[i]` класса плюс
/// `gc_obj_foodperunit = 30` за не-`bnohungry` (unit.script:3810, :3821 и
/// зеркальные :3896, :3907). Класса нет в таблице — вклада нет: ровно так же
/// его пропускает честный проход [`crate::upkeep::consume_all`].
fn add_unit_consume(
    row: &mut [i64; NUM_RESOURCES],
    classes: &[crate::class::UnitClass],
    class: u16,
    sign: i64,
) {
    let Some(c) = classes.get(class as usize) else {
        return;
    };
    for (cell, add) in row.iter_mut().zip(c.consume.iter()) {
        *cell += sign * *add;
    }
    if !c.nohungry {
        row[crate::economy::RES_FOOD as usize] += sign * crate::upkeep::FOOD_PER_UNIT;
    }
}

/// `food := food+300` в `_unit_CanApplyCountCostByID` (unit.script:5706-5707).
pub const AI_COST_MARGIN_FOOD: i64 = 300;
/// `gold := gold+25` там же (unit.script:5708-5709).
pub const AI_COST_MARGIN_GOLD: i64 = 25;

impl World {
    /// Начислить ресурс игроку (сдача ноши крестьянином, доход шахт) или
    /// списать (отрицательный `amount`: содержание, рынок, дар союзнику).
    /// owner вне диапазона и неизвестный вид ресурса игнорируются.
    ///
    /// Это `_res_AddResToPlayerByIndex` (`res.script:39-58`), и вся его суть —
    /// в двух строках: приход ложится ТОЛЬКО в накопитель `setres`
    /// (`res.script:43`), а расход, кроме накопителя, тут же снимается и с
    /// тратимой казны `res` (`res.script:44-45`, ветка `if amount<0`).
    /// Тратимую казну догоняет [`crate::treasury::write_res`]; `amount = 0`
    /// в оригинале не делает вообще ничего (`res.script:41`).
    pub fn add_resource(&mut self, owner: u8, kind: u8, amount: i64) {
        if amount == 0 {
            return;
        }
        if let Some(bank) = self.setres.get_mut(owner as usize) {
            if let Some(slot) = bank.get_mut(kind as usize) {
                *slot = slot.saturating_add(amount);
            }
        }
        if amount < 0 {
            if let Some(bank) = self.resources.get_mut(owner as usize) {
                if let Some(slot) = bank.get_mut(kind as usize) {
                    *slot = slot.saturating_add(amount);
                }
            }
        }
    }

    /// Хватает ли owner ресурсов на цену (без списания) — для механик вне
    /// `world.rs` (стройка считает цену с подорожанием сама).
    pub(crate) fn can_pay_price(&self, owner: u8, price: &[i64; NUM_RESOURCES]) -> bool {
        self.can_pay(owner, price)
    }

    /// `_unit_CanApplyCountCostByID` (unit.script:5694-5717) — тот же вопрос
    /// «хватает ли», но с **надбавкой бота**: у игрока с `bai` к цене ПАРТИИ
    /// прибавляется +300 еды и +25 золота (unit.script:5704-5710), и только к
    /// тем ресурсам, что в цене есть (`if food>0`, `if gold>0`). То есть бот
    /// закладывает здание не когда денег ровно хватает, а когда есть запас:
    /// ратуше (еда 0, золото 0) это ничего не меняет, а стойла (600 золота) он
    /// начинает на 25 золота позже игрока.
    ///
    /// Надбавка ПЛОСКАЯ: в оригинале она прибавляется уже после `food*count`,
    /// поэтому вызывающий передаёт цену всей ПАРТИИ, а не одной штуки.
    ///
    /// Само сравнение — `not res[X] >= need` по всем шести ресурсам
    /// (unit.script:5711-5716): унарный `not` стоит перед ЧИСЛОМ `res[X]` и
    /// потому тождествен (спека `ai-skirmish.md` §3.6), так что это обычное
    /// «хватает всего».
    pub(crate) fn can_apply_cost(&self, owner: u8, price: &[i64; NUM_RESOURCES]) -> bool {
        self.can_pay(owner, &self.with_ai_margin(owner, price))
    }

    /// Цена с надбавкой бота — см. [`World::can_apply_cost`]. У не-бота
    /// возвращает цену без изменений.
    pub(crate) fn with_ai_margin(
        &self,
        owner: u8,
        price: &[i64; NUM_RESOURCES],
    ) -> [i64; NUM_RESOURCES] {
        let mut out = *price;
        if !self.player(owner).is_bot() {
            return out;
        }
        let food = crate::economy::RES_FOOD as usize;
        let gold = crate::economy::RES_GOLD as usize;
        if out[food] > 0 {
            out[food] += AI_COST_MARGIN_FOOD;
        }
        if out[gold] > 0 {
            out[gold] += AI_COST_MARGIN_GOLD;
        }
        out
    }

    /// Списать произвольную цену; false и никаких изменений — не хватает.
    pub(crate) fn try_pay_price(&mut self, owner: u8, price: [i64; NUM_RESOURCES]) -> bool {
        self.try_pay(owner, price)
    }

    /// Догон тратимой казны накопителем — тело состояния `WriteRes` вне
    /// сетевого гейта: `for i, j: gPlayer[i].res[j] := gPlayer[i].setres[j]`
    /// (`writeres.inc:87-91`). Период вызова и разбор — [`crate::treasury`].
    pub(crate) fn write_res(&mut self) {
        self.resources = self.setres;
    }

    /// Хватает ли owner ресурсов на цену (без списания).
    pub(super) fn can_pay(&self, owner: u8, price: &[i64; NUM_RESOURCES]) -> bool {
        self.resources
            .get(owner as usize)
            .is_some_and(|bank| bank.iter().zip(price).all(|(have, need)| have >= need))
    }

    /// Списать цену класса с owner; false (и никаких изменений) — не хватает
    /// хотя бы одного ресурса либо owner вне диапазона.
    ///
    /// Списание — тот же `_res_AddResToPlayerByIndex` с отрицательной суммой
    /// (`res.script:43-45`), поэтому уходит и из накопителя `setres`, и из
    /// тратимой казны `res`; хватает ли — спрашивается у `res`
    /// (`misc.script:766-792`).
    pub(super) fn try_pay(&mut self, owner: u8, price: [i64; NUM_RESOURCES]) -> bool {
        let price = &price;
        if !self.can_pay(owner, price) {
            return false;
        }
        let Some(bank) = self.resources.get_mut(owner as usize) else {
            return false;
        };
        for (have, need) in bank.iter_mut().zip(price) {
            *have -= need;
        }
        let Some(acc) = self.setres.get_mut(owner as usize) else {
            return false;
        };
        for (have, need) in acc.iter_mut().zip(price) {
            *have -= need;
        }
        true
    }

    pub fn spawn(&mut self, owner: u8, class: u16, pos: V2) -> UnitId {
        self.spawn_with_cid(owner, self.player(owner).nation, class, pos)
    }

    pub(crate) fn spawn_with_cid(&mut self, owner: u8, cid: u8, class: u16, pos: V2) -> UnitId {
        assert!(
            (class as usize) < self.classes.len(),
            "класс {class} вне диапазона"
        );
        // ПОРЯДОК БРОСКОВ ГПСЧ на спавне повторяет `_unit_InitObj`
        // (спека `object-state-cadence.md` §11): сперва фаза такта
        // `obj.progresstick := floor(RandomExt*32)` (unit.script:2707), и
        // только потом `TObj.uniqrnd := RandomExt` (:2726). Поток ГПСЧ у нас
        // один, поэтому порядок — часть состояния, а не украшение.
        let progress_tick = crate::cadence::birth_phase(self);
        let uniqrnd = crate::projectile::random_unit(self);
        // Хвост `Initial` (`units/unit.inc/initial.inc:320-325`): шесть бросков
        // фаз таймеров подряд. Нам из них нужны два последних — `:324`
        // (`lasttimebestposition`, отдельный бросок только водному классу — решение владельца
        // 04.09) и `:325` (`lastsearchenemy := random`, ВСЕМ — кирпич N-K126,
        // вариант A владельца 04.09). Порядок бросков закреплён: сперва `:324`,
        // потом `:325`.
        let best_pos_timer = best_position_phase(self, class, uniqrnd);
        let search_timer = search_birth_phase(self);
        let unit = Unit {
            generation: 0,
            alive: true,
            owner,
            cid,
            class,
            pos: self.map.clamp(pos),
            hp: self.classes[class as usize].maxhp,
            cooldown: 0,
            clip_ticks: 0,
            clip_after_strike: false,
            strike_seq: 0,
            order: Order::Idle,
            queue: Vec::new(),
            static_orders: 0,
            art_target: None,
            chase: None,
            uniqrnd,
            walking: false,
            track_end: None,
            // `standtime` новорождённого — ноль: он ещё не отстоялся, и первый
            // же обстрел точки получит урезанную дальность (unit.script:7563).
            stand_ticks: 0,
            fish_catch: 0,
            squad: None,
            // «Свободная позиция + атаковать» — дефолт рождения
            // (unit.script:2692-2693).
            stand_ground: false,
            search_enemy: true,
            // `gc_statetag_weapon_none` в момент рождения
            // (units/unit.inc/initial.inc:186).
            weapon_ready: false,
            // Слот 0 до первого выбора: у одноствольных он и есть
            // единственный, у многоствольных перевыберется в `acquire`.
            weapon_slot: 0,
            // Предыдущего тика у новорождённого нет, а тег рождения —
            // `weapon_none` (initial.inc:186): в первый бой он войдёт из
            // безоружного состояния, то есть через замах (кирпич N-K31).
            prev_weapon_tag: None,
            // `restype := none`, `resamount := 0` при рождении
            // (unit.script:2687-2688).
            carry: crate::economy::Carry::NONE,
            inside: None,
            facing: default_facing(),
            // Первая проверка захвата — через полный период с личной фазой,
            // как у оригинала: `lasttimecheckcapture := gametime + uniqrnd +
            // period` уже при рождении (nothing.inc:513-515).
            capture_timer: crate::capture::period_ticks(&self.classes[class as usize], uniqrnd),
            // Накопитель такта при рождении — ноль (спека
            // `object-state-cadence.md` §7.4, §15.7), а разброс объектов по
            // тактам даёт `progress_tick`, как в оригинале.
            sm_acc: 0,
            sm_ticks: 0,
            progress_tick,
            // Рождение — обычная стойка; guard/runaway ставит только игрок.
            stance: Stance::Normal,
            // Часы самопоиска: `lastsearchenemy := random`
            // (`units/unit.inc/initial.inc:325`) — см. [`search_birth_phase`]
            // и док поля [`Unit::search_timer`].
            search_timer,
            // `obj.kill := 0` в `_unit_InitObj` (unit.script:2686).
            kills: 0,
            // Рождается вне состояния атаки: первый удар будет через замах.
            attack_state: None,
            stand_time: 0,
            // Фаза первого поиска места — `random*gc_unit_TimeFindBestPosition`
            // (`units/unit.inc/initial.inc:324`), док [`Unit::best_pos_timer`].
            best_pos_timer,
            // Десант (N-K81b): список пуст, аппарель поднята, таймеров нет
            // (`_unit_InitObj`: `insidereserved := 0`, unit.script:2695;
            // `exitDelay` и `brally` — нули свежей записи).
            passengers: Vec::new(),
            aboard: None,
            rally: None,
            exit_delay: 0,
            trap_timer: 0,
            upg_level: 0,
            add_transport: 0,
        };
        let id = match self.free.pop() {
            Some(i) => {
                let slot = &mut self.units[i as usize];
                let generation = slot.generation + 1;
                *slot = Unit { generation, ..unit };
                UnitId {
                    index: i,
                    generation,
                }
            }
            None => {
                self.units.push(unit);
                UnitId {
                    index: (self.units.len() - 1) as u32,
                    generation: 0,
                }
            }
        };
        // `_unit_AddObjToPlayerCounters(myHnd, True, False, False)` в
        // инициализации юнита (units/unit.inc/initial.inc:260): `produced` и
        // очки. Рождение — единственный путь появления юнита у нас, поэтому
        // хук стоит здесь, а не в каждой механике найма.
        crate::stats::unit_added(self, owner, cid, class, false);
        id
    }

    pub fn unit(&self, id: UnitId) -> Option<&Unit> {
        self.units
            .get(id.index as usize)
            .filter(|u| u.alive && u.generation == id.generation)
    }

    pub(crate) fn unit_mut(&mut self, id: UnitId) -> Option<&mut Unit> {
        self.units
            .get_mut(id.index as usize)
            .filter(|u| u.alive && u.generation == id.generation)
    }

    pub fn class_of(&self, u: &Unit) -> &UnitClass {
        &self.classes[u.class as usize]
    }

    // ---- Общая цель (юнит или здание) ---------------------------------

    /// Цель существует и жива (проверка поколения слота).
    pub fn target_alive(&self, t: Target) -> bool {
        match t {
            Target::Unit(id) => self.unit(id).is_some(),
            Target::Building(id) => self.building(id).is_some(),
        }
    }

    /// Цель ещё «playable» — критерий, по которому диспетчер оригинала решает,
    /// исполнять ли приказ `attackobj` дальше (`GetGameObjectPlayableObject
    /// ByHandle`, miscext.script:307). В скриптах функция не определена
    /// (движок); допущение спеки (`docs/spec/orders.md` §10 п. 6) — «объект
    /// существует, не мёртв и не спрятан внутри чего-то», то есть ровно
    /// [`Unit::is_playable`].
    pub fn target_playable(&self, t: Target) -> bool {
        match t {
            Target::Unit(id) => self.unit(id).is_some_and(|u| u.is_playable()),
            Target::Building(id) => self.building(id).is_some(),
        }
    }

    /// Позиция цели; `None` — цель мертва.
    pub fn target_pos(&self, t: Target) -> Option<V2> {
        match t {
            Target::Unit(id) => self.unit(id).map(|u| u.pos),
            Target::Building(id) => self.building(id).map(|b| b.pos()),
        }
    }

    /// Владелец цели; `None` — цель мертва.
    pub fn target_owner(&self, t: Target) -> Option<u8> {
        match t {
            Target::Unit(id) => self.unit(id).map(|u| u.owner),
            Target::Building(id) => self.building(id).map(|b| b.owner),
        }
    }

    /// `objprop.material` цели — по нему работает `_unit_CanKill`.
    /// Мёртвая цель — `gc_obj_material_none`.
    pub fn target_material(&self, t: Target) -> u8 {
        match t {
            Target::Unit(id) => self.unit(id).map_or(crate::class::MATERIAL_NONE, |u| {
                self.classes[u.class as usize].material
            }),
            Target::Building(id) => self.building(id).map_or(crate::class::MATERIAL_NONE, |b| {
                self.building_classes[b.class as usize].material
            }),
        }
    }

    /// HP цели (для тестов и HUD); мёртвая — 0.
    pub fn target_hp(&self, t: Target) -> i32 {
        match t {
            Target::Unit(id) => self.unit(id).map_or(0, |u| u.hp),
            Target::Building(id) => self.building(id).map_or(0, |b| b.hp),
        }
    }

    /// Поставить hp цели НАПРЯМУЮ — для тестов и сценариев, которым нужно
    /// подвести объект к смерти без арифметики урона.
    ///
    /// Только через этот вход: фаза смертей (`combat::apply_deaths`) ищет
    /// павших по списку помеченных, а не полным проходом по всем юнитам
    /// (кирпич N-P9), поэтому запись мимо пометки означала бы объект, который
    /// живёт с нулевым hp до ближайшего полного пересчёта.
    pub fn set_hp(&mut self, t: Target, hp: i32) {
        match t {
            Target::Unit(id) => {
                let Some(u) = self.unit_mut(id) else { return };
                u.hp = hp;
            }
            Target::Building(id) => {
                let Some(b) = self.building_mut(id) else {
                    return;
                };
                b.hp = hp;
            }
        }
        crate::combat::mark_hurt(self, t);
    }

    /// `TObj.kill` цели — личный счётчик фрагов юнита ИЛИ здания
    /// ([`Unit::kills`], [`crate::building::Building::kills`]); убранного — 0.
    ///
    /// Готовое слагаемое для суммы панели выделения (`sumkills`,
    /// showunitcontrol.inc:199, :346, :386): оригинал тоже читает поле через
    /// `_unit_GetTObj(hnd)`, не различая юнит и здание. Ширина результата —
    /// `u32`, чтобы сумма по выделению не переполнялась у клиента.
    pub fn target_kills(&self, t: Target) -> u32 {
        match t {
            Target::Unit(id) => self.unit(id).map_or(0, |u| u32::from(u.kills)),
            Target::Building(id) => self.building(id).map_or(0, |b| u32::from(b.kills)),
        }
    }

    pub fn kill(&mut self, id: UnitId) {
        if let Some(u) = self.unit_mut(id) {
            // Смерть юнита очищает приказы без отмены и возврата цены
            // (unit.inc/ondeath.inc:30-32, miscext2.script:4205-4249).
            if u.upgrade().is_some() {
                crate::orders::clear_orders(u);
            }
            u.alive = false;
            let (owner, cid, class) = (u.owner, u.cid, u.class);
            // Гружёный паром тонет ВМЕСТЕ с десантом (решение владельца
            // 2026-09-04 по кадру, `docs/port/bricks/N-R19.md`: население
            // падает): вложенные объекты уничтожаются в том же тике, каждый
            // проходит те же счётчики потерь. В скриптах смерти этого нет —
            // список `inside` уничтожает движок вместе с носителем.
            let passengers = std::mem::take(&mut u.passengers);
            self.free.push(id.index);
            // `_unit_RemoveObjFromPlayerCounters` (unit.script:3869): `killed`
            // и очки со знаком минус. Смерть — единственный путь исчезновения
            // юнита (захват владельца НЕ меняет слот, см. [`crate::capture`]).
            crate::stats::unit_removed(self, owner, cid, class, false);
            for p in passengers {
                if let Some(pu) = self.unit_mut(p) {
                    pu.aboard = None;
                }
                self.kill(p);
            }
        }
    }

    pub fn alive_count(&self) -> usize {
        if self.scratch.counts.valid {
            return self.scratch.counts.total as usize;
        }
        self.units.iter().filter(|u| u.alive).count()
    }

    pub fn alive_by_owner(&self, owner: u8) -> usize {
        if self.scratch.counts.valid {
            return self
                .scratch
                .counts
                .alive
                .get(owner as usize)
                .copied()
                .unwrap_or(0) as usize;
        }
        self.units
            .iter()
            .filter(|u| u.alive && u.owner == owner)
            .count()
    }

    /// Живые юниты КЛАССА у игрока — тело [`crate::access::alive_units`]
    /// (кирпич N-P8). Пока кэш не собран
    /// (свежий мир, копия наблюдателя, мир из снапшота до первого тика) —
    /// честный проход по списку: ответ тот же, цена прежняя.
    pub(crate) fn alive_by_class(&self, owner: u8, class: u16) -> i64 {
        if self.scratch.counts.valid {
            // Класса нет в таблице (рукодельный юнит теста) — счётчика для него
            // не заведено, и ответить обязан честный проход, а не ноль.
            if let Some(row) = self.scratch.counts.alive_by_class.get(class as usize) {
                return row.get(owner as usize).copied().unwrap_or(0) as i64;
            }
        }
        self.units
            .iter()
            .filter(|u| u.alive && u.owner == owner && u.class == class)
            .count() as i64
    }

    /// Пока кэш не собран, в том числе сразу после загрузки снапшота,
    /// считаем по тем же трём полям живых юнитов.
    pub(crate) fn alive_by_cid(&self, owner: u8, cid: u8, class: u16) -> i64 {
        if self.scratch.counts.valid {
            return self
                .scratch
                .counts
                .alive_by_cid
                .get(&(class, cid))
                .and_then(|row| row.get(owner as usize))
                .copied()
                .unwrap_or(0) as i64;
        }
        self.units
            .iter()
            .filter(|u| u.alive && u.owner == owner && u.cid == cid && u.class == class)
            .count() as i64
    }

    /// Живая артиллерия игрока по типу лимита — тело [`crate::access::art_count`].
    pub(crate) fn art_count_cached(&self, owner: u8, ind: usize) -> i64 {
        if self.scratch.counts.valid {
            return self
                .scratch
                .counts
                .art
                .get(owner as usize)
                .and_then(|a| a.get(ind))
                .copied()
                .unwrap_or(0) as i64;
        }
        self.units
            .iter()
            .filter(|u| u.alive && u.owner == owner)
            .filter_map(|u| self.classes.get(u.class as usize))
            .filter(|c| c.artind >= 0 && c.artind as usize == ind)
            .count() as i64
    }

    /// Вклад ЮНИТОВ в `resconsume` каждого игрока — тело
    /// [`crate::upkeep::consume_all`] (кирпич N-P8). Здания в таблицу не
    /// входят, их складывает сам вызывающий.
    pub(crate) fn consume_units(&self) -> [[i64; NUM_RESOURCES]; MAX_PLAYERS] {
        if self.scratch.counts.valid {
            return self.scratch.counts.consume;
        }
        let mut out = [[0i64; NUM_RESOURCES]; MAX_PLAYERS];
        for u in self.units.iter().filter(|u| u.alive) {
            if let Some(slot) = out.get_mut(u.owner as usize) {
                add_unit_consume(slot, &self.classes, u.class, 1);
            }
        }
        out
    }

    /// Индекс лимита артиллерии класса, [`None`] — не артиллерия
    /// (`gc_obj_artind_none`, dmscript.global:449).
    fn art_slot(&self, class: u16) -> Option<usize> {
        let c = self.classes.get(class as usize)?;
        (c.artind >= 0 && (c.artind as usize) < crate::access::NUM_ARTILLERY_TYPES)
            .then_some(c.artind as usize)
    }

    /// Юнит появился у игрока (рождение или переход по захвату/бунту) —
    /// счётчики правятся дельтой, как `_unit_AddObjToPlayerCounters`
    /// (unit.script:3816-3833). Пока кэш не собран, дельту копить незачем:
    /// сборка всё пересчитает.
    pub(crate) fn counts_add(&mut self, owner: u8, cid: u8, class: u16) {
        // `alive`/`art` индексируются владельцем без клипа, тогда как
        // [`World::player_mut`] чужой слот прижимает к 11: расхождение сегодня
        // недостижимо, но пусть падает громко, а не тихо теряет счёт.
        debug_assert!((owner as usize) < crate::world::MAX_PLAYERS);
        if !self.scratch.counts.valid {
            return;
        }
        let slot = self.art_slot(class);
        self.scratch.counts.total += 1;
        if let Some(a) = self.scratch.counts.alive.get_mut(owner as usize) {
            *a += 1;
            self.scratch
                .counts
                .alive_by_cid
                .entry((class, cid))
                .or_default()[owner as usize] += 1;
        }
        // `resconsume[i] += consume[i]` и `+= gc_obj_foodperunit`
        // (unit.script:3810, :3821).
        if let Some(row) = self.scratch.counts.consume.get_mut(owner as usize) {
            add_unit_consume(row, &self.classes, class, 1);
        }
        if let Some(a) = self
            .scratch
            .counts
            .alive_by_class
            .get_mut(class as usize)
            .and_then(|c| c.get_mut(owner as usize))
        {
            *a += 1;
        }
        if let Some(ind) = slot {
            if let Some(a) = self.scratch.counts.art.get_mut(owner as usize) {
                a[ind] += 1;
            }
        }
    }

    /// Юнит перестал быть юнитом ЭТОГО игрока (смерть, захват, бунт) —
    /// `_unit_RemoveObjFromPlayerCounters` (unit.script:3869-3951).
    pub(crate) fn counts_remove(&mut self, owner: u8, cid: u8, class: u16) {
        debug_assert!((owner as usize) < crate::world::MAX_PLAYERS);
        if !self.scratch.counts.valid {
            return;
        }
        let slot = self.art_slot(class);
        self.scratch.counts.total = self.scratch.counts.total.saturating_sub(1);
        if let Some(a) = self.scratch.counts.alive.get_mut(owner as usize) {
            *a = a.saturating_sub(1);
            let by_cid = &mut self.scratch.counts.alive_by_cid;
            if let Some(row) = by_cid.get_mut(&(class, cid)) {
                row[owner as usize] = row[owner as usize].saturating_sub(1);
                if row.iter().all(|&count| count == 0) {
                    by_cid.remove(&(class, cid));
                }
            }
        }
        // `resconsume[i] -= consume[i]` и `-= gc_obj_foodperunit`
        // (unit.script:3896, :3907).
        if let Some(row) = self.scratch.counts.consume.get_mut(owner as usize) {
            add_unit_consume(row, &self.classes, class, -1);
        }
        if let Some(a) = self
            .scratch
            .counts
            .alive_by_class
            .get_mut(class as usize)
            .and_then(|c| c.get_mut(owner as usize))
        {
            *a = a.saturating_sub(1);
        }
        if let Some(ind) = slot {
            if let Some(a) = self.scratch.counts.art.get_mut(owner as usize) {
                a[ind] = a[ind].saturating_sub(1);
            }
        }
    }

    /// Детерминированная пересборка счётчиков — единственный проход по всем
    /// юнитам за всю жизнь мира. Зовётся первой строкой тика: мир из снапшота
    /// приходит без [`Scratch`], и кэш обязан восстановиться сам
    /// (`perf-plan.md` §6.4).
    pub(crate) fn ensure_player_counts(&mut self) {
        if self.scratch.counts.valid {
            return;
        }
        let mut c = crate::world::types::PlayerCounts {
            valid: true,
            // Длина — по таблице классов: она задаётся реплеем один раз и в
            // ходе партии не меняется, поэтому индекс класса всегда в границах
            // (а если класс всё же вне таблицы — счётчик просто не ведётся, и
            // читатель уходит на честный проход).
            alive_by_class: vec![[0u32; MAX_PLAYERS]; self.classes.len()],
            ..Default::default()
        };
        for u in self.units.iter().filter(|u| u.alive) {
            c.total += 1;
            if let Some(a) = c.alive.get_mut(u.owner as usize) {
                *a += 1;
                c.alive_by_cid.entry((u.class, u.cid)).or_default()[u.owner as usize] += 1;
            }
            if let Some(a) = c
                .alive_by_class
                .get_mut(u.class as usize)
                .and_then(|k| k.get_mut(u.owner as usize))
            {
                *a += 1;
            }
            if let Some(row) = c.consume.get_mut(u.owner as usize) {
                add_unit_consume(row, &self.classes, u.class, 1);
            }
            let slot = self.classes.get(u.class as usize).and_then(|k| {
                (k.artind >= 0 && (k.artind as usize) < crate::access::NUM_ARTILLERY_TYPES)
                    .then_some(k.artind as usize)
            });
            if let Some(ind) = slot {
                if let Some(a) = c.art.get_mut(u.owner as usize) {
                    a[ind] += 1;
                }
            }
        }
        self.scratch.counts = c;
    }

    /// Собрать счётчики вне тика — для тестов, которые дёргают механики
    /// напрямую, без [`World::step`].
    #[doc(hidden)]
    pub fn ensure_counts_for_test(&mut self) {
        self.ensure_player_counts();
    }

    /// Пиннящая проверка конвенции derived-кэшей (`perf-plan.md` §6.4):
    /// «кэш == пересчёт». Пересобирает счётчики и решётку окружения с нуля и
    /// сверяет с тем, что накопили дельты. `Err` — расхождение, то есть
    /// пропущенный хук; зовётся из `tests/derived_cache.rs` после каждого
    /// тика, а в горячем коде — никогда.
    #[doc(hidden)]
    pub fn check_derived_caches(&self) -> Result<(), String> {
        let mut fresh = crate::world::types::PlayerCounts {
            alive_by_class: vec![[0u32; MAX_PLAYERS]; self.classes.len()],
            ..Default::default()
        };
        for u in self.units.iter().filter(|u| u.alive) {
            fresh.total += 1;
            if let Some(a) = fresh.alive.get_mut(u.owner as usize) {
                *a += 1;
                fresh.alive_by_cid.entry((u.class, u.cid)).or_default()[u.owner as usize] += 1;
            }
            if let Some(a) = fresh
                .alive_by_class
                .get_mut(u.class as usize)
                .and_then(|k| k.get_mut(u.owner as usize))
            {
                *a += 1;
            }
            if let Some(row) = fresh.consume.get_mut(u.owner as usize) {
                add_unit_consume(row, &self.classes, u.class, 1);
            }
            let slot = self.art_slot(u.class);
            if let Some(ind) = slot {
                if let Some(a) = fresh.art.get_mut(u.owner as usize) {
                    a[ind] += 1;
                }
            }
        }
        let have = &self.scratch.counts;
        if have.valid {
            if have.total != fresh.total {
                return Err(format!(
                    "живых всего: кэш {} != пересчёт {}",
                    have.total, fresh.total
                ));
            }
            if have.alive != fresh.alive {
                return Err(format!(
                    "живых по игроку: кэш {:?} != пересчёт {:?}",
                    have.alive, fresh.alive
                ));
            }
            if have.art != fresh.art {
                return Err(format!(
                    "артиллерия: кэш {:?} != пересчёт {:?}",
                    have.art, fresh.art
                ));
            }
            if have.consume != fresh.consume {
                return Err(format!(
                    "содержание по игроку: кэш {:?} != пересчёт {:?}",
                    have.consume, fresh.consume
                ));
            }
            if have.alive_by_cid != fresh.alive_by_cid {
                return Err("живые по классу и нации: кэш разошёлся с пересчётом".to_string());
            }
            if have.alive_by_class != fresh.alive_by_class {
                let bad = have
                    .alive_by_class
                    .iter()
                    .zip(fresh.alive_by_class.iter())
                    .position(|(a, b)| a != b);
                return Err(format!(
                    "живых по классу: расхождение на классе {bad:?} (кэш {:?}, пересчёт {:?})",
                    bad.and_then(|i| have.alive_by_class.get(i)),
                    bad.and_then(|i| fresh.alive_by_class.get(i)),
                ));
            }
        }
        let mut grid = crate::grid::NodeGrid::default();
        grid.rebuild(&self.map, &self.nodes);
        if !self.scratch.node_grid.is_empty() && self.scratch.node_grid != grid {
            return Err("решётка окружения разошлась с пересборкой".to_string());
        }
        Ok(())
    }
}
