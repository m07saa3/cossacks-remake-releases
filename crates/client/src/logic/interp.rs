//! Интерполяция рендера между тиками и визуальные «корпсы» (M3 «Плавность»).
//!
//! Клиент держит снимки двух последних исполненных тиков; рендер ставит
//! юнита в lerp(prev, curr, alpha). Facing — из дельты позиций за тик с
//! экспоненциальным сглаживанием; стоящий юнит в отряде берёт фронт отряда.
//! Смерть (alive true→false или слот переиспользован новым поколением)
//! рождает [`Corpse`] — пока это гаснущий диск (~2 с); агент B посадит на
//! эти записи death-анимацию, поэтому список публичен.

use crate::logic::{fow::Fow, yaw_from_dir, UnitView};
use bevy::math::Vec2;

/// Срок жизни трупа; `age >= CORPSE_FADE_SECS` — запись удаляется.
/// 12 с: death-цикл (~2 с) + полежать + уход в землю (тайминги — scene.rs).
pub const CORPSE_FADE_SECS: f32 = 12.0;
/// Сдвиг за тик меньше порога — юнит «стоит» (берём фронт отряда).
const STILL_EPS: f32 = 1e-3;
/// Постоянная времени сглаживания поворота, сек.
const FACING_TAU: f32 = 0.12;

/// Запасной yaw новорождённого, когда сим не дал направления (нулевой вектор
/// в снимке): 0 — меш смотрит в −Z, «спиной к камере».
///
/// Раньше эта константа была ЕДИНСТВЕННЫМ источником угла рождения, и потому
/// любой новорождённый вне отряда стоял спиной. Теперь угол берётся из
/// `Unit::facing` ([`UnitView::facing`]), который сим считает из крена
/// оригинала ([`sim::rotate::unit_dir_from_roll`]): у крестьян стартовой
/// расстановки крен 180° — лицом к камере, у выходящего из здания — вектор
/// «из двери наружу» (`production.rs`). Позу палитры см. [`PALETTE_YAW`].
///
/// Юнит В ОТРЯДЕ по-прежнему берёт фронт отряда — там угол задаёт строй.
const SPAWN_YAW: f32 = 0.0;

/// Нулевой крен из refunit.prop:264–265. В редакторе перед модели (−Z)
/// смотрит влево (−X), замер двух силуэтов в N-C120 §3.4 и карточке.
/// У движения, работы и строя уже есть мировой вектор, им поправка не нужна.
const PALETTE_YAW: f32 = std::f32::consts::FRAC_PI_2;

/// Визуальный труп — чисто клиентская запись, в симе трупов нет.
#[derive(Clone, Debug)]
pub struct Corpse {
    pub(crate) id: sim::UnitId,
    pub(crate) blend: Option<super::anim::Blend>,
    /// Стабильный ключ для маппинга на entity рендера.
    pub key: u64,
    /// Сид визуальной случайности (вариант death-цикла и темп падения) —
    /// [`crate::logic::anim::death_seed`] от `UnitId` погибшего.
    ///
    /// Отдельно от [`Self::key`] намеренно: ключ — клиентский счётчик смертей,
    /// у переподключившегося он начинается заново, и труп сменил бы позу и
    /// темп. Сид растёт из `UnitId`, поэтому переживает реджойн (спека
    /// `docs/spec/corpses.md` §12 п. 4).
    pub seed: u64,
    pub x: f32,
    pub y: f32,
    /// Yaw юнита в момент смерти (радианы).
    pub yaw: f32,
    pub class: u16,
    pub owner: u8,
    /// Радиус тела (для размера диска-заглушки).
    pub radius: f32,
    /// Секунд с момента смерти.
    pub age: f32,
    pub water_surface: Option<f32>,
}

/// Снимки prev/curr, сглаженный facing по слотам и список трупов.
#[derive(Default)]
pub struct Interp {
    /// Состояние перед последним исполненным тиком.
    pub prev: Vec<UnitView>,
    /// Состояние после последнего исполненного тика — что рисуем.
    pub curr: Vec<UnitView>,
    /// Сетевая поправка на текущем отрезке, только у непрерывно идущих юнитов.
    corrections: Vec<(f32, f32)>,
    /// Только экранная координата. Снимки и события остаются неизменными.
    walks: Vec<Option<Walk>>,
    /// Сглаженный yaw по слоту юнита (радианы).
    pub facing: Vec<f32>,
    /// Поза при расстановке до первого действия. Вне редактора вектор пуст.
    palette_pose: Vec<bool>,
    pub corpses: Vec<Corpse>,
    next_corpse_key: u64,
}

#[derive(Clone, Copy)]
struct Walk {
    id: sim::UnitId,
    step: Vec2,
    shown: Vec2,
}

/// Прямой ход по подтверждённому приказу. Консервативно проверяем все
/// полуклетки заметённого прямоугольника, включая радиус тела.
fn walk_step(
    w: &sim::World,
    fog: Option<&Fow>,
    p: &UnitView,
    c: &UnitView,
    lead: f32,
) -> Option<Vec2> {
    if p.id != c.id
        || !p.walking
        || !c.walking
        || p.hidden
        || p.birth
        || c.birth
        || p.strike_seq != c.strike_seq
        || p.clip_after_strike
        || c.clip_after_strike
        || c.naval.surface().is_some()
    {
        return None;
    }
    let unit = w.unit(c.id)?;
    if unit.owner != c.owner || !unit.alive || unit.is_inside() {
        return None;
    }
    let sim::Order::Move {
        goal,
        arrived: false,
        ..
    } = unit.order
    else {
        return None;
    };
    let start = Vec2::new(c.x, c.y);
    let step = start - Vec2::new(p.x, p.y);
    let goal = Vec2::new(goal.x.to_num(), goal.y.to_num());
    if step.length_squared() < STILL_EPS * STILL_EPS
        || (goal - start).dot(step) <= (lead + 1.0) * step.length_squared()
    {
        return None;
    }
    walk_clear(w, fog, start, start + step * lead, c.radius).then_some(step)
}

fn walk_clear(w: &sim::World, fog: Option<&Fow>, start: Vec2, end: Vec2, radius: f32) -> bool {
    let min = ((start.min(end) - Vec2::splat(radius)) * 2.0)
        .floor()
        .as_ivec2();
    let max = ((start.max(end) + Vec2::splat(radius)) * 2.0)
        .floor()
        .as_ivec2();
    for y in min.y..=max.y {
        for x in min.x..=max.x {
            // Сначала проверяем LOS, чтобы препятствие в темноте не влияло
            // на ход модели. Каждая полуклетка целиком лежит в одном тайле.
            if fog.is_some_and(|f| !f.is_visible(x as f32 * 0.5 + 0.25, y as f32 * 0.5 + 0.25))
                || w.map.blocked_half(x, y)
            {
                return false;
            }
        }
    }
    true
}

impl Interp {
    pub fn new() -> Self {
        Interp::default()
    }

    /// Мир заменён целиком (снапшот входа/лечения, конец догона):
    /// prev = curr — телепорт без lerp, смертей не ищем (иначе весь догон
    /// высыпался бы горой трупов).
    pub fn resync(&mut self, snap: Vec<UnitView>) {
        self.walks.clear();
        self.corrections.clear();
        self.palette_pose.clear();
        self.prev = snap.clone();
        self.curr = snap;
        self.sync_facing_len();
        // Мир пришёл ЦЕЛИКОМ, поэтому `prev == curr` и «свежим» здесь никто
        // не считается: [`Self::update_facing`] не даст этим юнитам угла
        // вовсе, и вся расстановка встанет по нулю массива — спиной к камере
        // (жалоба владельца 2026-08-29 о стартовых крестьянах). Угол корпуса
        // знает сим (`Unit::facing`) — берём его.
        for i in 0..self.curr.len() {
            if self.curr[i].alive {
                self.facing[i] = spawn_yaw(self.curr[i].facing);
            }
        }
    }

    /// Исполнен ровно один тик: снимок после шага становится curr, прежний
    /// curr — prev; переходы «был жив → нет» и переиспользование слота
    /// (сменился generation) дают трупы.
    pub fn push(&mut self, snap: Vec<UnitView>) {
        self.push_with_world(snap, None);
    }

    /// Из копии мира читаем только режим сессии и справочник классов.
    /// Переходы позы ведём по снимкам тиков, включая промежуточные при догоне.
    pub fn push_with_world(&mut self, snap: Vec<UnitView>, world: Option<&sim::World>) {
        self.walks.clear();
        self.corrections.clear();
        self.push_snapshot(snap, world);
    }

    pub fn push_paced(&mut self, snap: Vec<UnitView>, world: Option<&sim::World>) {
        self.smooth_walk(&snap);
        self.push_snapshot(snap, world);
    }

    fn push_snapshot(&mut self, snap: Vec<UnitView>, world: Option<&sim::World>) {
        std::mem::swap(&mut self.prev, &mut self.curr);
        self.curr = snap;
        self.sync_facing_len();
        if let Some(w) = world.filter(|w| w.is_sandbox()) {
            self.palette_pose.resize(self.curr.len(), false);
            for (i, c) in self.curr.iter().enumerate() {
                let previous = self.prev.get(i).filter(|p| p.id == c.id);
                // WriteNew (onmousemove.inc:89, writenew.inc:28,39–40)
                // оставляет крен шаблона всем, кроме кораблей. Выход из
                // здания и возвращение из укрытия не являются расстановкой.
                self.palette_pose[i] = c.alive
                    && !c.hidden
                    && !c.birth
                    && c.idle
                    && c.squad.is_none()
                    && !c.weapon_ready
                    && c.work_face.is_none()
                    && c.facing == (0.0, -1.0)
                    && match previous {
                        Some(p) => self.palette_pose[i] && (p.x, p.y) == (c.x, c.y),
                        None => w.classes[c.class as usize].explmedia != sim::class::EXPLMEDIA_SHIP,
                    };
            }
        } else {
            self.palette_pose.clear();
        }
        for i in 0..self.prev.len() {
            let p = self.prev[i];
            if !p.alive {
                continue;
            }
            let died = match self.curr.get(i) {
                Some(c) => !c.alive || c.id != p.id,
                None => true,
            };
            if died {
                let key = self.next_corpse_key;
                self.next_corpse_key += 1;
                let final_view = self.curr.get(i).filter(|c| c.id == p.id);
                let final_pos = final_view.unwrap_or(&p);
                let drawn_yaw = self.facing.get(i).copied().unwrap_or(0.0);
                let cannon = world
                    .and_then(|w| w.classes.get(p.class as usize))
                    .is_some_and(|class| class.sid == "cannon");
                let yaw = if cannon {
                    final_view.map_or(drawn_yaw, |c| {
                        wrap_pi(drawn_yaw + wrap_pi(spawn_yaw(c.facing) - drawn_yaw))
                    })
                } else {
                    drawn_yaw
                };
                self.corpses.push(Corpse {
                    id: p.id,
                    blend: None,
                    key,
                    seed: crate::logic::anim::death_seed(p.id),
                    x: final_pos.x,
                    y: final_pos.y,
                    yaw,
                    class: p.class,
                    owner: p.owner,
                    radius: p.radius,
                    age: 0.0,
                    water_surface: p.naval.surface(),
                });
            }
        }
    }

    /// Выравниваем входящую скорость по двум уже исполненным шагам.
    /// Кубическая поправка затухает к концу отрезка, не меняя его концов.
    /// Резкие повороты, остановки и смена состояния сохраняют обычный lerp.
    fn smooth_walk(&mut self, next: &[UnitView]) {
        self.corrections.clear();
        for ((a, b), c) in self.prev.iter().zip(&self.curr).zip(next) {
            let mut correction = (0.0, 0.0);
            if [a, b, c].iter().all(|u| {
                u.id == b.id
                    && u.alive
                    && !u.hidden
                    && !u.birth
                    && u.walking
                    && u.strike_seq == b.strike_seq
                    && !u.clip_after_strike
            }) {
                let dx = c.x - b.x;
                let dy = c.y - b.y;
                let ex = b.x - a.x - dx;
                let ey = b.y - a.y - dy;
                let change = ex * ex + ey * ey;
                if change <= 0.25 * (dx * dx + dy * dy) && change <= 0.04 {
                    correction = (ex, ey);
                }
            }
            self.corrections.push(correction);
        }
    }

    fn sync_facing_len(&mut self) {
        if self.facing.len() < self.curr.len() {
            self.facing.resize(self.curr.len(), 0.0);
        }
    }

    /// Позиция слота `i` при фазе `alpha` (None — юнит не рисуется).
    /// Свежий юнит (слот сменил поколение) ставится без lerp.
    ///
    /// СИДЯЩИЙ ВНУТРИ здания ([`UnitView::hidden`], `gc_statetag_visual_hide`)
    /// координаты не отдаёт вовсе: у оригинала вход в шахту снимает объект
    /// со сцены целиком — `SetGameObjectVisibleByHandle(myHnd, False)` и
    /// `SetGameObjectCollisionDetectionByHandle(myHnd, False)`
    /// (`units/unit.inc/ontagstates.inc:861-862`). Через `None` уходят разом
    /// меш, кисть выделения и тень: их держит одна и та же сущность слота
    /// ([`crate::scene::sync_units`], [`crate::scene::sync_unit_shadows`]).
    pub fn pos(&self, i: usize, alpha: f32) -> Option<(f32, f32)> {
        if let Some(Some(walk)) = self.walks.get(i) {
            let c = self.curr.get(i)?;
            if c.alive && !c.hidden && c.id == walk.id {
                return Some(walk.shown.into());
            }
        }
        self.confirmed_pos(i, alpha)
    }

    /// Для обзора и кисти берём обычный lerp только у слотов с прогнозом.
    /// Остальные координаты уже готовы в представлении ввода.
    pub fn unpredicted(&self, u: &UnitView, alpha: f32) -> (f32, f32) {
        let i = u.id.index as usize;
        if self
            .walks
            .get(i)
            .is_some_and(|w| w.is_some_and(|walk| walk.id == u.id))
        {
            return self.confirmed_pos(i, alpha).unwrap_or((u.x, u.y));
        }
        (u.x, u.y)
    }

    pub fn clear_walk(&mut self) -> bool {
        let active = !self.walks.is_empty();
        self.walks.clear();
        active
    }

    fn confirmed_pos(&self, i: usize, alpha: f32) -> Option<(f32, f32)> {
        let c = self.curr.get(i)?;
        if !c.alive || c.hidden {
            return None;
        }
        match self.prev.get(i) {
            // ВЫХОД из здания (`ExitUnits`) считается появлением, а не
            // движением: прошлый тик юнит стоял в точке ЗДАНИЯ, и lerp
            // протащил бы его сквозь стену. `p.hidden` рвёт интерполяцию —
            // юнит встаёт сразу в наружную точку выхода.
            Some(p) if p.alive && !p.hidden && p.id == c.id => {
                if p.strike_seq != c.strike_seq {
                    return Some((c.x, c.y));
                }
                let a = alpha.clamp(0.0, 1.0);
                let (mut x, mut y) = (p.x + (c.x - p.x) * a, p.y + (c.y - p.y) * a);
                if let Some(&(dx, dy)) = self.corrections.get(i) {
                    let weight = a * (1.0 - a) * (1.0 - a);
                    x += weight * dx;
                    y += weight * dy;
                }
                Some((x, y))
            }
            _ => Some((c.x, c.y)),
        }
    }

    /// Продолжаем только подтверждённый шаг. На приходе пачки возвращаемся
    /// к lerp. При несовпадении направления или Stop ограничиваем поправку
    /// длиной шага за кадр, чтобы не переносить модель одним скачком.
    pub fn continue_walk(
        &mut self,
        world: Option<&sim::World>,
        fog: Option<&Fow>,
        side: Option<u8>,
        lead: f32,
        alpha: f32,
        dt: f32,
    ) {
        if lead == 0.0 && self.walks.is_empty() {
            return;
        }
        let Some(world) = world else {
            self.walks.clear();
            return;
        };
        self.walks.resize(self.curr.len(), None);
        let mut active = false;
        for i in 0..self.curr.len() {
            let c = &self.curr[i];
            let old = self.walks[i].take().filter(|walk| walk.id == c.id);
            let Some(p) = self.prev.get(i) else { continue };
            if side != Some(c.owner)
                || p.owner != c.owner
                || !c.alive
                || c.hidden
                || !p.alive
                || p.id != c.id
                || p.strike_seq != c.strike_seq
            {
                continue;
            }
            let step = if lead > 0.0 {
                walk_step(world, fog, p, c, lead)
            } else {
                None
            };
            let target =
                Vec2::from(self.confirmed_pos(i, alpha).unwrap()) + step.unwrap_or_default() * lead;
            let (shown, velocity) = match old {
                Some(walk) => {
                    let max = walk.step.length() * dt * 1.2;
                    let delta = target - walk.shown;
                    if delta.length_squared() <= max * max {
                        let Some(step) = step else { continue };
                        (target, step)
                    } else if !walk_clear(world, fog, walk.shown, target, c.radius) {
                        continue;
                    } else {
                        (walk.shown + delta.clamp_length_max(max), walk.step)
                    }
                }
                None => {
                    let Some(step) = step else { continue };
                    (target, step)
                }
            };
            self.walks[i] = Some(Walk {
                id: c.id,
                shown,
                step: velocity,
            });
            active = true;
        }
        if !active {
            self.walks.clear();
        }
    }

    /// Кадровое сглаживание facing: цель — дельта позиций за тик; юнит стоит
    /// и состоит в отряде — фронт отряда (`squad_yaws[squad]`); иначе цель
    /// прежняя. Свежему юниту угол ставится сразу, без разворота с нуля.
    pub fn update_facing(&mut self, squad_yaws: &[Option<f32>], dt_secs: f32) {
        for i in 0..self.curr.len() {
            let c = self.curr[i];
            // Сидящего внутри не рисуют — и угол ему не нужен: на выходе он
            // возьмётся заново, как «свежему» (ниже).
            if !c.alive || c.hidden {
                continue;
            }
            if self.palette_pose.get(i) == Some(&true) {
                self.facing[i] = PALETTE_YAW;
                continue;
            }
            let squad_yaw = c
                .squad
                .and_then(|s| squad_yaws.get(s as usize).copied().flatten());
            let fresh =
                !matches!(self.prev.get(i), Some(p) if p.alive && !p.hidden && p.id == c.id);
            // A confirmed strike uses the simulated root and aim.
            let strike = !fresh && self.prev[i].strike_seq != c.strike_seq;
            if strike
                || (c.attack_state.is_some()
                    && !c.walking
                    && (fresh || {
                        let p = self.prev[i];
                        (c.x - p.x).powi(2) + (c.y - p.y).powi(2) <= STILL_EPS * STILL_EPS
                    }))
            {
                self.facing[i] = spawn_yaw(c.facing);
                continue;
            }
            let target = if fresh {
                // Рождение: фронт отряда, а вне отряда — направление сима.
                // Раньше здесь было `squad_yaw` без запасного значения, и
                // одиночный юнит наследовал угол ПРЕДЫДУЩЕГО жильца слота.
                Some(squad_yaw.unwrap_or_else(|| spawn_yaw(c.facing)))
            } else {
                let p = self.prev[i];
                let (dx, dy) = (c.x - p.x, c.y - p.y);
                if dx * dx + dy * dy > STILL_EPS * STILL_EPS {
                    Some(yaw_from_dir(dx, dy))
                } else if let Some((fx, fy)) = c.work_face {
                    // Работает — смотрит на объект работы (здание стройки,
                    // дерево, камень): `SetupRotatingToTarget` оригинала,
                    // `u/ontagstates.inc:429-475`. Иначе строитель стоял бы
                    // спиной к зданию: точка строителя лежит СНАРУЖИ контура,
                    // и шёл он от здания наружу.
                    let (dx, dy) = (fx - c.x, fy - c.y);
                    (dx * dx + dy * dy > STILL_EPS * STILL_EPS).then(|| yaw_from_dir(dx, dy))
                } else {
                    // Стоит вне отряда и не работает: угол корпуса всё равно
                    // известен — его ведёт сим (бой, доворот на месте,
                    // рождение). Раньше здесь было `None`, и юнит навсегда
                    // оставался с тем углом, какой достался массиву.
                    squad_yaw.or_else(|| Some(spawn_yaw(c.facing)))
                }
            };
            if let Some(t) = target {
                self.facing[i] = if fresh {
                    t
                } else {
                    approach_angle(self.facing[i], t, dt_secs, FACING_TAU)
                };
            }
        }
    }

    /// Пушки и корабли поворачиваются по курсу сима, включая доворот на месте.
    pub fn cannon_facing(&mut self, world: &sim::World, alpha: f32) {
        for (i, c) in self.curr.iter().enumerate() {
            if !c.alive
                || c.hidden
                || self.palette_pose.get(i) == Some(&true)
                || !c.naval.is_water()
                    && !world
                        .classes
                        .get(c.class as usize)
                        .is_some_and(|class| class.sid == "cannon")
            {
                continue;
            }
            let target = spawn_yaw(c.facing);
            self.facing[i] = match self.prev.get(i) {
                Some(p) if p.alive && !p.hidden && p.id == c.id && p.strike_seq == c.strike_seq => {
                    let from = spawn_yaw(p.facing);
                    wrap_pi(from + wrap_pi(target - from) * alpha.clamp(0.0, 1.0))
                }
                _ => target,
            };
        }
    }

    /// Старение и отсев истлевших трупов.
    pub fn age_corpses(&mut self, dt_secs: f32) {
        for c in &mut self.corpses {
            c.age += dt_secs;
        }
        self.corpses.retain(|c| {
            c.age
                < if c.water_surface.is_some() {
                    85.
                } else {
                    CORPSE_FADE_SECS
                }
        });
    }
}

/// Yaw рождения по направлению сима; вырожденный вектор — [`SPAWN_YAW`].
pub fn spawn_yaw((fx, fy): (f32, f32)) -> f32 {
    if fx * fx + fy * fy > STILL_EPS * STILL_EPS {
        yaw_from_dir(fx, fy)
    } else {
        SPAWN_YAW
    }
}

/// Нормализация угла в (−π, π].
pub fn wrap_pi(a: f32) -> f32 {
    let two_pi = std::f32::consts::TAU;
    let mut r = a.rem_euclid(two_pi);
    if r > std::f32::consts::PI {
        r -= two_pi;
    }
    r
}

/// Экспоненциальное сглаживание угла по короткой дуге.
pub fn approach_angle(cur: f32, target: f32, dt_secs: f32, tau: f32) -> f32 {
    let k = 1.0 - (-dt_secs / tau.max(1e-6)).exp();
    wrap_pi(cur + wrap_pi(target - cur) * k)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sim::UnitId;

    fn uv(index: u32, generation: u32, x: f32, y: f32) -> UnitView {
        UnitView {
            naval: Default::default(),
            facing: (0.0, -1.0),
            id: UnitId { index, generation },
            alive: true,
            owner: 0,
            class: 0,
            squad: None,
            stand_ground: false,
            search_enemy: true,
            x,
            y,
            radius: 0.2,
            pick_box: crate::logic::pick::HitBox::UNIT,
            hp_frac: 1.0,
            ranged: false,
            cooldown: 0,
            strike_seq: 0,
            attack_state: None,
            clip_ticks: 0,
            clip_after_strike: false,
            prev_weapon_tag: None,
            weapon_ready: false,
            hidden: false,
            birth: false,
            stance: sim::Stance::Normal,
            guarding: false,
            direct_attack: false,
            walking: false,
            carry: sim::Carry::NONE,
            weapon_slot: 0,
            work: crate::logic::WorkKind::None,
            work_beat: 0,
            work_face: None,
            idle: false,
        }
    }

    fn dead(mut u: UnitView) -> UnitView {
        u.alive = false;
        u
    }

    #[test]
    fn pacing_walk_stays_inside_visible_path_and_drops_on_discontinuity() {
        let mut w = sim::World::new(17, sim::Map::open(64, 64), sim::scenario::m1_classes())
            .with_building_classes(vec![sim::scenario::m1_tower_class()]);
        let id = w.spawn(0, 0, sim::Map::tile_center(8, 8));
        w.spawn(1, 0, sim::Map::tile_center(44, 44));
        w.start_match(&[0, 1]);
        let order = |x| sim::Command::Move {
            units: vec![id],
            goal: sim::Map::tile_center(x, 8),
            attack: false,
            dir: sim::V2::new(sim::Fx::ONE, sim::Fx::ZERO),
        };
        w.step(&[order(40)]);
        let p = UnitView {
            id,
            walking: true,
            ..uv(0, 0, 8.1, 8.5)
        };
        let c = UnitView { x: 8.5, ..p };
        let mut interp = Interp::new();
        interp.resync(vec![p]);
        interp.push_paced(vec![c], Some(&w));
        interp.continue_walk(Some(&w), None, Some(1), 3.0, 1.0, 0.4);
        assert_eq!(interp.pos(0, 1.0), Some((8.5, 8.5)));
        let mut fog = Fow::new(64.0, 64.0);
        fog.recompute([crate::logic::fow::Source {
            x: 7.5,
            y: 8.5,
            dov: 1,
        }]);
        assert!(fog.is_visible(c.x, c.y));
        assert!(!fog.is_visible(9.7, c.y));
        interp.continue_walk(Some(&w), Some(&fog), Some(0), 3.0, 1.0, 0.4);
        assert_eq!(interp.pos(0, 1.0), Some((8.5, 8.5)));
        fog.set_enabled(false);
        interp.continue_walk(Some(&w), Some(&fog), Some(0), 3.0, 1.0, 0.4);
        assert!((interp.pos(0, 1.0).unwrap().0 - 9.7).abs() < 0.001);
        interp.continue_walk(Some(&w), None, Some(0), 3.0, 1.0, 0.4);
        assert!((interp.pos(0, 1.0).unwrap().0 - 9.7).abs() < 0.001);
        assert_eq!(interp.curr[0], c);
        let turn = UnitView { y: 8.9, ..c };
        interp.push_paced(vec![turn], Some(&w));
        let old = Vec2::from(interp.pos(0, 1.0).unwrap());
        interp.continue_walk(Some(&w), None, Some(0), 0.0, 1.0, 0.4);
        let corrected = Vec2::from(interp.pos(0, 1.0).unwrap());
        assert!(old.distance(corrected) <= 0.193);
        for _ in 0..10 {
            interp.continue_walk(Some(&w), None, Some(0), 0.0, 1.0, 0.4);
        }
        assert_eq!(interp.pos(0, 1.0), Some((turn.x, turn.y)));
        interp.resync(vec![p]);
        interp.push_paced(vec![c], Some(&w));
        interp.continue_walk(Some(&w), None, Some(0), 3.0, 1.0, 0.4);
        interp.push_paced(vec![dead(c)], Some(&w));
        assert!(interp.pos(0, 1.0).is_none());
        assert_eq!(interp.corpses[0].x, c.x);
        interp.resync(vec![c]);
        assert_eq!(interp.pos(0, 1.0), Some((8.5, 8.5)));
        interp.resync(vec![p]);
        interp.push_paced(vec![c], Some(&w));
        w.step(&[order(9)]);
        interp.continue_walk(Some(&w), None, Some(0), 3.0, 1.0, 0.4);
        assert_eq!(interp.pos(0, 1.0), Some((8.5, 8.5)));
        w.step(&[order(40)]);
        w.place_building_forced(0, 0, sim::Map::tile_center(10, 8))
            .unwrap();
        interp.continue_walk(Some(&w), None, Some(0), 3.0, 1.0, 0.4);
        assert_eq!(interp.pos(0, 1.0), Some((8.5, 8.5)));
        w.map.set_blocked(9, 8, true);
        interp.continue_walk(Some(&w), None, Some(0), 3.0, 1.0, 0.4);
        assert_eq!(interp.pos(0, 1.0), Some((8.5, 8.5)));
    }

    #[test]
    fn pacing_small_walk_corrections_stop_at_discontinuities() {
        let walking = |x| UnitView {
            walking: true,
            ..uv(0, 0, x, 2.0)
        };
        let mut it = Interp::new();
        it.resync(vec![walking(0.0)]);
        it.push_paced(vec![walking(0.4)], None);
        it.push_paced(vec![walking(0.7)], None);
        assert_eq!(it.pos(0, 0.0), Some((0.4, 2.0)));
        assert_eq!(it.pos(0, 1.0), Some((0.7, 2.0)));
        assert!((it.pos(0, 0.5).unwrap().0 - 0.5625).abs() < 0.0001);
        it.push_paced(vec![walking(5.0)], None);
        assert!((it.pos(0, 0.5).unwrap().0 - 2.85).abs() < 0.0001);
        let mut attack = walking(5.3);
        attack.strike_seq += 1;
        it.push_paced(vec![attack], None);
        assert_eq!(it.pos(0, 0.0), Some((5.3, 2.0)));
        it.push_paced(vec![dead(attack)], None);
        assert_eq!(it.pos(0, 0.5), None);
        it.push_paced(vec![uv(0, 1, 8.0, 8.0)], None);
        assert_eq!(it.pos(0, 0.0), Some((8.0, 8.0)));
        it.resync(vec![walking(3.0)]);
        assert_eq!(it.pos(0, 0.5), Some((3.0, 2.0)));
    }

    fn inside(mut u: UnitView) -> UnitView {
        u.hidden = true;
        u
    }

    /// Жалоба владельца 2026-08-29 (баг №4, вторая половина): крестьяне
    /// вошли в шахту, добыча пошла, а сами они остались стоять рядом.
    /// Сидящий внутри координаты НЕ ОТДАЁТ — и сцена сносит его
    /// сущность целиком: меш, кисть и тень висят на ней одной.
    #[test]
    fn a_unit_inside_a_building_has_no_position() {
        let mut it = Interp::new();
        it.push(vec![uv(0, 0, 5.0, 5.0)]);
        it.push(vec![inside(uv(0, 0, 5.0, 5.0))]);
        assert_eq!(it.pos(0, 0.0), None, "в начале тика");
        assert_eq!(it.pos(0, 0.5), None, "и в середине тоже");
        assert_eq!(it.pos(0, 1.0), None, "и в конце");
        // Смерти не было — трупа тоже не бывает.
        assert!(it.corpses.is_empty(), "вход в шахту — не смерть");
    }

    /// Весь путь туда и обратно: вошёл — пропал, вышел (`ExitUnits`) —
    /// появился СРАЗУ в точке выхода, без lerp от координаты здания
    /// (иначе первый кадр выводил бы его из стены).
    #[test]
    fn leaving_a_building_puts_the_unit_at_the_exit_without_lerp() {
        let mut it = Interp::new();
        it.push(vec![uv(0, 0, 5.0, 5.0)]);
        for _ in 0..3 {
            it.push(vec![inside(uv(0, 0, 5.0, 5.0))]);
            assert_eq!(it.pos(0, 0.5), None);
        }
        it.push(vec![uv(0, 0, 7.0, 5.0)]);
        assert_eq!(it.pos(0, 0.0), Some((7.0, 5.0)), "начало тика выхода");
        assert_eq!(
            it.pos(0, 0.5),
            Some((7.0, 5.0)),
            "середина — без скольжения"
        );
        // Следующий тик уже обычный — интерполяция вернулась.
        it.push(vec![uv(0, 0, 9.0, 5.0)]);
        assert_eq!(it.pos(0, 0.5), Some((8.0, 5.0)));
    }

    /// Угол корпуса после выхода берётся У СИМА сразу, без разворота
    /// из того, с чем юнит входил: выход из здания — появление.
    #[test]
    fn a_unit_leaving_a_building_takes_the_sim_facing_at_once() {
        let mut it = Interp::new();
        let mut u = uv(0, 0, 5.0, 5.0);
        u.facing = (0.0, -1.0);
        it.push(vec![u]);
        it.update_facing(&[], 0.05);
        it.push(vec![inside(u)]);
        it.update_facing(&[], 0.05);
        let mut out = uv(0, 0, 7.0, 5.0);
        out.facing = (1.0, 0.0); // вышел лицом на +X
        it.push(vec![out]);
        it.update_facing(&[], 0.05);
        assert!(
            (wrap_pi(it.facing[0] - yaw_from_dir(1.0, 0.0))).abs() < 1e-4,
            "угол после выхода = {}",
            it.facing[0]
        );
    }

    /// Приход мира целиком (вход в партию, лечение снапшотом): угол корпуса
    /// берётся у СИМА, а не остаётся нулём массива.
    ///
    /// Это и есть баг стартовых крестьян: их крен в оригинале 180°
    /// (`dogenerate.inc:1266`), сим кладёт в `facing` (0, +1) — «лицом к
    /// камере», — а клиент показывал ноль массива, то есть спину. `prev` при
    /// `resync` равен `curr`, поэтому «свежим» никто не считается и
    /// `update_facing` таким юнитам угла не даёт вовсе.
    #[test]
    fn resync_takes_facing_from_the_sim() {
        let mut it = Interp::new();
        let mut face_camera = uv(0, 0, 1.0, 1.0);
        face_camera.facing = (0.0, 1.0);
        it.resync(vec![face_camera]);
        // `atan2(-0.0, -1.0)` даёт −π: то же направление, знак нуля другой.
        assert_eq!(it.facing[0].abs(), std::f32::consts::PI, "лицом к камере");
        // Ещё один приход мира, теперь юнит смотрит вдоль +X.
        let mut face_x = uv(0, 0, 1.0, 1.0);
        face_x.facing = (1.0, 0.0);
        it.resync(vec![face_x]);
        assert_eq!(it.facing[0], -std::f32::consts::FRAC_PI_2);
        // Вырожденный вектор сима — запасной угол рождения, а не паника.
        let mut zero = uv(0, 0, 1.0, 1.0);
        zero.facing = (0.0, 0.0);
        it.resync(vec![zero]);
        assert_eq!(it.facing[0], SPAWN_YAW);
    }

    /// Юнит стоит вне отряда и не работает: угол всё равно ведёт сим (доворот
    /// в бою, разворот на месте). Прежде цели не было вовсе, и угол застывал
    /// на том, что достался слоту.
    #[test]
    fn standing_unit_follows_the_sim_facing() {
        let mut it = Interp::new();
        it.resync(vec![uv(0, 0, 1.0, 1.0)]);
        let mut turned = uv(0, 0, 1.0, 1.0);
        turned.facing = (0.0, 1.0);
        it.push(vec![turned]);
        // Полсекунды разворота хватает с запасом: цель одна и та же.
        for _ in 0..30 {
            it.update_facing(&[], 0.05);
        }
        assert!(
            (it.facing[0].abs() - std::f32::consts::PI).abs() < 0.01,
            "юнит обязан довернуться туда, куда смотрит в симе: {}",
            it.facing[0]
        );
    }

    #[test]
    fn lerp_between_ticks() {
        let mut it = Interp::new();
        it.resync(vec![uv(0, 0, 0.0, 0.0)]);
        it.push(vec![uv(0, 0, 2.0, 1.0)]);
        assert_eq!(it.pos(0, 0.0), Some((0.0, 0.0)));
        assert_eq!(it.pos(0, 0.5), Some((1.0, 0.5)));
        assert_eq!(it.pos(0, 1.0), Some((2.0, 1.0)));
    }

    #[test]
    fn fresh_unit_snaps_without_lerp() {
        let mut it = Interp::new();
        it.resync(vec![uv(0, 0, 0.0, 0.0)]);
        // Слот переиспользован новым поколением: телепорт, не lerp от старого.
        it.push(vec![uv(0, 1, 5.0, 5.0)]);
        assert_eq!(it.pos(0, 0.5), Some((5.0, 5.0)));
    }

    #[test]
    fn death_spawns_corpse_at_final_pos() {
        let mut it = Interp::new();
        it.resync(vec![uv(0, 0, 3.0, 4.0)]);
        it.push(vec![dead(uv(0, 0, 3.5, 4.25))]);
        assert_eq!(it.corpses.len(), 1);
        let c = &it.corpses[0];
        assert_eq!((c.x, c.y), (3.5, 4.25));
        assert_eq!(c.age, 0.0);
        assert!(it.pos(0, 0.5).is_none(), "мёртвый слот не рисуется");
    }

    #[test]
    fn slot_reuse_counts_as_death() {
        let mut it = Interp::new();
        it.resync(vec![uv(0, 0, 1.0, 1.0)]);
        it.push(vec![uv(0, 1, 9.0, 9.0)]);
        assert_eq!(it.corpses.len(), 1, "старое поколение погибло");
        assert_eq!((it.corpses[0].x, it.corpses[0].y), (1.0, 1.0));
    }

    #[test]
    fn resync_does_not_harvest_corpses() {
        let mut it = Interp::new();
        it.resync(vec![uv(0, 0, 1.0, 1.0)]);
        it.resync(vec![dead(uv(0, 0, 1.0, 1.0))]);
        assert!(it.corpses.is_empty(), "снапшот-замена мира — не смерть");
    }

    #[test]
    fn corpses_age_and_expire() {
        let mut it = Interp::new();
        it.resync(vec![uv(0, 0, 0.0, 0.0)]);
        it.push(vec![dead(uv(0, 0, 0.0, 0.0))]);
        it.age_corpses(CORPSE_FADE_SECS * 0.5);
        assert_eq!(it.corpses.len(), 1);
        it.age_corpses(CORPSE_FADE_SECS * 0.6);
        assert!(it.corpses.is_empty(), "истлевший труп удалён");
    }

    #[test]
    fn approach_angle_takes_short_arc_across_pi() {
        // Из ~π−0.14 в ~−π+0.14: короткая дуга — через π, а не через 0.
        let got = approach_angle(3.0, -3.0, 10.0, 0.12);
        assert!(
            (got - (-3.0)).abs() < 1e-3,
            "должны прийти в цель по короткой дуге, got={got}"
        );
    }

    #[test]
    fn facing_from_move_delta_and_squad_dir() {
        let mut it = Interp::new();
        let mut standing = uv(0, 0, 0.0, 0.0);
        standing.squad = Some(0);
        it.resync(vec![standing, uv(1, 0, 0.0, 0.0)]);
        let mut moved = standing;
        moved.x = 1.0; // юнит 0 пошёл вдоль +x
        it.push(vec![moved, uv(1, 0, 0.0, 0.0)]);
        let squad_yaws = [Some(1.0f32)];
        // Большой dt: сглаживание практически доводит до цели.
        it.update_facing(&squad_yaws, 10.0);
        let expect = crate::logic::yaw_from_dir(1.0, 0.0);
        assert!(
            (wrap_pi(it.facing[0] - expect)).abs() < 1e-2,
            "движущийся смотрит по дельте"
        );

        // Юнит 0 встал: цель — фронт отряда.
        it.push(vec![moved, uv(1, 0, 0.0, 0.0)]);
        it.update_facing(&squad_yaws, 10.0);
        assert!(
            (wrap_pi(it.facing[0] - 1.0)).abs() < 1e-2,
            "стоящий в отряде берёт Squad.dir"
        );

        // Юнит 1 без отряда стоит — угол не трогаем.
        assert_eq!(it.facing[1], 0.0);
    }

    /// Строитель на точке смотрит НА ЗДАНИЕ, а не туда, куда шёл: точка
    /// строителя лежит на полтайла СНАРУЖИ контура (`gc_BuilderShift`), то
    /// есть последний шаг был ОТ здания, и без доворота крестьянин махал бы
    /// молотком в поле (`construction-visual.md` §4.2).
    #[test]
    fn builder_turns_to_the_building() {
        let mut it = Interp::new();
        // Пришёл на точку с юга: шёл в −y, значит смотрит в −y.
        let approach_from = uv(0, 0, 10.0, 12.0);
        let mut at_point = uv(0, 0, 10.0, 11.0);
        it.resync(vec![approach_from]);
        it.push(vec![at_point]);
        it.update_facing(&[], 10.0);
        let walked = crate::logic::yaw_from_dir(0.0, -1.0);
        assert!((wrap_pi(it.facing[0] - walked)).abs() < 1e-2, "шёл на юг");

        // Сел строить здание, которое ПОЗАДИ (в +y): разворот на 180°.
        at_point.work = crate::logic::WorkKind::Construct;
        at_point.work_beat = 115;
        at_point.work_face = Some((10.0, 14.0));
        it.push(vec![at_point]);
        it.update_facing(&[], 10.0);
        let to_building = crate::logic::yaw_from_dir(0.0, 1.0);
        assert!(
            (wrap_pi(it.facing[0] - to_building)).abs() < 1e-2,
            "строитель обязан смотреть на здание, got {}",
            it.facing[0]
        );
    }

    #[test]
    fn palette_pose_lasts_until_first_action_and_resets_on_slot_reuse() {
        let mut w = sim::World::new(1, sim::Map::open(32, 32), sim::scenario::m1_classes());
        w.set_sandbox(true);
        w.spawn(0, 0, sim::Map::tile_center(8, 8));
        let mut it = Interp::new();
        let mut v = crate::logic::view_units(&w)[0];
        for _ in 0..3 {
            it.push_with_world(vec![v], Some(&w));
            it.update_facing(&[], 1.0);
            assert_eq!(it.facing[0], std::f32::consts::FRAC_PI_2);
            assert_eq!(it.curr[0].facing, (0.0, -1.0));
        }
        v.y -= 1.0;
        for _ in 0..2 {
            it.push_with_world(vec![v], Some(&w));
            it.update_facing(&[], 10.0);
            assert!(it.facing[0].abs() < 1e-5);
        }
        v.id.generation += 1;
        it.push_with_world(vec![v], Some(&w));
        it.update_facing(&[], 1.0);
        assert_eq!(it.facing[0], PALETTE_YAW);
        assert!(it.corpses[0].yaw.abs() < 1e-5);
        v.squad = Some(0);
        it.push_with_world(vec![v], Some(&w));
        it.update_facing(&[Some(0.5)], 10.0);
        assert!((it.facing[0] - 0.5).abs() < 1e-5);
    }

    #[test]
    fn palette_pose_excludes_match_ship_birth_exit_and_resync() {
        let mut w = sim::World::new(1, sim::Map::open(32, 32), sim::scenario::m1_classes());
        let mut v = uv(0, 0, 2.0, 3.0);
        v.idle = true;
        let mut it = Interp::new();
        it.push_with_world(vec![v], Some(&w));
        it.update_facing(&[], 1.0);
        assert_eq!(it.facing[0], 0.0);
        w.set_sandbox(true);
        w.classes[1].explmedia = sim::class::EXPLMEDIA_SHIP;
        let mut ship = uv(1, 0, 3.0, 3.0);
        ship.class = 1;
        ship.idle = true;
        let mut born = uv(2, 0, 4.0, 3.0);
        born.idle = true;
        born.birth = true;
        it.push_with_world(vec![inside(v), ship, born], Some(&w));
        born.birth = false;
        it.push_with_world(vec![v, ship, born], Some(&w));
        it.update_facing(&[], 1.0);
        assert_eq!(it.facing, [0.0; 3]);
        v.id.generation += 1;
        it.push_with_world(vec![v], Some(&w));
        it.resync(vec![v]);
        it.update_facing(&[], 1.0);
        assert_eq!(it.facing[0], 0.0);
    }

    /// Вне редактора новый жилец слота получает направление сима.
    #[test]
    fn fresh_unit_outside_squad_faces_spawn_yaw() {
        let mut it = Interp::new();
        let mut old = uv(7, 0, 0.0, 0.0);
        old.squad = None;
        it.resync(vec![old]);
        // Прежний жилец слота развернулся движением вдоль +x.
        let mut moved = old;
        moved.x = 1.0;
        it.push(vec![moved]);
        it.update_facing(&[], 10.0);
        assert!(
            it.facing[0].abs() > 1.0,
            "прежний угол должен быть НЕ нулём"
        );

        // Слот занял НОВЫЙ юнит (другой id) — угол рождения.
        let born = uv(8, 0, 5.0, 5.0);
        it.push(vec![born]);
        it.update_facing(&[], 10.0);
        assert!(
            (wrap_pi(it.facing[0] - SPAWN_YAW)).abs() < 1e-6,
            "новорождённый вне отряда смотрит в −Z, got={}",
            it.facing[0]
        );
    }

    /// Новорождённый берёт направление ИЗ СИМА, а не константу: стартовые
    /// крестьяне приходят с `facing = (0, +1)` (крен 180°, dogenerate.inc:1266)
    /// и обязаны смотреть ЛИЦОМ к камере, то есть yaw = π.
    #[test]
    fn fresh_unit_takes_facing_from_sim() {
        let mut it = Interp::new();
        let mut born = uv(3, 0, 5.0, 5.0);
        born.squad = None;
        born.facing = (0.0, 1.0);
        it.push(vec![born]);
        it.update_facing(&[], 10.0);
        assert!(
            (wrap_pi(it.facing[0] - std::f32::consts::PI)).abs() < 1e-6,
            "крен 180° = лицом к камере, got={}",
            it.facing[0]
        );
    }
}
