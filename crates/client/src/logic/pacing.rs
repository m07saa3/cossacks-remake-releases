//! Темп исполнения тиков (M3 «Плавность»): фиксированный аккумулятор
//! реального времени поверх потока батчей хоста. Чистая логика без Bevy.
//!
//! Правила (docs/design/m3-client.md):
//! - накопилось 50 мс — исполняем 1 тик;
//! - очередь батчей разрослась (> [`SOFT_LAG`] тиков позади головы) —
//!   исполняем 2 (мягкий догон ×2, пока очередь не сядет);
//! - батчей нет (голод сети) — 0 тиков, alpha замирает на 1 (стоп-кадр);
//! - излишек накопителя больше одного тика срезается: спайк кадра не
//!   раскручивает залп тиков — отставание проявится ростом очереди и
//!   мягким догоном.
//!
//! Состояние CatchingUp сюда не заходит: догон исполняется без темпа
//! (`ClientSession::poll_paced` в CatchingUp кап игнорирует).
//!
//! # Две стрелки времени, а не одна (баг владельца «микрорывки»)
//!
//! Тик ИСПОЛНЯЕТ поток симуляции, а не кадр: кадр кладёт бюджет в атомик, а
//! готовый снимок забирает [`crate::simthread::Shared::drain`] — и это уже
//! СЛЕДУЮЩИЙ кадр. Пока накопитель был один, картинка на каждом тике
//! откатывалась почти на целый тик назад: кадр, где `accum` перевалил за
//! 50 мс, обнулял `alpha` — а пара `prev`/`curr` интерполятора оставалась
//! прежней, потому что новый снимок ещё в пути. Рендер прыгал
//! «почти-curr → почти-prev → полтора тика вперёд» двадцать раз в секунду.
//!
//! Поэтому накопителя ДВА, и оба идут по часам кадра:
//!
//! * [`Pacer::accum_ms`] — ТЕМП: тратится в тот кадр, когда бюджет уехал
//!   потоку. Он и держит скорость мира привязанной к реальному времени.
//! * [`Pacer::phase_ms`] — ФАЗА РЕНДЕРА: тратится только когда снимок тика
//!   ДОЕХАЛ до кадра и пара `prev`/`curr` шагнула ([`Pacer::render_step`]).
//!   Данных нет — `alpha` держится на 1 (стоп-кадр на `curr`), и картинка
//!   ждёт, но НЕ едет назад.
//!
//! В сетевом Live фаза идёт по отдельным часам показа. Запас измеряется
//! в исполненных тиках, а паузы доставки — между приходами снимков.
//! Бюджет по-прежнему зависит только от кадрового времени и очереди команд.

/// Миллисекунд на тик симуляции (20 Гц).
pub const TICK_MS: f32 = 1000.0 / sim::TICK_RATE as f32;

/// Порог мягкого догона: очередь длиннее этого — 2 тика за кадр.
pub const SOFT_LAG: u64 = 3;

/// Сколько непоказанных снимков кадр держит в буфере, прежде чем перестанет
/// беречь плавность. Мягкий догон исполняет два тика за кадр, а фаза выпускает
/// один на 50 мс — без этого клапана буфер рос бы, пока догон не кончится, и
/// картинка отстала бы от мира на всю его длину.
pub const MAX_BUFFERED_TICKS: usize = SOFT_LAG as usize;

/// Четыре тика запаса и два пакета догона. В измеренном профиле HUD
/// на 60 FPS очередь достигала семи, а при лимите шесть — скачок в два тика.
pub const NETWORK_BUFFER: usize = 8;

/// Только для видимого шага на открытом месте. При 28 TPS это 125 мс
/// сверх подтверждённого пути. Остаток паузы покрывают интерполяция
/// и плавное снижение темпа. Время симуляции по-прежнему задаёт хост.
const MAX_WALK_LEAD: f32 = 3.5;

#[derive(Debug)]
struct NetworkClock {
    started: bool,
    /// На редких кадрах сохраняем запас снимков после разрыва.
    gap: f32,
    reserve: f32,
    hold: f32,
    speed: f32,
}

/// Потолок долга фазы при голоде и вклада одного спайка кадра: два тика.
/// При наличии снимков дробный остаток предыдущего кадра сохраняется.
const PHASE_CAP_MS: f32 = 2.0 * TICK_MS;

/// Аккумулятор кадрового времени → бюджет тиков кадра (до четырёх в сетевом Live) и фаза
/// интерполяции. Два накопителя, разбор — в шапке модуля.
#[derive(Debug, Default)]
pub struct Pacer {
    /// Темп: тратится выдачей бюджета потоку.
    accum_ms: f32,
    /// Фаза рендера: тратится приходом снимка ([`Pacer::render_step`]).
    phase_ms: f32,
    /// Остаток стартовой задержки показа Solo в игровых мс.
    solo_reserve_ms: Option<f32>,
    network: Option<NetworkClock>,
}

impl Pacer {
    pub fn new() -> Self {
        Pacer::default()
    }

    /// Сброс при смене состояния сессии (вход/лечение/догон).
    pub fn reset(&mut self) {
        self.accum_ms = 0.0;
        self.phase_ms = 0.0;
        self.solo_reserve_ms = None;
        self.network = None;
    }

    /// Один тик после входа или Resync покрывает задержку между выдачей
    /// бюджета и получением снимка. Бюджет и игровые часы идут сразу.
    pub fn reserve_solo_tick(&mut self) {
        self.solo_reserve_ms.get_or_insert(TICK_MS);
    }

    pub fn network_active(&self) -> bool {
        self.network.is_some()
    }

    /// Длительность показанного отрезка в игровых мс. Перед вызовом кадр
    /// уже принял снимки. После него render_step списывает целые интервалы.
    pub fn advance_network(
        &mut self,
        dt_ms: f32,
        queued: usize,
        received: bool,
        finished: bool,
    ) -> f32 {
        let clock = self.network.get_or_insert_with(|| {
            // После Resync prev == curr. Первый интервал начинается с
            // текущего снимка, а не за тик до него.
            self.phase_ms = TICK_MS;
            NetworkClock {
                started: false,
                gap: 0.0,
                reserve: 0.0,
                hold: 0.0,
                speed: 1.0,
            }
        });
        let dt = dt_ms / TICK_MS;
        let ahead = queued as f32 + 1.0 - self.phase_ms / TICK_MS;
        if finished {
            self.phase_ms = (queued as f32 + 1.0) * TICK_MS;
            return ahead.max(0.0) * TICK_MS;
        }
        clock.started |= received || queued > 0;
        if dt == 0.0 || (!clock.started && dt < 2.0) {
            return 0.0;
        }
        // Отрицательный запас означает уже показанную часть будущего
        // отрезка. С приходом снимков она оплачивается раньше нового шага.
        // При двух и более тиках за кадр прежний запас помогает покрыть
        // повторный разрыв, пока поток исполняет пачки по 2–4 тика.
        let (base, brake, response) = if dt >= 2.0 {
            clock.gap += dt;
            clock.hold = (clock.hold - dt).max(0.0);
            if received {
                if clock.gap > 1.5 + dt {
                    clock.reserve = clock.reserve.max((clock.gap - 0.5).min(4.0));
                    clock.hold = 24.0;
                }
                clock.gap = 0.0;
            }
            if clock.hold == 0.0 {
                clock.reserve = (clock.reserve - dt / 20.0).max(0.0);
            }
            (1.0 + clock.reserve, -0.30, 3.0)
        } else {
            clock.gap = 0.0;
            clock.reserve = 0.0;
            clock.hold = 0.0;
            ((0.5 + 0.5 * dt).min(1.0), -0.38, 2.5)
        };
        let error = ahead - dt - base;
        let target = 1.0 + (error * 0.13).clamp(brake, 0.18);
        clock.speed += (target - clock.speed) * (dt / response).min(1.0);
        // На сетевом низком FPS кадр естественно вмещает три–четыре
        // интервала. Одиночный спайк свыше этого по-прежнему ограничен.
        let elapsed = if dt <= 4.0 { dt } else { 2.0 };
        let lead = if dt < 2.0 { MAX_WALK_LEAD } else { 0.0 };
        let step = (elapsed * clock.speed)
            .min(4.0)
            .max((queued.saturating_sub(NETWORK_BUFFER)) as f32)
            .min((ahead + lead).max(0.0));
        self.phase_ms += step * TICK_MS;
        step * TICK_MS
    }

    /// Вне подтверждённого отрезка остаётся только визуальный ход.
    pub fn walk_lead(&self) -> f32 {
        (self.phase_ms / TICK_MS - 1.0).max(0.0)
    }

    /// В сетевом Live на длинном кадре выдаём накопившиеся интервалы,
    /// сохраняя дробный остаток. Мягкий догон может взять ещё один
    /// готовый батч, но поступивший пакет не увеличивает предел в четыре.
    pub fn network_budget(&mut self, dt_ms: f32, queue: u64) -> u32 {
        debug_assert!((2.0 * TICK_MS..=4.0 * TICK_MS).contains(&dt_ms));
        self.accum_ms += dt_ms;
        let due = (self.accum_ms / TICK_MS) as u32;
        let count = (due + u32::from(queue > SOFT_LAG))
            .min(4)
            .min(queue.min(4) as u32);
        self.accum_ms = (self.accum_ms - count as f32 * TICK_MS).clamp(0.0, TICK_MS);
        count
    }

    /// Прошло `dt_ms`, в очереди `queue` готовых тиков — сколько исполнять.
    ///
    /// Кадровое время капает В ОБА накопителя; расходуются они врозь.
    pub fn budget(&mut self, dt_ms: f32, queue: u64) -> u32 {
        let dt = dt_ms.max(0.0);
        self.accum_ms += dt;
        if self.network.is_none() {
            let mut elapsed = dt.min(PHASE_CAP_MS);
            if let Some(reserve) = &mut self.solo_reserve_ms {
                let paid = elapsed.min(*reserve);
                *reserve -= paid;
                elapsed -= paid;
            }
            self.phase_ms += elapsed;
        }
        if queue == 0 {
            // Голод: исполнять нечего, alpha упирается в 1 (стоп-кадр).
            self.accum_ms = self.accum_ms.min(TICK_MS);
            return 0;
        }
        if self.accum_ms < TICK_MS {
            return 0;
        }
        self.accum_ms -= TICK_MS;
        // Спайк кадра не копит долг больше одного тика.
        self.accum_ms = self.accum_ms.min(TICK_MS);
        let want: u32 = if queue > SOFT_LAG { 2 } else { 1 };
        want.min(queue.min(u32::MAX as u64) as u32)
    }

    /// Пора ли шагнуть парой `prev`/`curr` интерполятора.
    ///
    /// `have_tick` — есть ли в буфере кадра непоказанный снимок. Есть — фаза
    /// платит тик и шаг разрешён; нет — шага нет, `alpha` держится на 1
    /// (стоп-кадр на `curr`).
    ///
    /// Опоздавший снимок фазу НЕ обнуляет: накопленное время дожидается его и
    /// тратится следующим кадром — иначе рендер систематически отставал бы от
    /// мира на задержку доставки, и буфер рос бы до клапана
    /// [`MAX_BUFFERED_TICKS`]. От бесконечного роста при настоящем голоде фазу
    /// держит потолок [`PHASE_CAP_MS`], применяемый после разбора снимков.
    /// Иначе при 1,4 тика за кадр срезается дробная фаза даже при полной
    /// очереди: картинка отстаёт, пока её резко не подвинет клапан буфера.
    pub fn render_step(&mut self, have_tick: bool) -> bool {
        if !have_tick {
            if self.network.is_none() {
                self.phase_ms = self.phase_ms.min(PHASE_CAP_MS);
            }
            return false;
        }
        if self.phase_ms < TICK_MS {
            return false;
        }
        self.phase_ms -= TICK_MS;
        true
    }

    /// Фаза интерполяции 0..1 между prev и curr тиками.
    pub fn alpha(&self) -> f32 {
        (self.phase_ms / TICK_MS).clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accumulates_to_one_tick() {
        let mut p = Pacer::new();
        assert_eq!(p.budget(20.0, 2), 0);
        assert_eq!(p.budget(20.0, 2), 0);
        assert_eq!(p.budget(20.0, 2), 1, "60 мс накоплено — пора тикать");
        // Фаза ещё не платила: снимок в пути, alpha прижата к 1.
        assert_eq!(p.alpha(), 1.0);
        assert!(p.render_step(true), "снимок доехал — шаг");
        let a = p.alpha();
        assert!((0.19..=0.21).contains(&a), "остаток 10 мс, alpha={a}");
    }

    /// Фаза не платит, пока снимок не доехал: без шага `alpha` стои́т на 1,
    /// и картинка НЕ откатывается назад — это и был баг «микрорывки».
    #[test]
    fn phase_waits_for_the_snapshot() {
        let mut p = Pacer::new();
        assert_eq!(p.budget(60.0, 2), 1, "бюджет уехал потоку");
        assert!(!p.render_step(false), "снимка ещё нет — шага нет");
        assert_eq!(p.alpha(), 1.0, "стоп-кадр на curr, а не откат к prev");
        assert_eq!(p.budget(16.0, 2), 0);
        assert!(p.render_step(true), "снимок доехал — теперь шаг");
        // Ожидание не потеряно: 60 + 16 − 50 = 26 мс.
        let a = p.alpha();
        assert!((0.51..=0.53).contains(&a), "фаза 26 мс, alpha={a}");
    }

    /// Модель настоящего кадрового цикла: 60 Гц, снимок доезжает СЛЕДУЮЩИМ
    /// кадром после заказа. Положение рендера (номер показанного тика плюс
    /// alpha) обязано только расти — ни одного отката.
    #[test]
    fn render_position_never_goes_back() {
        let mut p = Pacer::new();
        let mut inflight: u32 = 0; // заказано, но ещё не доехало
        let mut buffered: u32 = 0; // доехало, но ещё не показано
        let mut shown: i64 = 0;
        let mut prev_pos = f64::NEG_INFINITY;
        for _ in 0..600 {
            // Кадр: сперва доезжает заказанное в прошлом кадре.
            buffered += inflight;
            inflight = 0;
            inflight += p.budget(1000.0 / 60.0, 8);
            while p.render_step(buffered > 0) {
                buffered -= 1;
                shown += 1;
            }
            let pos = shown as f64 + p.alpha() as f64;
            assert!(
                pos >= prev_pos - 1e-6,
                "откат картинки: {prev_pos} -> {pos}"
            );
            prev_pos = pos;
        }
        // И мир не встал: за 10 секунд кадров показано около 200 тиков.
        assert!((195..=205).contains(&shown), "показано тиков: {shown}");
    }

    #[test]
    fn buffered_motion_keeps_fractional_phase_at_all_match_rates() {
        for fps in [20, 60, 189] {
            for rate in [14, 20, 28] {
                let mut p = Pacer::new();
                let mut shown = 0;
                let mut prev_pos = 0.0;
                let dt = 1000.0 / fps as f32 * rate as f32 / sim::TICK_RATE as f32;
                let mut min_speed = f32::INFINITY;
                let mut max_speed = 0.0_f32;
                let mut lag_sum = 0.0;
                for frame in 1..=600 {
                    // Два готовых снимка запаса, далее поступление с темпом
                    // хоста. Повторяем разбиение бюджета и клапан pump.
                    let head = frame * rate / fps + 2;
                    if rate > sim::TICK_RATE && dt > TICK_MS {
                        p.budget(TICK_MS, 3);
                        p.budget(dt - TICK_MS, 1);
                    } else {
                        p.budget(dt, 3);
                    }
                    while p.render_step(shown < head) {
                        shown += 1;
                    }
                    shown = shown.max(head.saturating_sub(MAX_BUFFERED_TICKS as u32));
                    let pos = shown as f32 + p.alpha();
                    if frame > 10 {
                        let speed = (pos - prev_pos) / (dt / TICK_MS);
                        min_speed = min_speed.min(speed);
                        max_speed = max_speed.max(speed);
                        lag_sum += head as f32 - pos + 1.0;
                    }
                    prev_pos = pos;
                }
                println!(
                    "{rate} Hz / {fps} FPS: speed {min_speed:.4}..{max_speed:.4}, lag {:.3} ticks",
                    lag_sum / 590.0
                );
                assert!(min_speed >= 0.999 && max_speed <= 1.001);
                assert!(lag_sum / 590.0 <= 3.01);
            }
        }
    }

    #[test]
    fn phase_survives_pause_and_rate_change_with_buffered_snapshots() {
        let mut p = Pacer::new();
        p.budget(TICK_MS, 3);
        p.budget(20.0, 2); // 28 Hz at 20 FPS
        assert!(p.render_step(true));
        let paused_alpha = p.alpha();
        assert!((paused_alpha - 0.4).abs() < 1e-6);
        for _ in 0..100 {
            assert_eq!(p.budget(0.0, 2), 0);
            assert!(!p.render_step(true));
            assert_eq!(p.alpha(), paused_alpha);
        }
        p.budget(35.0, 2); // resume at 14 Hz
        assert!(p.render_step(true));
        assert!(!p.render_step(true));
        assert!((p.alpha() - 0.1).abs() < 1e-6);
    }

    #[test]
    fn starvation_caps_phase_after_processing_available_snapshots() {
        let mut p = Pacer::new();
        for _ in 0..100 {
            p.budget(70.0, 0);
            assert!(!p.render_step(false));
            assert_eq!(p.alpha(), 1.0);
        }
        assert_eq!(p.phase_ms, PHASE_CAP_MS);
        p.budget(70.0, 2);
        assert!(p.render_step(true));
        assert!(p.render_step(true));
        assert!(!p.render_step(false));
        assert!((p.alpha() - 1.0).abs() < 1e-6);
    }

    #[test]
    fn soft_catchup_runs_two_when_queue_long() {
        let mut p = Pacer::new();
        assert_eq!(p.budget(50.0, SOFT_LAG + 1), 2, "очередь разрослась — ×2");
        assert_eq!(p.budget(50.0, SOFT_LAG), 1, "на пороге догона нет");
    }

    #[test]
    fn starvation_freezes_alpha_at_one() {
        let mut p = Pacer::new();
        assert_eq!(p.budget(500.0, 0), 0, "батчей нет — тиков нет");
        assert_eq!(p.alpha(), 1.0, "стоп-кадр на curr");
        assert!(!p.render_step(false), "показывать нечего");
        assert_eq!(p.alpha(), 1.0, "и после голода — всё ещё стоп-кадр");
        assert_eq!(p.budget(0.0, 1), 1, "батч пришёл — тик сразу");
    }

    #[test]
    fn frame_spike_debt_is_capped() {
        let mut p = Pacer::new();
        assert_eq!(p.budget(500.0, 2), 1, "спайк кадра не даёт залп тиков");
        assert_eq!(p.alpha(), 1.0);
        // Фаза после спайка тоже под потолком: два шага её выбирают досуха.
        assert!(p.render_step(true));
        assert!(p.render_step(true));
        assert!(!p.render_step(true), "потолок фазы — два тика");
        assert_eq!(p.budget(0.0, 1), 1, "остался долг ровно в один тик");
        assert_eq!(p.budget(0.0, 1), 0, "больше долга нет");
    }

    #[test]
    fn budget_never_exceeds_queue() {
        let mut p = Pacer::new();
        assert_eq!(p.budget(50.0, 5), 2, "догон капится очередью и двойкой");
        assert_eq!(p.budget(50.0, 1), 1);
    }

    #[test]
    fn reset_drops_accumulated_time() {
        let mut p = Pacer::new();
        assert_eq!(p.budget(40.0, 1), 0);
        p.reset();
        assert_eq!(p.alpha(), 0.0);
        assert!(!p.render_step(true), "после reset фазы нет");
        assert_eq!(p.budget(40.0, 1), 0, "после reset копим заново");
    }
}
