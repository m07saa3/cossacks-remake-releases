//! Зонд кадра: лог спайков и счётчики рендера (кирпичи N-P2 и N-P2b).
//!
//! Зачем. Headless-половина замеров (`perf-plan.md` §10) меряет ТИК, но
//! игрок видит КАДР, а тик стои́т прямо в его цепочке (`game::pump`). Пока
//! неизвестно, сколько кадр тратит на тик, а сколько на рендер, любая правка
//! клиента делается вслепую — правило фазы «сначала число».
//!
//! Что меряет. Кадры дольше порога печатаются строкой: полное время кадра,
//! сколько тиков мира исполнено в нём, попал ли в них тик со state-hash
//! (`net::HASH_PERIOD`), и разбивка по отрезкам цепочки систем партии.
//! На выходе — сводка: кадров, спайков, доли отрезков.
//!
//! Как включить (по умолчанию зонд выключен и не стоит ничего):
//!
//! ```text
//! CR_FRAME_SPIKES=33 cargo run -p client --release
//! ```
//!
//! Значение — порог в миллисекундах; `CR_FRAME_SPIKES=1` печатает всё.
//!
//! Рядом живут рычаги замера (умолчания — прежнее поведение):
//!
//! ```text
//! CR_SHADOW_MAP=4096   сторона карты теней солнца; 0 — тени выключить
//! CR_MSAA=4            сглаживание: 1 (выкл), 2, 4, 8
//! CR_VSYNC=0           перебить вертикальную синхронизацию из настроек
//! CR_PERF_SCENE=static фиксированная камера | pan — маршрут по тикам |
//!                      select — однократное выделение своих |
//!                      battle — центр поля с тика показа 1250. Включает
//!                      зонд (порог по умолчанию 25 мс) и CR_PERF_SUMMARY.
//!                      Только --host с CR_LOOPBACK_ONLY=1.
//! CR_RENDER_DIAG=1     разбивка проходов рендер-графа (таймстемпы GPU)
//! CR_ENV_HIDE=off      не снимать объекты окружения с чёрной сцены (как
//!                      оригинал); `flat3` — прежний общий порог в три тайла
//! CR_ENV_SHADOW=0      деревья, камни и декор не отбрасывают тень — верхняя
//!                      граница выигрыша от любого отсечения их теней (N-P28)
//! CR_PRESENT=mailbox   режим презентации: immediate | mailbox | fifo |
//!                      relaxed; без переменной — авто по `CR_VSYNC`/настройкам
//! CR_FRAME_LATENCY=1   кадров в полёте у свопчейна (умолчание wgpu — 2)
//! CR_WINDOW=borderless режим окна: window | borderless | fullscreen; без
//!                      переменной — вкладка «Видео» настроек (N-C20c)
//! ```
//!
//! Зачем рычаги переменными: доля MSAA и теней в кадре меряется сравнением
//! прогонов подряд, а пересборка между ними стоит дороже самого замера.
//!
//! Что печатает сводка. `КАДР` — интервал между стартами кадров (настоящий
//! fps), `главный мир` — работа цепочки партии, `вне его` — рендер-поток,
//! GPU и ожидание развёртки. Первая версия зонда этого не различала: она
//! печатала `1000/главный мир` как fps и рапортовала 199 там, где на экране
//! было 43 (разбор — `perf-plan.md` §10.6).
//!
//! Честная оговорка про отрезки. Цепочка партии `.chain()`, но рядом в том же
//! `Update` идут блоки меню, музыки и настроек, и планировщик Bevy вправе
//! исполнять их параллельно. Отрезок — это ВРЕМЯ МЕЖДУ границами систем
//! цепочки, то есть стенные часы кадра, а не чистое время системы. Для охоты
//! на спайк («кадр 200 мс — где?») этого достаточно; для точного профиля
//! системы нужен Tracy.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use bevy::app::{MainScheduleOrder, RunFixedMainLoop};
use bevy::ecs::schedule::ScheduleLabel;
use bevy::prelude::*;
use bevy::render::render_resource::{CachedPipelineState, PipelineCache};
use bevy::render::{Render, RenderApp};

mod bench;
mod edge;

/// Переменная окружения с порогом спайка в миллисекундах.
const ENV: &str = "CR_FRAME_SPIKES";
/// Как часто печатать сводку, кадров.
const SUMMARY_EVERY: u64 = 1000;

/// Один отрезок кадра.
#[derive(Clone, Copy)]
struct Seg {
    label: &'static str,
    ms: f32,
}

/// Накопитель зонда. Ресурс существует всегда; при `threshold_ms == 0`
/// все системы зонда — почти пустые (одно сравнение).
#[derive(Resource)]
pub struct FrameProbe {
    /// Порог печати, мс; 0 — зонд выключен.
    threshold_ms: f32,
    frame_start: Instant,
    last: Instant,
    segs: Vec<Seg>,
    /// Тиков мира исполнено в этом кадре (пишет `game::pump`).
    pub ticks: u32,
    /// Был ли среди них тик на границе state-hash (пишет `game::pump`).
    pub hash_tick: bool,
    /// Инстансов выгружено в рендер за кадр (пишет `render::upload_instances`).
    pub instances: u32,
    /// Разных мешей/материалов в выгрузке за кадр (там же).
    pub batches: u32,
    /// Юнитов на карте и из них тех, кто РИСУЕТСЯ в shadow map (пишет
    /// `scene::sync_unit_shadows`, кирпич N-P16). Второе число — цена
    /// теневого прохода в юнитах: остальные за кругом видимой земли и
    /// положить тень в кадр не могут.
    pub units: u32,
    pub unit_casters: u32,
    /// Пайплайнов ушло в компиляцию в этом кадре (N-P2b).
    pub pipelines: u32,
    /// Мс на ленивую сборку моделей зданий в этом кадре.
    building_ms: f32,
    /// Открыт ли кадр: `begin` отработал, отметки имеют смысл. На кадре
    /// перехода состояния (`begin` пропущен условием `in_state`) отметки и
    /// печать спайка молчат — иначе `end` считал бы кадр от чужого начала.
    open: bool,
    /// Начало ПРОШЛОГО кадра — из него считается настоящий интервал кадра
    /// (стенные часы между кадрами). Без него «avg» зонда врёт: он меряет
    /// только работу главного мира, а между `Last` и следующим `First` лежит
    /// ожидание рендер-потока и вертикальной синхронизации.
    prev_begin: Option<Instant>,
    /// Сумма интервалов кадра, мс — знаменатель настоящего fps.
    interval_ms: f64,
    /// Кадров, у которых интервал измерен (все, кроме первого).
    intervals: u64,
    /// ВСЕ интервалы кадра, мс — из них считаются p50, p95 и p99. Среднее одно
    /// врёт при сравнении прогонов: редкий 200-миллисекундный кадр загрузки
    /// двигает его сильнее, чем разница, которую меряют. Память — 4 байта на
    /// кадр, то есть меньше мегабайта за четыре минуты.
    samples: Vec<f32>,
    // ---- сводка за прогон ----
    frames: u64,
    ticks_total: u64,
    spikes: u64,
    worst_ms: f32,
    total_ms: f64,
    sum: Vec<(&'static str, f64)>,
    bench: Option<Box<bench::Bench>>,
}

impl Default for FrameProbe {
    fn default() -> Self {
        let threshold_ms = std::env::var(ENV)
            .ok()
            .and_then(|v| v.trim().parse::<f32>().ok())
            .filter(|v| *v > 0.0)
            .unwrap_or(0.0);
        PROBE_ON.store(threshold_ms > 0.0, Ordering::Relaxed);
        let now = Instant::now();
        FrameProbe {
            threshold_ms,
            frame_start: now,
            last: now,
            segs: Vec::new(),
            ticks: 0,
            hash_tick: false,
            instances: 0,
            batches: 0,
            units: 0,
            unit_casters: 0,
            pipelines: 0,
            building_ms: 0.0,
            frames: 0,
            ticks_total: 0,
            open: false,
            prev_begin: None,
            interval_ms: 0.0,
            intervals: 0,
            samples: Vec::new(),
            spikes: 0,
            worst_ms: 0.0,
            total_ms: 0.0,
            sum: Vec::new(),
            bench: None,
        }
    }
}

impl FrameProbe {
    /// Включён ли зонд — проверяют писатели счётчиков, чтобы не считать зря.
    #[inline]
    pub fn on(&self) -> bool {
        self.threshold_ms > 0.0
    }

    /// Отметка ВНУТРИ системы: время с прошлой отметки уходит под `label`.
    /// Тем же счётом, что и границы систем, поэтому отрезки складываются в
    /// кадр без зазора. Нужна там, где одна система делает разное — как
    /// `game::pump`: сеть, шаг мира, снимки интерполятора, звук.
    pub fn split(&mut self, label: &'static str) {
        if !self.on() {
            return;
        }
        let now = Instant::now();
        let ms = now.duration_since(self.last).as_secs_f32() * 1000.0;
        self.last = now;
        match self.segs.iter_mut().find(|s| s.label == label) {
            // Внутри тикового цикла отметка срабатывает по разу на тик —
            // складываем, иначе кадр с двумя тиками дал бы две строки.
            Some(seg) => seg.ms += ms,
            None => self.segs.push(Seg { label, ms }),
        }
    }

    /// Отметка на стыке РАСПИСАНИЙ Bevy: работает только внутри открытого
    /// кадра партии (вне партии `begin` не запускался).
    fn split_stage(&mut self, label: &'static str) {
        if self.open {
            self.split(label);
        }
    }
}

/// Начало кадра партии — первой системой цепочки.
pub fn begin(mut p: ResMut<FrameProbe>, counter: Option<Res<PipelineCounter>>) {
    if !p.on() {
        return;
    }
    // Счётчик рендер-мира снимается и обнуляется на границе кадра: то, что
    // накопилось, скомпилировалось в прошлом кадре — в том, чей спайк печатаем.
    let compiled = counter.map_or(0, |c| c.0.swap(0, Ordering::Relaxed));
    let now = Instant::now();
    if let Some(prev) = p.prev_begin {
        let iv = now.duration_since(prev).as_secs_f32() * 1000.0;
        p.interval_ms += f64::from(iv);
        p.intervals += 1;
        p.samples.push(iv);
    }
    p.prev_begin = Some(now);
    p.frame_start = now;
    p.last = now;
    p.open = true;
    p.segs.clear();
    p.ticks = 0;
    p.hash_tick = false;
    p.instances = 0;
    p.batches = 0;
    p.units = 0;
    p.unit_casters = 0;
    p.pipelines = compiled;
    BUILDING_NS.store(0, Ordering::Relaxed);
    ENV_SPAWNS.store(0, Ordering::Relaxed);
    // Доли, накопленные ВНЕ считаемых кадров, выбрасываются здесь, а не
    // переезжают в первый кадр партии. В меню `end` не исполняется вовсе
    // (цепочка под `in_state(Game)`), а `span` в системах меню стои́т —
    // музыка, звук, настройки, виджеты. Без этой строки чтение `bat1.ogg`,
    // случившееся в МЕНЮ, печаталось бы как доля ПЕРВОГО кадра матча, то
    // есть ложно обвиняло бы ровно тот кусок, который снял N-P25.
    CHARGES.lock().unwrap_or_else(|e| e.into_inner()).clear();
    p.building_ms = 0.0;
}

/// Отметки границ отрезков — по ОТДЕЛЬНОЙ функции на каждую.
///
/// Почему не одно замыкание с параметром: у всех замыканий, порождённых одной
/// функцией, ОДИН тип, а Bevy опознаёт систему по типу. Цепочка из десятка
/// таких отметок теряет порядок (наблюдалось: три отметки уезжали ЗА `end`,
/// и их отрезки пропадали из сводки). Отдельные `fn` — отдельные типы.
macro_rules! marks {
    ($($name:ident => $label:literal),* $(,)?) => {
        $(
            #[doc = concat!("Граница отрезка «", $label, "».")]
            pub fn $name(mut p: ResMut<FrameProbe>) {
                p.split($label);
            }
        )*
    };
}

marks! {
    mark_update_head => "Update: до цепочки",
    mark_input => "ввод",
    mark_pump => "pump: хвост",
    mark_fow => "fow",
    mark_field => "поле: ландшафт",
    mark_vat => "vat: сборка ассетов",
    mark_camera => "камера+поле",
    mark_units => "sync_units",
    mark_buildings => "здания",
    mark_env => "деревья и камни",
    mark_scene => "сцена+инстансы",
    mark_minimap => "миникарта",
    mark_hud => "hud+лента",
}

/// Разделители РАСПИСАНИЙ Bevy внутри кадра (N-P25).
///
/// Зачем. Отрезок «ввод» — это окно от `begin` (в `First`) до `mark_input`, и
/// в него целиком попадают `PreUpdate`, `StateTransition` и
/// `RunFixedMainLoop` со всеми внутренними системами Bevy. Пока в окне одна
/// граница, спайк вида «ввод 61 мс» не отличает нашу систему от чужой. Каждый
/// разделитель — расписание из одной отметки, вставленное в
/// `MainScheduleOrder` сразу за нужным; ставятся только при включённом зонде,
/// поэтому обычному прогону они не стоят ничего.
macro_rules! stages {
    ($($label:ident / $sys:ident => $name:literal),* $(,)?) => {
        $(
            #[doc = concat!("Разделитель после расписания «", $name, "».")]
            #[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
            struct $label;

            #[doc = concat!("Граница отрезка «", $name, "».")]
            fn $sys(mut p: ResMut<FrameProbe>) {
                p.split_stage($name);
            }
        )*
    };
}

stages! {
    AfterFirst / stage_first => "First",
    AfterPreUpdate / stage_preupdate => "PreUpdate",
    AfterStateTransition / stage_state => "StateTransition",
    AfterFixed / stage_fixed => "FixedLoop",
}

/// Конец кадра партии — последней системой цепочки: печать спайка и сводка.
pub fn end(mut p: ResMut<FrameProbe>) {
    // `open` — не украшение: на кадре входа в партию `begin` не запускался
    // (в `First` состояние ещё Menu), и кадр считался бы от начала прошлого.
    if !p.on() || !p.open {
        return;
    }
    p.open = false;
    let now = Instant::now();
    p.building_ms = BUILDING_NS.load(Ordering::Relaxed) as f32 / 1.0e6;
    let bms = p.building_ms;
    if bms > 0.0 {
        // Не отрезок, а вложенная доля: она уже посчитана внутри отрезка
        // «сцена+здания+инстансы», поэтому в сумму отрезков не идёт.
        match p.sum.iter_mut().find(|e| e.0 == "  из них модели зданий") {
            Some(e) => e.1 += f64::from(bms),
            None => p.sum.push(("  из них модели зданий", f64::from(bms))),
        }
    }
    // Вложенные доли: в сумму отрезков не идут, печатаются с отступом.
    // Заодно копим крупные доли ЭТОГО кадра — без них строка спайка называет
    // отрезок («сцена+инстансы 63.5»), но не работу внутри него.
    let mut charges_now: Vec<(&'static str, f64)> = Vec::new();
    {
        let mut g = CHARGES.lock().unwrap_or_else(|e| e.into_inner());
        for (label, ns) in g.drain(..) {
            let ms = ns as f64 / 1.0e6;
            if ms >= 0.5 {
                charges_now.push((label.trim_start(), ms));
            }
            match p.sum.iter_mut().find(|e| e.0 == label) {
                Some(e) => e.1 += ms,
                None => p.sum.push((label, ms)),
            }
        }
    }
    charges_now.sort_by(|a, b| b.1.total_cmp(&a.1));
    let tail = now.duration_since(p.last).as_secs_f32() * 1000.0;
    p.segs.push(Seg {
        label: "прочее",
        ms: tail,
    });
    let total = now.duration_since(p.frame_start).as_secs_f32() * 1000.0;
    p.frames += 1;
    p.ticks_total += u64::from(p.ticks);
    p.total_ms += f64::from(total);
    if total > p.worst_ms {
        p.worst_ms = total;
    }
    let segs: Vec<Seg> = p.segs.clone();
    for s in &segs {
        match p.sum.iter_mut().find(|e| e.0 == s.label) {
            Some(e) => e.1 += f64::from(s.ms),
            None => p.sum.push((s.label, f64::from(s.ms))),
        }
    }
    // Сводка раз в тысячу кадров: без неё видно только хвост распределения,
    // а «сколько кадр стоит вообще» — главное число кирпича.
    if p.frames.is_multiple_of(SUMMARY_EVERY) {
        summary(&p);
    }
    if total < p.threshold_ms {
        return;
    }
    p.spikes += 1;
    // Печатаем только заметные отрезки: спайк — это один-два виновника,
    // остальные строки только прячут его.
    let mut worst: Vec<&Seg> = segs.iter().filter(|s| s.ms >= 0.5).collect();
    worst.sort_by(|a, b| b.ms.total_cmp(&a.ms));
    let parts: Vec<String> = worst
        .iter()
        .take(6)
        .map(|s| format!("{} {:.1}", s.label, s.ms))
        .collect();
    // Сумма долей рядом со списком (N-P25): она отвечает на вопрос «работа
    // отрезка размечена или нет». Отрезок 61 мс при сумме долей 2 мс — это
    // не наша система, а планировщик, сброс команд или соседний поток.
    let covered: f64 = charges_now.iter().map(|(_, ms)| *ms).sum();
    let inner: Vec<String> = charges_now
        .iter()
        .take(6)
        .map(|(l, ms)| format!("{l} {ms:.1}"))
        .collect();
    // Сумма печатается ТОЛЬКО когда доли есть: на пустом списке в логе
    // выходило «сумма -0.0» и читалось как опечатка.
    let inner = if inner.is_empty() {
        ":".to_string()
    } else {
        format!(" (сумма {covered:.1}): {}", inner.join(", "))
    };
    info!(
        "спайк кадра {:.1} мс: тиков {}{} | инстансов {} батчей {} пайплайнов {} | юнитов {} из них с тенью {} | модели зданий {:.1} | новых деревьев {} | {} | внутри{}",
        total,
        p.ticks,
        if p.hash_tick { " (+hash)" } else { "" },
        p.instances,
        p.batches,
        p.pipelines,
        p.units,
        p.unit_casters,
        bms,
        ENV_SPAWNS.load(Ordering::Relaxed),
        parts.join(", "),
        inner
    );
}

/// Медиана и 95-й процентиль интервала кадра, мс.
///
/// Сравнение прогонов идёт по НИМ, а не по среднему: среднее тащит за собой
/// кадры загрузки ассетов (сотни миллисекунд), и разница в полмиллисекунды в
/// нём тонет. p50 — «как играется обычно», p95 — «как дёргается».
fn interval_stats(samples: &[f32]) -> ([f32; 3], [usize; 3]) {
    if samples.is_empty() {
        return ([0.0; 3], [0; 3]);
    }
    let mut v = samples.to_vec();
    v.sort_by(f32::total_cmp);
    let at = |q: f32| {
        let i = ((v.len() - 1) as f32 * q).round() as usize;
        v[i.min(v.len() - 1)]
    };
    let above = |ms| v.len() - v.partition_point(|&sample| sample <= ms);
    (
        [at(0.5), at(0.95), at(0.99)],
        [above(25.0), above(33.0), above(50.0)],
    )
}

/// Печать накопленного: кадры, спайки, доли отрезков.
fn summary(p: &FrameProbe) {
    let frames = p.frames;
    if frames == 0 {
        return;
    }
    let avg = p.total_ms / frames as f64;
    // Настоящий кадр — интервал между стартами кадров; работа главного мира
    // это лишь его часть, остальное — рендер-поток, GPU и вертикальная
    // синхронизация. Разницу печатаем отдельной строкой: без неё сводка
    // рапортует «199 fps» там, где на экране 43.
    let iv = if p.intervals > 0 {
        p.interval_ms / p.intervals as f64
    } else {
        avg
    };
    let ([p50, p95, p99], [over25, over33, over50]) = interval_stats(&p.samples);
    if let Some(bench) = &p.bench {
        bench.summary(p, iv, p95, p99);
    }
    info!(
        "зонд кадра: кадров {frames}, тиков {}, спайков {} (порог {:.0} мс), КАДР {iv:.2} мс ({:.0} fps), p50 {p50:.2} мс, p95 {p95:.2} мс, p99 {p99:.2} мс, интервалы {} (>25 {over25}, >33 {over33}, >50 {over50}), главный мир {avg:.2} мс, вне его {:.2} мс, худший {:.1} мс",
        p.ticks_total,
        p.spikes,
        p.threshold_ms,
        1000.0 / iv.max(1e-9),
        p.samples.len(),
        (iv - avg).max(0.0),
        p.worst_ms
    );
    let mut sum = p.sum.clone();
    sum.sort_by(|a, b| b.1.total_cmp(&a.1));
    let ticks = p.ticks_total.max(1) as f64;
    // Сначала отрезки кадра (складываются в 100 %), потом вложенные доли —
    // у них метка начинается с двух пробелов.
    sum.sort_by_key(|e| e.0.starts_with(' '));
    for (label, ms) in sum {
        info!(
            "  {label:<20} {:.3} мс/кадр  {:.1}%  ({:.2} мс/тик)",
            ms / frames as f64,
            100.0 * ms / p.total_ms.max(1e-9),
            ms / ticks
        );
    }
}

impl FrameProbe {
    /// Обнулить накопленное за прогон. Границы кадра (`open`, `prev_begin`)
    /// не трогает — их закрывает тот, кто знает, кончилась ли партия.
    fn clear(&mut self) {
        self.frames = 0;
        self.ticks_total = 0;
        self.spikes = 0;
        self.worst_ms = 0.0;
        self.total_ms = 0.0;
        self.interval_ms = 0.0;
        self.intervals = 0;
        self.samples.clear();
        self.sum.clear();
    }
}

/// Сводка за прогон — по выходу из партии; накопленное обнуляется.
pub fn report(mut p: ResMut<FrameProbe>) {
    if !p.on() {
        return;
    }
    summary(&p);
    if let Some(bench) = &mut p.bench {
        bench.reset();
    }
    p.clear();
    p.prev_begin = None;
    // Партия кончилась — кадр закрыт. Иначе `split_stage` продолжал бы резать
    // закрытый кадр в меню вопреки собственному doc-комментарию.
    p.open = false;
}

/// Счёт заново с первого игрового кадра — в момент, когда снят экран
/// загрузки. Без этого сводки стенда считают и заставку: на Vulkan это
/// ~1000 кадров по 8 мс, на DX12 ~2000, и «DX12 идёт по 8 мс» (§10.11,
/// 2026-08-29) оказалось экраном загрузки, а не игрой. Сводка
/// «кадров 1000» теперь значит 1000 кадров ПАРТИИ.
pub fn restart(
    mut p: ResMut<FrameProbe>,
    loading: Res<crate::loading::LoadingRes>,
    mut was_shown: Local<bool>,
) {
    let shown = loading.shown;
    let dropped = *was_shown && !shown;
    *was_shown = shown;
    if !dropped || !p.on() {
        return;
    }
    info!(
        "зонд кадра: экран загрузки снят после {} кадров ({:.1} с) — счёт заново",
        p.frames,
        p.interval_ms / 1000.0
    );
    p.clear();
    // В кадре снятия заставки ещё шла загрузка. Стенд начинает серию
    // со следующего First, без интервала от последнего загрузочного кадра.
    if p.bench.is_some() {
        p.open = false;
        p.prev_begin = None;
    }
}

/// Именованные ВЛОЖЕННЫЕ доли: сколько кадр простоял внутри названного
/// куска работы. От отрезков цепочки отличаются тем, что лежат ВНУТРИ
/// отрезка и в сумму кадра не идут — иначе кадр посчитался бы дважды.
///
/// ОГОВОРКА, без которой «сумма долей против отрезка» врёт. С тех пор как
/// разбор ассетов уехал вне потока кадра (N-P18, N-P20, N-P21, N-P25), доля
/// может начисляться ИЗ ПОТОКА ЗАДАЧИ — `Span::drop` срабатывает там, где
/// кончился кусок, а не там, где идёт кадр. Такая доля попадает в тот кадр,
/// который в этот момент шёл, внутри его отрезков НЕ лежит, и сумма долей
/// тогда вправе превысить длину кадра. Признак «сумма сошлась с отрезком =
/// виновник наш» действует только для долей, начисленных в потоке кадра.
///
/// Мьютекс, а не атомики: метки заводятся по месту вызова, а вызовов —
/// единицы за кадр (это крупные куски вроде «декод dds» или «меш земли»),
/// поэтому цена блокировки теряется на их фоне.
static CHARGES: std::sync::Mutex<Vec<(&'static str, u64)>> = std::sync::Mutex::new(Vec::new());
/// Зеркало порога для писателей, у которых нет доступа к ресурсу.
static PROBE_ON: AtomicBool = AtomicBool::new(false);

/// Включён ли зонд — для кода в глубине, куда ресурс не протянуть.
#[inline]
pub fn on() -> bool {
    PROBE_ON.load(Ordering::Relaxed)
}

/// Записать вложенную долю под меткой.
pub fn charge(label: &'static str, d: std::time::Duration) {
    if !on() {
        return;
    }
    let ns = d.as_nanos() as u64;
    let mut g = CHARGES.lock().unwrap_or_else(|e| e.into_inner());
    match g.iter_mut().find(|e| e.0 == label) {
        Some(e) => e.1 += ns,
        None => g.push((label, ns)),
    }
}

/// Замер куска работы по области видимости: `let _s = perfprobe::span("метка");`.
pub struct Span(&'static str, Option<Instant>);

impl Span {
    /// Начать замер под меткой. При выключенном зонде часы вообще не
    /// спрашиваются: разметка стои́т ровно одну атомарную загрузку, и её не
    /// приходится экономить (N-P25 добавил больше трёх десятков меток).
    #[inline]
    pub fn new(label: &'static str) -> Span {
        Span(label, on().then(Instant::now))
    }
}

impl Drop for Span {
    fn drop(&mut self) {
        if let Some(t0) = self.1 {
            charge(self.0, t0.elapsed());
        }
    }
}

/// Начать замер куска работы; результат держать в переменной до конца куска.
#[inline]
pub fn span(label: &'static str) -> Span {
    Span::new(label)
}

/// Наносекунды, потраченные за кадр на ленивую загрузку моделей зданий.
///
/// Отдельным счётчиком, а не отрезком цепочки: `buildings::mesh::model`
/// вызывается из глубины систем синхронизации, куда ресурс зонда не
/// протянуть, а знать цену «первое появление класса здания» надо — это
/// жалоба владельца про фриз на команде «строить».
static BUILDING_NS: AtomicU64 = AtomicU64::new(0);

/// Сколько сущностей окружения (деревья, камни, залежи) создано за кадр.
static ENV_SPAWNS: AtomicU64 = AtomicU64::new(0);

/// Отметить создание сущности окружения (вызывается из `envnodes`).
pub fn charge_env_spawn() {
    ENV_SPAWNS.fetch_add(1, Ordering::Relaxed);
}

/// Записать время сборки модели здания (вызывается из `buildings::mesh`).
pub fn charge_building(d: std::time::Duration) {
    BUILDING_NS.fetch_add(d.as_nanos() as u64, Ordering::Relaxed);
}

/// Сторона карты теней солнца, текселей.
///
/// Было 4096 — выбрано под «RTX-класс GPU тянет с запасом». Целевое железо
/// оказалось встроенной Radeon (`perf-plan.md` §10.6), и на ней вторая
/// карта 4096² стоит 2.7 мс кадра. Решение владельца 2026-08-26 — 2048;
/// 2026-08-29 — 1024 (профиль владельца в оригинале, список
/// 1024/2048/4096 — `config.res:374`), и на стенде §10.11 карта 1024²
/// была дешевле 2048² на 0.7 мс кадра при ДВУХ каскадах 4096-мерного
/// объёма.
///
/// Решение владельца 2026-09-05 (кирпич N-C75) — снова **2048**: столько
/// стои́т в дефолтном профиле самого оригинала и в его пресете High
/// (`config.res:374`, `:47`), то есть это «как оригинал», а не улучшение.
/// Каскад теперь один и подогнан под видимую землю (`scene::shadow_volume`),
/// так что вторая карта не рисуется вовсе, а тексель вдвое мельче — это
/// половина ремонта формы и дрожания тени.
static SHADOW_MAP_SIZE: AtomicU32 = AtomicU32::new(2048);

/// Снимок профиля при запуске. Material::specialize в рендер-мире
/// получает ключ материала без доступа к ресурсам главного мира.
pub fn configure_shadow_map(profile_texels: u32) {
    let override_value = std::env::var("CR_SHADOW_MAP").ok();
    let size = resolve_shadow_map_size(profile_texels, override_value.as_deref());
    SHADOW_MAP_SIZE.store(size, Ordering::Relaxed);
}

fn resolve_shadow_map_size(profile_texels: u32, override_value: Option<&str>) -> u32 {
    override_value
        .and_then(|v| v.trim().parse::<u32>().ok())
        .unwrap_or(profile_texels)
}

/// Кратность сглаживания. Умолчание Bevy — 4; никто его под это железо не
/// выбирал, а стоит оно 4.2 мс кадра. У ОРИГИНАЛА сглаживания нет вовсе
/// (2D-спрайты), так что по сходству с игрой отключение — не потеря.
/// Решение владельца 2026-08-26.
const MSAA_DEFAULT: u32 = 1;

/// Сторона карты теней солнца; `CR_SHADOW_MAP=0` гасит тени вовсе.
///
/// Переменная окружения переопределяет профиль для замеров.
pub fn shadow_map_size() -> u32 {
    SHADOW_MAP_SIZE.load(Ordering::Relaxed)
}

#[test]
fn shadow_map_startup_uses_profile_unless_overridden() {
    assert_eq!(resolve_shadow_map_size(1024, None), 1024);
    assert_eq!(resolve_shadow_map_size(2048, None), 2048);
    assert_eq!(resolve_shadow_map_size(4096, Some("invalid")), 4096);
    assert_eq!(resolve_shadow_map_size(1024, Some(" 4096 ")), 4096);
    assert_eq!(resolve_shadow_map_size(2048, Some("0")), 0);
}

/// Кратность сглаживания: `CR_MSAA` — 1 (выкл), 2, 4, 8.
pub fn msaa_samples() -> u32 {
    std::env::var("CR_MSAA")
        .ok()
        .and_then(|v| v.trim().parse::<u32>().ok())
        .unwrap_or(MSAA_DEFAULT)
}

/// Рычаг замера теней окружения: `CR_ENV_SHADOW=0` — деревья, камни и декор
/// не отбрасывают тень (кирпич N-P28: «сначала замер»). Разница двух
/// прогонов — верхняя граница того, что вообще можно выиграть отсечением
/// теней окружения или их запеканием; юниты и здания тень отбрасывают всегда.
pub fn env_shadows() -> bool {
    std::env::var("CR_ENV_SHADOW")
        .map(|v| v.trim() != "0")
        .unwrap_or(true)
}

/// Рычаг замера подгонки теневого объёма: `CR_SHADOW_FIT=0` возвращает
/// прежний объём — от носа камеры до края видимой земли на ПОТОЛКЕ зума, как
/// он считался до кирпича N-C75 (`scene::shadow_volume`).
///
/// Зачем рычаг, а не «померить на прошлой сборке»: форма тени, её дрожание и
/// цена кадра меряются сравнением двух прогонов подряд, а пересборка между
/// ними стоит дороже самого замера и меняет заодно всё остальное. Разница
/// двух прогонов — цена подгонки: мировой размер тексела карты теней падает
/// втрое, и вместе с ним ширина полутени земли (`диаметр/256` тайла).
pub fn shadow_volume_fit() -> bool {
    std::env::var("CR_SHADOW_FIT")
        .map(|v| v.trim() != "0")
        .unwrap_or(true)
}

/// Рычаг замера вертикальной синхронизации: `CR_VSYNC=0`/`=1` перебивает
/// `default` (вкладка «Видео» настроек, `settings::VideoOptions::vsync`,
/// N-C20c) — без переменной берётся он.
///
/// Без явного рычага замер кадра упирается в частоту экрана и headroom не
/// виден: 17 мс с включённой синхронизацией — это «успели», а не «столько
/// стоит».
fn vsync_override() -> Option<bool> {
    std::env::var("CR_VSYNC").ok().map(|v| v.trim() != "0")
}

/// Режим презентации окна: `CR_PRESENT=immediate|mailbox|fifo|relaxed`
/// прямо, иначе `CR_VSYNC` или `default_vsync` (`AutoVsync`/`AutoNoVsync`).
///
/// Зачем: на Vulkan-драйвере встроенной Radeon 2020 года кадр стенда §10.11
/// стои́т 25 мс при сумме GPU-проходов в 14, и одна из гипотез — ожидание
/// свопчейна в авто-режиме; проверяется двумя прогонами без пересборки.
pub fn present_mode(default_vsync: bool) -> bevy::window::PresentMode {
    present_override().unwrap_or(auto_present(default_vsync))
}

pub fn auto_present(vsync: bool) -> bevy::window::PresentMode {
    if vsync {
        bevy::window::PresentMode::AutoVsync
    } else {
        bevy::window::PresentMode::AutoNoVsync
    }
}

fn present_override() -> Option<bevy::window::PresentMode> {
    use bevy::window::PresentMode;
    match std::env::var("CR_PRESENT")
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "immediate" => Some(PresentMode::Immediate),
        "mailbox" => Some(PresentMode::Mailbox),
        "fifo" => Some(PresentMode::Fifo),
        "relaxed" => Some(PresentMode::FifoRelaxed),
        _ => vsync_override().map(auto_present),
    }
}

/// Режим окна: `CR_WINDOW=window|borderless|fullscreen` перебивает `default`
/// (вкладка «Видео» настроек, `settings::VideoOptions::display_mode`,
/// N-C20c) — без переменной берётся он.
///
/// Зачем: трасса §10.12 показала, что драйвер блокирует презентацию до
/// конца GPU-работы; в оконном режиме презентация идёт через композитор
/// DWM, и сравнение с полноэкранной говорит, чей это блок.
pub fn window_mode(default: bevy::window::WindowMode) -> bevy::window::WindowMode {
    display_override().map_or(default, |mode| mode.window_mode())
}

fn display_override() -> Option<crate::settings::DisplayMode> {
    use crate::settings::DisplayMode;
    match std::env::var("CR_WINDOW")
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "window" => Some(DisplayMode::Window),
        "borderless" => Some(DisplayMode::WindowedFullscreen),
        "fullscreen" => Some(DisplayMode::Fullscreen),
        _ => None,
    }
}

/// Для settings::apply_video читаем окружение один раз при старте.
#[derive(Resource)]
pub struct VideoOverrides {
    pub display: Option<crate::settings::DisplayMode>,
    pub present: Option<bevy::window::PresentMode>,
}

/// Кадров в полёте у свопчейна: `CR_FRAME_LATENCY=n`; без переменной —
/// умолчание wgpu (`None` → 2).
pub fn frame_latency() -> Option<std::num::NonZero<u32>> {
    std::env::var("CR_FRAME_LATENCY")
        .ok()
        .and_then(|v| v.trim().parse::<u32>().ok())
        .and_then(std::num::NonZero::new)
}

/// Счётчик скомпилированных пайплайнов, общий у главного мира и рендер-мира
/// (`RenderApp` — отдельный `World`, обычный ресурс между ними не ходит).
#[derive(Resource, Clone, Default)]
pub struct PipelineCounter(Arc<AtomicU32>);

/// Поставить зонд: ресурс в главном мире и, если зонд включён, счётчик
/// пайплайнов в рендер-мире. Вызывается один раз при сборке приложения.
pub fn install(app: &mut App) {
    let video = VideoOverrides {
        display: display_override(),
        present: present_override(),
    };
    if video.display.is_some() || video.present.is_some() {
        app.insert_resource(video);
    }
    app.init_resource::<FrameProbe>();
    edge::install(app);
    if let Ok(scene) = std::env::var("CR_PERF_SCENE") {
        if std::env::var("CR_LOOPBACK_ONLY").as_deref() == Ok("1")
            && crate::parse_args(std::env::args().skip(1)).is_ok_and(|a| a.host && !a.editor)
        {
            bench::install(app, &scene);
        } else {
            warn!("CR_PERF_SCENE проигнорирован: нужен --host с CR_LOOPBACK_ONLY=1");
        }
    }
    if !app.world().resource::<FrameProbe>().on() {
        return;
    }
    // Разделители расписаний (N-P25): без них весь префикс кадра до приказов
    // — одна строка «ввод», в которой не видно, наша это работа или Bevy.
    app.add_systems(AfterFirst, stage_first)
        .add_systems(AfterPreUpdate, stage_preupdate)
        .add_systems(AfterStateTransition, stage_state)
        .add_systems(AfterFixed, stage_fixed);
    {
        let mut order = app.world_mut().resource_mut::<MainScheduleOrder>();
        // Через `insert_stage`, а не напрямую: `insert_after` ПАНИКУЕТ на
        // отсутствующем расписании, а `StateTransition` кладёт `StatesPlugin`,
        // которого в облегчённом приложении может не быть.
        insert_stage(&mut order, First, AfterFirst);
        insert_stage(&mut order, PreUpdate, AfterPreUpdate);
        insert_stage(&mut order, StateTransition, AfterStateTransition);
        insert_stage(&mut order, RunFixedMainLoop, AfterFixed);
    }
    // Разбивка ВНЕ главного мира (проходы рендер-графа): без неё видно только
    // «вне его 17 мс», а куда именно — нет. Отдельным рычагом, потому что
    // таймстемпы GPU сами по себе стоят кадру.
    if std::env::var("CR_RENDER_DIAG").is_ok_and(|v| v.trim() != "0") {
        app.add_plugins(bevy::render::diagnostic::RenderDiagnosticsPlugin);
        app.add_systems(Last, render_diag.after(end).run_if(diag_tick));
    }
    let counter = PipelineCounter::default();
    app.insert_resource(counter.clone());
    if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
        render_app.insert_resource(counter);
        render_app.add_systems(Render, count_pipelines);
    }
}

/// Вставить разделитель `stage` сразу за расписанием `after`, если оно есть.
///
/// Метку `after` в `insert_after` передаём ИСХОДНУЮ, а не интернированную:
/// внутри Bevy сравнивает `dyn ScheduleLabel` через `DynEq`, то есть по
/// приведению к конкретному типу, и `Interned<dyn ScheduleLabel>` там не
/// совпадает ни с чем (проверено тестом `stage_marks_cut_the_frame_in_schedule_order`).
fn insert_stage(
    order: &mut MainScheduleOrder,
    after: impl ScheduleLabel,
    stage: impl ScheduleLabel,
) {
    if order.labels.contains(&after.intern()) {
        order.insert_after(after, stage);
    }
}

/// Раз в [`SUMMARY_EVERY`] кадров печатаем накопленные диагностики рендера.
fn diag_tick(p: Res<FrameProbe>) -> bool {
    p.frames > 0 && p.frames.is_multiple_of(SUMMARY_EVERY)
}

/// Проходы рендер-графа: среднее по каждому измерению `DiagnosticsStore`.
fn render_diag(store: Res<bevy::diagnostic::DiagnosticsStore>, p: Res<FrameProbe>) {
    let mut rows: Vec<(String, f64)> = Vec::new();
    for d in store.iter() {
        if let Some(avg) = d.average() {
            if avg > 0.0 {
                rows.push((d.path().to_string(), avg));
            }
        }
    }
    rows.sort_by(|a, b| b.1.total_cmp(&a.1));
    info!("рендер-граф — время (среднее, мс):");
    for (path, avg) in rows.iter().filter(|(p, _)| p.contains("elapsed")) {
        info!("  {path:<56} {avg:.3}");
    }
    info!("рендер-граф — счётчики (среднее за кадр):");
    for (path, avg) in rows.iter().filter(|(p, _)| !p.contains("elapsed")).take(14) {
        info!("  {path:<56} {avg:.0}");
    }
    if let Some(bench) = &p.bench {
        // Последняя скользящая выборка GPU. Завершающий маркер позволяет
        // стенду дождаться обеих групп строк, даже если кадр был медленным.
        let pass = |name: &str| {
            rows.iter()
                .find(|(path, _)| path == name)
                .map_or(0.0, |(_, ms)| *ms)
        };
        let marker = if bench.is_battle() {
            "CR_BATTLE_GPU"
        } else {
            "CR_SERIES_GPU"
        };
        info!(
            "{marker} frames={} opaque_ms={:.6} transparent_ms={:.6}",
            p.frames,
            pass("render/main_opaque_pass_3d/elapsed_gpu"),
            pass("render/main_transparent_pass_3d/elapsed_gpu")
        );
    }
}

/// Сколько пайплайнов ДОКОМПИЛИРОВАЛОСЬ с прошлого кадра рендера (Г20/Г21:
/// «фриз при первом появлении класса на экране»). Живёт в рендер-мире.
fn count_pipelines(cache: Res<PipelineCache>, counter: Res<PipelineCounter>, mut last: Local<u32>) {
    let ready = cache
        .pipelines()
        .filter(|p| matches!(p.state, CachedPipelineState::Ok(_)))
        .count() as u32;
    let grown = ready.saturating_sub(*last);
    *last = ready;
    if grown > 0 {
        counter.0.fetch_add(grown, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interval_stats_count_strict_exceedances_and_rare_stalls() {
        assert_eq!(interval_stats(&[]), ([0.0; 3], [0; 3]));
        assert_eq!(interval_stats(&[33.0]), ([33.0; 3], [1, 0, 0]));
        let samples: Vec<_> = (0..=100).rev().map(|n| n as f32).collect();
        assert_eq!(interval_stats(&samples), ([50.0, 95.0, 99.0], [75, 67, 50]));
    }

    /// Облегчённое приложение с зондом: порог ставится вручную, потому что
    /// `Default` читает его из окружения, а тесты идут в общем процессе.
    fn probed_app() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_plugins(bevy::state::app::StatesPlugin);
        // Порог заведомо недостижимый: печать спайков в тесте не нужна.
        app.insert_resource(FrameProbe {
            threshold_ms: 1.0e9,
            ..FrameProbe::default()
        });
        app
    }

    /// Разделители расписаний обязаны резать кадр в порядке расписаний Bevy:
    /// иначе `First`, `PreUpdate`, `StateTransition` и `RunFixedMainLoop`
    /// по-прежнему сваливаются в один отрезок «ввод» (N-P25).
    #[test]
    fn stage_marks_cut_the_frame_in_schedule_order() {
        let mut app = probed_app();
        app.add_systems(First, begin).add_systems(Last, end);
        install(&mut app);
        app.update();
        app.update();
        let labels: Vec<&str> = app
            .world()
            .resource::<FrameProbe>()
            .segs
            .iter()
            .map(|s| s.label)
            .collect();
        assert_eq!(
            labels,
            vec![
                "First",
                "PreUpdate",
                "StateTransition",
                "FixedLoop",
                "прочее"
            ],
        );
    }

    /// Кадр без `begin` (вход в партию: в `First` состояние ещё `Menu`) не
    /// считается вовсе — иначе `end` мерил бы его от начала ЧУЖОГО кадра.
    #[test]
    fn a_frame_without_begin_is_not_counted() {
        let mut app = probed_app();
        app.add_systems(First, begin.run_if(|| false))
            .add_systems(Last, end);
        install(&mut app);
        app.update();
        app.update();
        let p = app.world().resource::<FrameProbe>();
        assert_eq!(p.frames, 0, "кадр без начала попал в счёт");
        assert!(p.segs.is_empty(), "отметки писали в закрытый кадр");
    }
}
