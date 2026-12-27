//! Сетевой ресурс и «насос» кадра: транспорт → сессия → темп исполнения →
//! интерполятор → outbox → flush. Паттерн battle-viewer: netcode-транспорт
//! одноразовый, реконнект раз в 2 с СВЕЖИМ транспортом, `ClientSession`
//! живёт всю жизнь процесса (Hello тем же именем возвращает слот — реджойн).

mod playback;

use crate::simthread;
use bevy::prelude::*;
use client::logic::anim::Animator;
use client::logic::interp::Interp;
use client::logic::pacing::Pacer;
use client::logic::projectiles::ProjInterp;
use client::logic::{self, UnitView};
use net::{ClientEvent, ClientState, SIDE_OBSERVER};
use std::collections::VecDeque;
use std::net::SocketAddr;

/// Строк журнала событий в HUD.
const HUD_LOG_LINES: usize = 3;

/// Кадровая сторона сессии: тумбочка потока симуляции, зеркало состояния и
/// последняя копия мира. Самой `ClientSession` здесь больше нет — она уехала
/// в поток (кирпич N-P4, `crate::simthread`).
#[derive(Resource)]
pub struct NetRes {
    pub name: String,
    sim: std::sync::Arc<crate::simthread::Shared>,
    join: Option<std::thread::JoinHandle<()>>,
    /// Последняя копия мира от потока симуляции; живёт до следующей.
    world: Option<std::sync::Arc<sim::World>>,
    mirror: crate::simthread::Mirror,
}

impl NetRes {
    pub fn new(
        addr: SocketAddr,
        addr_label: String,
        name: String,
        side: Option<u8>,
        local_host: Option<net::udp::LocalHostLink>,
        transport: Option<net::UdpClientTransport>,
    ) -> Self {
        let (sim, join) =
            crate::simthread::spawn(addr, addr_label, name.clone(), side, local_host, transport);
        NetRes {
            name,
            sim,
            join: Some(join),
            world: None,
            mirror: crate::simthread::Mirror::default(),
        }
    }

    /// Мир для UI: копия, которую поток симуляции обновляет раз в кадр.
    /// Читателям он выглядит ровно как прежний `session.world()`.
    pub fn world(&self) -> Option<&sim::World> {
        self.world.as_deref()
    }

    /// Приказы игрока — в очередь на отправку хосту.
    pub fn send_commands(&self, cmds: Vec<sim::Command>) {
        if !self.closed() && !self.closing() && !self.mirror.state.is_terminal() {
            self.sim.send_commands(cmds);
        }
    }

    pub fn migration(&self) -> &simthread::MigrationStatus {
        &self.mirror.migration
    }

    pub fn confirm_migration(&self) {
        self.sim.confirm_migration();
    }

    pub(crate) fn stop(&mut self) {
        self.sim.stop();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }

    pub(crate) fn finish_return(&mut self) -> simthread::ReturnOutcome {
        self.stop();
        self.sim.take_return_outcome()
    }

    pub fn take_migrated_host(&self) -> Option<crate::hostctl::HostHandle> {
        self.sim.take_migrated_host()
    }

    pub fn request_replay(&self) -> std::sync::mpsc::Receiver<simthread::ReplayResult> {
        self.sim.request_replay()
    }

    pub fn state(&self) -> ClientState {
        self.mirror.state.clone()
    }

    pub fn closed(&self) -> bool {
        self.mirror.closed
    }

    pub fn closing(&self) -> bool {
        self.mirror.closing
    }

    pub fn side(&self) -> Option<u8> {
        self.mirror.side
    }

    pub fn lag_ticks(&self) -> u64 {
        self.mirror.lag
    }

    /// Круговая задержка транспорта, мс — для HUD.
    pub fn rtt_ms(&self) -> f64 {
        self.mirror.rtt_ms
    }
}

impl Drop for NetRes {
    /// Выход в меню сносит ресурс — поток обязан остановиться вместе с ним, а
    /// его транспорт при этом дошлёт disconnect-пакеты (хост освободит слот).
    fn drop(&mut self) {
        self.stop();
    }
}

/// Кадровое состояние игры: темп, интерполятор и «плоский» взгляд на мир
/// для ввода/HUD. Единственный писатель — [`pump`], остальные системы читают.
#[derive(Resource)]
pub struct Game {
    /// Кадровые часы мира с учётом темпа и паузы.
    pub world_time: std::time::Duration,
    pub pacer: Pacer,
    pub interp: Interp,
    /// Снаряды в полёте и вспышки разрывов — тот же интерполятор prev/curr,
    /// что у юнитов (см. `logic::projectiles`).
    pub projs: ProjInterp,
    pub craters: crate::craters::Timeline,
    pub particles: crate::particles::Timeline,
    /// Аниматор толпы: режимы по слотам юнитов; таблицы циклов классов
    /// ставит render::setup_vat после загрузки моделей.
    pub anim: Animator,
    /// Мир заменён (вход/лечение/догон) — интерполятору нужен телепорт.
    /// Свежий снимок слотов мира (для ввода и HUD; рендер идёт по interp).
    pub units: Vec<UnitView>,
    /// Ревизия кадровых снимков. Растёт и при замене мира на том же тике.
    pub(crate) view_revision: u64,
    /// Снимок зданий: пик кликом, панель выделения, ПКМ-приказы.
    pub buildings: Vec<logic::BuildingView>,
    /// Снимок объектов ресурса: ПКМ-Gather.
    pub nodes: Vec<logic::NodeView>,
    /// Декор земли: трава и кусты. Пересобирается раз на приход карты — он
    /// не меняется ни от чего (`sim::decor`), а весит тысячи записей.
    pub decor: Vec<logic::DecorView>,
    pub squad_yaws: Vec<Option<f32>>,
    /// Снимок отрядов (индекс = индекс в `World::squads`): кисть
    /// протяжки берёт отсюда маску и сетку строя.
    pub squads: Vec<logic::SquadView>,
    /// sid классов (индекс = индекс класса) — палитра и сводка выделения.
    pub class_sids: Vec<String>,
    /// Коробки клика классов юнитов по тем же индексам — читаются из `.prop`
    /// игрока РАЗ НА КАРТУ ([`class_pick_boxes`]) и раскладываются по
    /// взглядам ([`logic::pick::apply_class_boxes`]).
    pub pick_boxes: Vec<logic::pick::HitBox>,
    /// sid классов зданий (индекс = индекс класса зданий) — палитра.
    pub building_sids: Vec<String>,
    building_pick_boxes: Vec<Option<logic::pick::OrientedPickBox>>,
    /// `BuildingClass::cid` по тем же индексам: `None` — общий вариант,
    /// `Some(cid)` — национальный. По ним [`Game::building_class_for`]
    /// выбирает вариант глазами нужной нации (украинский частокол/ворота —
    /// свои числа и меш; `classgen::building_index_for`).
    pub building_cids: Vec<Option<u8>>,
    /// `BuildingClass::usage` по тем же индексам: по нему гейтятся звук смерти
    /// здания (частокол молчит, `b/ontagstates.inc:84`) и взрыв обломков
    /// (`unit.script:11427`).
    pub building_usages: Vec<i64>,
    /// Ресурсы нашей стороны (полоса ресурсов); нули без мира/слота.
    pub resources: [i64; sim::NUM_RESOURCES],
    /// Скобка прихода полосы: занятых на каждом ресурсе
    /// (`counter.workersonres` оригинала, см. [`logic::workers_on_res`]).
    pub workers_on_res: [i64; sim::NUM_RESOURCES],
    /// Население: `counter.farmused` и потолок `Min(farm, лимит карты)`.
    pub pop_used: i64,
    pub pop_cap: i64,
    /// Нация нашей стороны (`PlayerState::nation`, cid в `COUNTRY_SIDS`) —
    /// по ней панель берёт сетку построек крестьянина.
    pub nation: u8,
    /// `gPlayer[i].team` по слотам — по нему туман собирает «чьими глазами»
    /// (`_player_UpdateFOW`, player.script:464-474). Обзор общий ПО КОМАНДЕ,
    /// а не по маске союзов.
    pub teams: Vec<u8>,
    player_names: std::collections::BTreeMap<u8, String>,
    /// `gPlayer[i].bballoon` (индекс = слот): монгольфьер исследован. Флаги
    /// ВСЕХ игроков, а не только своей стороны, — туман снимает и шар
    /// союзника (`player.script:1917-1922`, `logic::fow::fog_enabled`).
    pub balloon: Vec<bool>,
    pub flights: crate::buildings::balloon::Flights,
    /// `gPlayer[pl].bgeology` нашей стороны: значки месторождений видны и в
    /// тумане, полупрозрачными (`gui.script:3478-3491`).
    pub geology: bool,
    /// `gPlayer[pl].victorystate <> none` — итог партии для нас подведён;
    /// туман снимается целиком (player.script:456).
    pub match_over: bool,
    /// `gPlayer[pl].victorystate` нашей стороны — по нему баннер итога
    /// (`ShowEndGame`, doprogress.inc:546) и видимость кнопки «Сдаться»
    /// (`showmenu.inc:115-118`).
    pub victory: sim::Victory,
    /// Рамка партии: в песочнице (`Sandbox`) итога не бывает вовсе, и баннер
    /// идёт по клиентской эвристике [`client::logic::outcome`].
    pub stage: sim::MatchStage,
    pub map_w: f32,
    pub terrain: crate::camera::Terrain,
    pub map_h: f32,
    /// Зимняя ли карта (`GetSeasonType = 2`, [`sim::MapOptions::winter`]).
    ///
    /// Это настройка КАРТЫ, а не сим-состояние: ядро читает её один раз, на
    /// генерации ([`sim::season::apply_winter`] — вырубка лиственных), а всё
    /// остальное в зиме — вид, и он весь на клиенте
    /// ([`client::logic::season`]): тайлы земли, диффузки объектов, тон тени.
    /// Едет она сюда из `World`, а не с экрана лобби: у подключившегося по
    /// сети клиента своего лобби нет, а снапшот есть
    /// (`sim::start::MapOptions`, шапка).
    pub winter: bool,
    /// Фаза интерполяции 0..1 текущего кадра.
    pub alpha: f32,
    /// Снимки исполненных тиков, ДОЕХАВШИЕ до кадра, но ещё не показанные.
    ///
    /// Тик исполняет поток, а забирает его кадр — и это уже следующий кадр
    /// (`logic::pacing`, шапка). Пока снимок применялся сразу по приходу, а
    /// `alpha` обнулялась заказом, картинка на каждом тике откатывалась почти
    /// на тик назад — это и были «микрорывки». Теперь снимок ждёт здесь, а
    /// пара `prev`/`curr` шагает по фазе рендера
    /// ([`logic::pacing::Pacer::render_step`]).
    pub tickbuf: VecDeque<Box<simthread::TickOut>>,
    /// Видимые по свежему миру, но ещё не появившиеся на экране слоты.
    waiting_for_view: Vec<usize>,
    pub side: Option<u8>,
    pub state: ClientState,
    /// Хост закрыл сессию. Итог игрока определяется только миром.
    pub host_closed: bool,
    pub tick: Option<u64>,
    pub lag: u64,
    pub rtt_ms: f64,
    pub log: VecDeque<String>,
    /// Позиционированные звуковые события исполненных в кадре тиков (удары,
    /// смерти, выстрелы снарядов, разрывы). Потребитель — звук; чистится в
    /// начале каждого кадра [`pump`].
    pub cues: Vec<logic::WorldCue>,
    /// Звуковые паспорта классов (индекс = индекс класса `World::classes`):
    /// из чего звучит удар и смерть. Строится по приходу карты.
    pub class_snd: Vec<logic::ClassSnd>,
    /// Маски «кто кого может ранить» по классам мира — по ним ПКМ решает,
    /// родится ли приказ атаки (`_unit_SelectedUnitsCanAttack`) или обычный
    /// Move к неуязвимой для нас цели (вражеская пушка — её захватывают).
    pub kill: logic::KillTable,
    /// «Это крестьянин» по индексу класса (`objprop.usage = gc_obj_usage_peasant`,
    /// [`sim::UnitClass::is_peasant`]) — половина предиката `_unit_CanGoInside`
    /// (`unit.script:10048-10055`): в шахту пускают только крестьян. Строится
    /// раз на приход карты, как и [`Game::kill`].
    pub peasants: Vec<bool>,
    /// Флаги захвата классов (`objprop.bcapture/bcancapture/bprotector`) — по
    /// ним курсор решает ветки 10-11 дерева `DoUpdateCursor`
    /// (`crCapture`/`crCaptureAttack`, `input-cursors.md` §3.3). Строится по
    /// приходу карты вместе с [`Game::kill`].
    pub capture: CaptureFlags,
    /// Ключ следующего неозвученного разрыва — импакт играется раз на разрыв.
    last_burst_key: u64,
    /// `gbool_gui_gatefinished` кадра GUI: между копией мира прошлого кадра и
    /// копией этого апгрейд доделал ворота и съел три сегмента стены. Все
    /// смерти зданий такого кадра молчаливы — ровно как в оригинале, где флаг
    /// живёт кадр GUI и гаснет в его конце (`doprogress.inc:1737`).
    ///
    /// Считается [`crate::logic::worldfx::gate_frame`] по монотонному
    /// `World::gate_events` ТОЙ ЖЕ копии мира, из которой собраны
    /// [`Game::buildings`] (кирпич N-C55). Прежде пометка ехала отдельным
    /// каналом — однотиковым `TickOut::gate_finished` из буфера темпа, — и
    /// терялась на двух дырах сразу: кадр мог увидеть мир раньше тика (гонка
    /// публикации) или не увидеть тик вовсе (догон, `CatchingUp`), а мир со
    /// снесёнными сегментами доезжал. Читатели: детектор ленты
    /// ([`crate::logmsg::detect`], `miscext2.script:4253`), звук `deathbld`
    /// ([`crate::logic::worldfx::building_death_cues`], `ontagstates.inc:84`)
    /// и обломки каменной стены ([`crate::buildings::sync_buildings`],
    /// `unit.script:11429`) — все трое сравнивают снимки с частотой кадра.
    pub gate_finished: bool,
    /// `World::gate_events` копии мира, по которой собран текущий
    /// [`Game::buildings`]: с ним сравнивается счётчик следующей копии.
    pub gate_events: u64,
    /// Живых снарядов в мире (`sim::projectile::alive`) — строка HUD: по ней
    /// на кадре видно, что стрелы в полёте есть, а не «показалось».
    pub projectiles: usize,
    /// `gMap.players[i].color` — цвет стороны (индекс = слот, значение —
    /// индекс в палитре, `docs/spec/player-color.md` §6.1). Это свойство
    /// МАТЧА, а не сима: назначается расстановкой карты/лобби и по игре не
    /// меняется. Умолчание — `color = индекс`, наёмник (11) → 12; выбор в
    /// лобби ляжет сюда же (см. [`Game::color_of`]).
    pub colors: Vec<u8>,
    /// `gbool_peacemode` мира: идёт ли перемирие прямо сейчас. По нему видны
    /// столбы границ и строка «Осталось мира» ([`crate::peacetime`]).
    pub peace_mode: bool,
    /// Остаток перемирия в СЕКУНДАХ (`gfloat_peacetime − GetGameTime`).
    pub peace_left_secs: i64,
    /// Столбы `ptborder`: точка и признак воды (`ptborderwater`). Считаются
    /// ОДИН раз на карту — у оригинала они и ставятся один раз, при генерации
    /// (`dogenerate.inc:2065`), и по игре не двигаются.
    pub border_posts: Vec<(f32, f32, bool)>,
    /// Размерность сетки владения, по которой посчитаны [`Game::border_posts`]:
    /// сменилась — это другая карта, столбы пересчитываются. Ключа хватает,
    /// потому что новый матч всегда приходит с новым `Game` (`game_enter`), а
    /// внутри матча сетка не меняется вовсе.
    pub territory_dims: (u16, u16),
}

impl Game {
    pub fn player_name(&self, side: u8) -> Option<&str> {
        self.player_names
            .get(&side)
            .map(String::as_str)
            .filter(|name| !name.is_empty())
    }

    // Left сохраняет подпись в итоговой таблице. Новый владелец
    // той же стороны заменит её через Joined.
    fn update_player_names(&mut self, event: &ClientEvent) {
        match event {
            ClientEvent::Welcome { roster, .. } => {
                self.player_names = roster
                    .iter()
                    .filter(|(side, _)| *side != SIDE_OBSERVER)
                    .cloned()
                    .collect();
            }
            ClientEvent::Joined { side, name } if *side != SIDE_OBSERVER => {
                self.player_names.insert(*side, name.clone());
            }
            _ => {}
        }
    }

    pub fn new() -> Self {
        Game {
            world_time: std::time::Duration::ZERO,
            pacer: Pacer::new(),
            interp: Interp::new(),
            projs: ProjInterp::new(),
            craters: crate::craters::Timeline::default(),
            particles: default(),
            anim: Animator::new(),
            units: Vec::new(),
            view_revision: 0,
            buildings: Vec::new(),
            nodes: Vec::new(),
            decor: Vec::new(),
            squad_yaws: Vec::new(),
            squads: Vec::new(),
            class_sids: Vec::new(),
            pick_boxes: Vec::new(),
            building_sids: Vec::new(),
            building_pick_boxes: Vec::new(),
            building_cids: Vec::new(),
            building_usages: Vec::new(),
            resources: [0; sim::NUM_RESOURCES],
            workers_on_res: [0; sim::NUM_RESOURCES],
            pop_used: 0,
            pop_cap: 0,
            nation: 0,
            teams: Vec::new(),
            player_names: Default::default(),
            balloon: Vec::new(),
            flights: Default::default(),
            geology: false,
            match_over: false,
            victory: sim::Victory::None,
            stage: sim::MatchStage::Sandbox,
            map_w: 0.0,
            terrain: Default::default(),
            map_h: 0.0,
            winter: false,
            alpha: 0.0,
            tickbuf: VecDeque::new(),
            waiting_for_view: Vec::new(),
            side: None,
            state: ClientState::Connecting,
            host_closed: false,
            tick: None,
            lag: 0,
            rtt_ms: 0.0,
            log: VecDeque::new(),
            cues: Vec::new(),
            class_snd: Vec::new(),
            kill: logic::KillTable::default(),
            peasants: Vec::new(),
            capture: CaptureFlags::default(),
            last_burst_key: 0,
            gate_finished: false,
            gate_events: 0,
            projectiles: 0,
            colors: logic::playercolor::default_colors(),
            peace_mode: false,
            peace_left_secs: 0,
            border_posts: Vec::new(),
            territory_dims: (0, 0),
        }
    }

    /// Наша игровая сторона (None — нет слота или наблюдатель).
    pub fn play_side(&self) -> Option<u8> {
        self.side.filter(|s| *s != SIDE_OBSERVER)
    }

    /// Цвет стороны: то, чем красятся её модели ([`logic::playercolor`]).
    /// Индекс стороны и индекс цвета — РАЗНЫЕ числа: у наёмника (сторона 11)
    /// цвет 12, а после выбора в лобби они разойдутся у всех.
    pub fn color_of(&self, side: u8) -> u8 {
        self.colors
            .get(side as usize)
            .copied()
            .unwrap_or_else(|| logic::playercolor::default_color(side))
    }

    /// Поставить цвета сторон матча (экран старта → [`Game::color_of`]).
    ///
    /// Короткий или пустой список НЕ обрезает таблицу: недостающие стороны
    /// доигрываются умолчанием `_map_ResetMapPlayer` (цвет = индекс, наёмник
    /// (11) → 12, `map.script:123, 136-137`) — ровно так же, как это делает
    /// [`Game::color_of`] для индексов за краем.
    ///
    /// Цвет ВНЕ палитры (`>= gc_MaxColorCount = 13`) НЕ подменяется: индекс
    /// сохраняется как есть, а красить перестаёт материал —
    /// `_misc_ApplyKeyColorRecursiveChild` (`misc.script:5067-5083`) при
    /// `colorInd` вне `0..gc_MaxColorCount` не вызывает
    /// `SetGameObjectUniform4fByHandle` вовсе, uniform остаётся ПРЕЖНИМ
    /// (`docs/spec/player-color.md` §9 п. 1), и у только что созданного
    /// объекта это дефолт `(0,0,0,0)` — модель без масти. Подменять такой
    /// индекс умолчанием стороны значило бы красить модель по номеру стороны
    /// там, где оригинал не красит ничем (N-C13, N-C13h).
    ///
    /// Три оговорки, чтобы код не утверждал шире доказанного:
    ///
    /// 1. Дорог у цвета ТРИ, а не две. Здания — [`crate::render::TeamTint`]
    ///    (`render/mod.rs:167-180`, тот же предикат
    ///    [`logic::playercolor::applies`]), юниты — палитра шейдера
    ///    (`render/vat.wgsl:100-103`), и ещё миникарта:
    ///    `minimap::palette_color` (`minimap.rs:220-222`) индекс ПРИЖИМАЕТ к
    ///    последнему, поэтому точка кривого цвета коричневая, а не
    ///    цвета-умолчания стороны. С оригиналом не сверено ни то, ни другое —
    ///    путь недостижим из лобби (кольцо даёт 0..11, наёмник 12).
    /// 2. «Прежний» ≠ «нулевой» только при ПЕРЕКРАСКЕ: захват здания зовёт
    ///    `_misc_ApplyKeyColorRecursiveChild` повторно
    ///    (`unit.script:3859-3860`), и с плохим индексом оригинал сохранил бы
    ///    масть СТАРОГО владельца, а `TeamTint::new` её снимает. В продукте
    ///    недостижимо, но это расхождение, а не тождество.
    /// 3. Ветка `i >= 13u` в `render/vat.wgsl:100-103` — НАША защита индекса:
    ///    у оригинала прообраза нет, там ранний выход случается ДО вызова
    ///    uniform'а, и до шейдера плохой индекс не доезжает вовсе.
    pub fn set_colors(&mut self, colors: Vec<u8>) {
        self.colors = colors;
        let n = usize::from(logic::playercolor::MAX_PLAYERS);
        for side in self.colors.len()..n {
            self.colors
                .push(logic::playercolor::default_color(side as u8));
        }
    }

    /// Индекс класса здания глазами нации `cid`: национальный вариант, если у
    /// неё свои числа, иначе общий (клиентская копия
    /// `sim::classgen::building_index_for`, долг Я1б). None — сим такого
    /// здания не знает.
    ///
    /// Нация тут — параметр, а не поле [`Game::nation`]: в редакторе объекты
    /// ставятся за ЛЮБУЮ из 24 наций (комбобокс палитры,
    /// `showeditorcontrol.inc:85-97`), и украинский частокол из украинской
    /// палитры обязан получить украинский класс — свои hp, цену и меш, — даже
    /// если сами мы играем за Австрию.
    pub fn building_class_for(&self, sid: &str, cid: u8) -> Option<u16> {
        let mut common = None;
        for (i, s) in self.building_sids.iter().enumerate() {
            if s != sid {
                continue;
            }
            match self.building_cids.get(i).copied().flatten() {
                Some(c) if c == cid => return Some(i as u16),
                None => common = Some(i as u16),
                _ => {}
            }
        }
        common
    }

    /// Отладочный журнал строки состояния HUD — НЕ лента `gLogMessages`.
    ///
    /// Разводить их обязательно: в оригинале ни один приказ игрока строки в
    /// ленту не порождает (спека `docs/spec/log-messages.md` §8), а сюда как
    /// раз пишутся приказы (`rally -> …`, `stop x12`) и сетевая кухня
    /// (реконнект, DESYNC, ошибки кодирования) — это диагностика разработчику.
    /// Настоящая лента живёт в [`crate::logmsg`] и наполняется только теми
    /// событиями, что перечислены в спеке.
    pub fn push_log(&mut self, line: impl Into<String>) {
        if self.log.len() >= HUD_LOG_LINES {
            self.log.pop_front();
        }
        self.log.push_back(line.into());
    }
}

/// Флаги захвата по классам мира: кого забирают, кто забирает, кто мешает.
///
/// Источник — `unit.script:2094-2098` (`objprop.bprotector := not bcapture`,
/// `objprop.bcancapture := (not bcapture) and (usage <> peasant)`), считает их
/// ядро ([`sim::class::UnitClass::bcancapture`]). Клиенту они нужны ровно для
/// курсора: ветки 10-11 `DoUpdateCursor` (`crCapture`/`crCaptureAttack`).
///
/// Неизвестный класс (таблица не пришла) — всюду `false`: курсора захвата не
/// будет, дерево уйдёт в ветку атаки. Это осторожная сторона: показать захват
/// там, где его нет, хуже, чем не показать.
#[derive(Default)]
pub struct CaptureFlags {
    /// Индекс = класс юнита: цель ЗАБИРАЮТ, а не убивают (`objprop.bcapture`).
    pub unit_capturable: Vec<bool>,
    /// Индекс = класс юнита: юнит УМЕЕТ забирать чужое (`bcancapture`).
    pub unit_can_capture: Vec<bool>,
    /// Индекс = класс юнита: юнит МЕШАЕТ захвату рядом (`bprotector`).
    pub unit_protector: Vec<bool>,
    /// Индекс = класс здания: здание захватывается (`bcapture` здания).
    pub building_capturable: Vec<bool>,
    /// Индекс = класс здания: стена (`objprop.bwall`) — у неё скан защитников
    /// пропускается при `hp < maxhp/3` (`unit.script:4739`).
    pub building_wall: Vec<bool>,
}

impl CaptureFlags {
    pub fn unit_capturable(&self, class: u16) -> bool {
        self.unit_capturable
            .get(class as usize)
            .copied()
            .unwrap_or(false)
    }

    pub fn unit_can_capture(&self, class: u16) -> bool {
        self.unit_can_capture
            .get(class as usize)
            .copied()
            .unwrap_or(false)
    }

    pub fn unit_protector(&self, class: u16) -> bool {
        self.unit_protector
            .get(class as usize)
            .copied()
            .unwrap_or(false)
    }

    pub fn building_capturable(&self, class: u16) -> bool {
        self.building_capturable
            .get(class as usize)
            .copied()
            .unwrap_or(false)
    }

    pub fn building_wall(&self, class: u16) -> bool {
        self.building_wall
            .get(class as usize)
            .copied()
            .unwrap_or(false)
    }

    /// Длины таблиц (проверка «пора пересобрать»).
    fn lens(&self) -> (usize, usize) {
        (self.unit_capturable.len(), self.building_capturable.len())
    }
}

/// Снять флаги захвата с классов мира (раз на приход карты: апгрейды правят
/// числа, а не `bcapture`).
pub fn capture_flags(w: &sim::World) -> CaptureFlags {
    CaptureFlags {
        unit_capturable: w.classes.iter().map(|c| c.bcapture).collect(),
        unit_can_capture: w.classes.iter().map(|c| c.bcancapture()).collect(),
        unit_protector: w.classes.iter().map(|c| c.bprotector()).collect(),
        building_capturable: w.building_classes.iter().map(|c| c.bcapture).collect(),
        building_wall: w.building_classes.iter().map(|c| c.bwall).collect(),
    }
}

fn side_str(side: u8) -> String {
    if side == SIDE_OBSERVER {
        "observer".into()
    } else {
        format!("side {side}")
    }
}

fn event_line(ev: &ClientEvent) -> String {
    match ev {
        ClientEvent::Welcome { side, .. } => format!("welcome: {}", side_str(*side)),
        ClientEvent::Refused { reason } => format!("refused: {reason}"),
        ClientEvent::Joined { name, side } => format!("{name} joined ({})", side_str(*side)),
        ClientEvent::Left { name, side } => format!("{name} left ({})", side_str(*side)),
        ClientEvent::Desync { tick } => format!("DESYNC at tick {tick}"),
        ClientEvent::Healing => "healing: snapshot incoming".into(),
        ClientEvent::SnapshotRetry(reason) => format!("snapshot: {reason:?}, retrying once"),
        ClientEvent::SnapshotFailed(reason) => format!("snapshot failed: {reason:?}"),
        ClientEvent::BecameLive { tick } => format!("live at tick {tick}"),
    }
}

/// Коробки клика классов юнитов из `.prop` игрока (`control.script:184`).
///
/// Зовётся РАЗ НА КАРТУ, как и сбор `class_sids`: справочник классов за матч
/// не меняется, а `importer::load_shape` кэша не держит («вызывающий держит
/// свою таблицу по классу» — так же устроены габариты зданий у
/// [`crate::worldhud`] и [`crate::worldfx`], только те кэшируют лениво, по
/// первому обращению). Файлы крошечные (по 4 КБ), классов у карты сотни —
/// один проход по ним стоит миллисекунды на загрузке, а не в кадре.
///
/// Нет копии игры или файла класса — остаётся эталонная коробка шаблона:
/// клик по такому юниту работает ровно как до кирпича.
pub fn class_pick_boxes(
    sids: &[String],
    dir: Option<&std::path::Path>,
) -> Vec<logic::pick::HitBox> {
    sids.iter()
        .map(|sid| {
            let shape = dir
                .and_then(|d| {
                    importer::load_shape(d, importer::RACE_UNITS, sid)
                        .map_err(|e| debug!("pick: коробка {sid} не прочитана ({e:#}) — эталон"))
                        .ok()
                })
                .unwrap_or_default();
            logic::pick::hit_box_from_aabb(shape.aabb_min, shape.aabb_max, shape.aabb_custom)
        })
        .collect()
}

/// Реальная длительность кадра в игровых секундах (§3.1 pause-speed).
pub(crate) fn world_delta(
    delta: std::time::Duration,
    net: Option<&NetRes>,
    host: Option<&crate::hostctl::HostGuard>,
) -> std::time::Duration {
    if host.is_some_and(|h| h.0.is_paused()) {
        return std::time::Duration::ZERO;
    }
    match net {
        Some(net) if net.is_replay() => delta.mul_f64(f64::from(net.game_rate())),
        Some(net) => delta * net.mirror.tick_rate / sim::TICK_RATE,
        None => delta,
    }
}

/// Насос кадра. Тика мира здесь больше НЕТ: он исполняется в потоке
/// симуляции (`crate::simthread`, кирпич N-P4), а кадр только забирает
/// наработанное — снимки тиков, события и копию мира для UI.
#[allow(clippy::too_many_arguments)] // системе нужны ресурсы кадра, сети, мира и видимости
pub fn pump(
    time: Res<Time>,
    mut net_res: ResMut<NetRes>,
    mut game_res: ResMut<Game>,
    mut probe: ResMut<crate::perfprobe::FrameProbe>,
    game_dir: Res<crate::GameDirRes>,
    host: Option<Res<crate::hostctl::HostGuard>>,
    relief: Option<Res<crate::scene::ReliefRes>>,
    fog: Option<Res<crate::fow::FowRes>>,
) {
    let net = &mut *net_res;
    let game = &mut *game_res;
    // Темп текущей сессии приходит от хоста вместе с Welcome.
    let (mirror, world) = net.sim.take_frame();
    net.mirror = mirror;
    if let Some(rate) = host.as_ref().and_then(|h| h.0.solo_tick_rate()) {
        net.mirror.tick_rate = rate;
    }
    let delta = world_delta(time.delta(), Some(net), host.as_deref());
    let replay = net.is_replay();
    let network = !replay
        && host
            .as_ref()
            .is_none_or(|h| h.0.mode() == crate::hostctl::HostMode::Multiplayer);
    game.cues.clear();
    // Флаг «ворота доделаны» кадровый, как в оригинале: гаснет в начале кадра,
    // взводится ниже сравнением счётчика свежей копии мира с прошлой (см.
    // поле). Кадру без свежей копии мира сравнивать нечего — и глушить нечего:
    // снимки зданий у всех трёх читателей те же, что на прошлом кадре.
    game.gate_finished = false;

    // При ошибке сверки Closing поток уже остановлен. Пустой кадр здесь
    // аннулирует и прежний мир, и все снимки, ожидающие показа. При обрыве
    // загрузки повтора сверенный мир остаётся в состоянии Live.
    if net.closed() && net.mirror.state.is_terminal() {
        if !game.host_closed {
            net.world = None;
            net.sim.drain();
            *game = Game::new();
            game.state = net.state();
            game.host_closed = true;
        }
        return;
    }
    // Мир меняется раз в тик, плоские взгляды хвоста не нужны на каждом кадре.
    let fresh_world = match world {
        Some(w) => {
            // Отработанную копию возвращаем потоку: он переиспользует её
            // буфер, а кадр не платит за освобождение мегабайтов.
            if let Some(old) = net.world.replace(w) {
                net.sim.recycle(old);
            }
            true
        }
        // Смена глаз в повторе на паузе тоже обновляет HUD стороны.
        None => net.is_replay() && game.side != net.side(),
    };
    // Таблица звуков классов нужна ниже, при разборе тиков.
    if let Some(w) = net.world.as_deref() {
        if let Some(dir) = game_dir.0.as_deref() {
            net.sim
                .balloon_sites
                .get_or_init(|| crate::buildings::balloon::Sites::load(w, dir));
        }
        if game.class_snd.len() != w.classes.len() {
            game.class_snd = logic::class_sound_table(w);
        }
    }
    probe.split("pump: прочее");

    // Бюджет зависит от очереди команд и времени кадра. На сетевой показ
    // влияют только уже исполненные тики.
    if net.state() == ClientState::Live && !net.closed() {
        if !network && !replay {
            game.pacer.reserve_solo_tick();
        }
        let budget = net.tick_budget(&mut game.pacer, delta.as_secs_f32());
        net.sim.add_budget(budget);
    } else if !net.closed() {
        // Вне Live мир едет пачкой (догон, лечение снапшотом) — темп не
        // копим, интерполятору поток пришлёт `Resync`.
        game.pacer.reset();
        game.tickbuf.clear();
    }
    probe.split("pump: сеть");

    let mut received = false;
    let mut resynced = false;
    for out in net.sim.drain() {
        match out {
            simthread::SimOut::Log(line) => game.push_log(line),
            simthread::SimOut::Event(ev) => {
                // Цвета комнаты приезжают в Welcome — для зашедшего по адресу
                // это ЕДИНСТВЕННАЯ дорога цвета: своего экрана лобби у него
                // нет, и `PendingSession::colors` он получает умолчанием
                // (`menu::connect`). Оригинал раздаёт то же самое строкой
                // слота комнаты `lanid,cid,team,color,ready`
                // (`miscext2.script:2346`, читается `:2589`). У хоста таблица
                // совпадает с уже применённой из лобби.
                if let ClientEvent::Welcome { colors, .. } = &ev {
                    game.set_colors(colors.clone());
                }
                game.push_log(event_line(&ev));
                game.update_player_names(&ev);
            }
            simthread::SimOut::Resync(t) => {
                game.interp.resync(t.units);
                game.projs.resync(t.projs);
                game.craters.resync(t.tick);
                game.flights.resync(t.tick, net.world());
                game.particles.resync();
                game.anim.resync(&game.interp.curr);
                game.pacer.reset();
                // Мир телепортировался — копить показ прежних тиков незачем.
                game.tickbuf.clear();
                resynced = true;
                received = false;
            }
            // Снимок ПРИНЯТ, но ещё не показан: очередь разбирается ниже, по
            // фазе рендера. Разбор — `logic::pacing`, шапка модуля.
            simthread::SimOut::Tick(t) => {
                game.tickbuf.push_back(t);
                received = true;
            }
        }
    }

    let paced = network && net.state() == ClientState::Live;
    let waiting = network && !paced;
    let dt = if paced {
        game.pacer.advance_network(
            if resynced {
                0.0
            } else {
                delta.as_secs_f32() * 1000.0
            },
            game.tickbuf.len(),
            received,
            net.closed(),
        ) / 1000.0
    } else if waiting {
        game.tickbuf.clear();
        0.0
    } else {
        delta.as_secs_f32()
    };
    game.world_time += std::time::Duration::from_secs_f32(dt);
    game.anim.advance(dt);
    game.particles.advance(dt);
    let mut show: Vec<Box<simthread::TickOut>> = Vec::new();
    while game.pacer.render_step(!game.tickbuf.is_empty()) {
        show.extend(game.tickbuf.pop_front());
    }
    while !paced && (net.closed() || game.tickbuf.len() > logic::pacing::MAX_BUFFERED_TICKS) {
        show.extend(game.tickbuf.pop_front());
    }
    let ground = |x, z| relief.as_ref().map_or(0.0, |r| r.y(x, z));
    let shown_ticks = show.len();
    let mut strikes = Vec::new();
    let mut final_strikes = 0;
    for (shown_index, mut t) in show.into_iter().enumerate() {
        // Зонд кадра (N-P2): тиков ПОКАЗАНО кадром. Стоят они теперь не
        // здесь, но знать их число всё так же нужно.
        probe.ticks += 1;
        probe.hash_tick |= t.tick.is_multiple_of(net::HASH_PERIOD);
        let first_new = game.interp.corpses.len();
        if paced {
            game.interp.push_paced(t.units, net.world());
        } else {
            game.interp.push_with_world(t.units, net.world());
        }
        for corpse in &mut game.interp.corpses[first_new..] {
            let artillery = net
                .world()
                .is_some_and(|w| w.classes[corpse.class as usize].is_artillery());
            game.anim.begin_death(corpse, artillery);
        }
        // Снимок снарядов — на КАЖДЫЙ исполненный тик: исчезнувший
        // слот и есть событие разрыва (вспышка ставится по нему).
        game.anim
            .on_tick_with_world(&game.interp.prev, &game.interp.curr, net.world());
        final_strikes = strikes.len();
        strikes.extend(game.anim.take_hits());
        if let Some(w) = net.world() {
            game.projs
                .confirm_artillery_births(&mut t.projs, &strikes[final_strikes..], w);
            crate::particles::suppress_artillery_emissions(
                &mut t.particles,
                &strikes[final_strikes..],
                w,
            );
        }
        game.projs.push(t.projs, &t.impacts);
        if shown_index + 1 < shown_ticks {
            game.projs.anchor_births(&game.interp, None, ground);
        }
        game.craters.push(t.tick, t.craters);
        game.flights.push(t.tick, t.launches);
        game.particles.emit_all(t.particles);
        // Смерти идут напрямую, подтверждённые удары — через очередь аниматора.
        logic::combat_sound_events(
            &game.interp.prev,
            &game.interp.curr,
            &game.class_snd,
            false,
            &mut game.cues,
        );
        // Рабочие звуки (рубка/добыча/стройка) — тем же путём через
        // сетку заявок, но по «удару» цикла работы (sounds.md §8.8).
        logic::work_sound_events(&game.interp.prev, &game.interp.curr, &mut game.cues);
    }
    probe.split("pump: шаг мира");

    // Удары показанных тиков: поза уже выставлена на кадр события ACL.
    for h in &strikes {
        let cue = if net
            .world()
            .is_some_and(|w| logic::projectiles::cannon_slot(w, h).is_some())
        {
            Some(logic::soundgrid::Cue::Cannon)
        } else {
            game.class_snd
                .get(h.class as usize)
                .copied()
                .and_then(logic::strike_cue)
        };
        if let Some(cue) = cue {
            game.cues.push(logic::WorldCue {
                cue,
                x: h.x,
                y: h.y,
            });
        }
    }

    // Звуки снарядов: выстрел — от рождения снаряда, разрыв — от вспышки
    // (раз на разрыв, по монотонному ключу). Собираются в общий поток cues.
    for b in game.projs.take_births() {
        game.cues.push(logic::WorldCue {
            cue: logic::projectile_shot_cue(b.arrow),
            x: b.x,
            y: b.y,
        });
    }
    let mut next_key = game.last_burst_key;
    for burst in &game.projs.bursts {
        if burst.key >= game.last_burst_key {
            game.cues.push(logic::WorldCue {
                cue: logic::projectile_burst_cue(burst.arrow),
                x: burst.x,
                y: burst.y,
            });
            next_key = next_key.max(burst.key + 1);
        }
    }
    game.last_burst_key = next_key;

    // Свежий взгляд для ввода и HUD (рендер идёт по interp: в Loading он
    // держит стоп-кадр, даже когда world на миг исчезает). Пересобирается
    // только на кадре, куда приехала новая копия мира.
    if let Some(w) = net.world.as_deref().filter(|_| fresh_world) {
        // Пометка ворот — ДО снимков зданий и по той же копии мира, из которой
        // они собраны: между прошлой копией и этой мог быть тик достройки
        // ворот, который каналом тиков до кадра не доехал (кирпич N-C55).
        game.gate_finished = logic::worldfx::gate_frame(game.gate_events, w.gate_events);
        game.gate_events = w.gate_events;
        // Смерть здания — звук `deathbld` (`b/ontagstates.inc:84-85`). Ловится
        // сравнением кадровых снимков (событийной шины в ядре нет), гейтится
        // тем же `gbool_gui_gatefinished`, что и строка потерь в ленте: в кадре,
        // где апгрейд доделал ворота, три съеденных сегмента стены молчат.
        let prev_buildings = std::mem::take(&mut game.buildings);
        game.buildings = logic::view_buildings(w);
        if game.building_pick_boxes.len() != w.building_classes.len() {
            game.building_pick_boxes = w
                .building_classes
                .iter()
                .map(|c| {
                    // Ворота сохраняют коробку варианта, стены — прежний пик.
                    if c.is_wall() || c.bgate {
                        return None;
                    }
                    game_dir
                        .0
                        .as_deref()
                        .and_then(|d| {
                            importer::load_shape(d, importer::RACE_BUILDINGS, &c.sid).ok()
                        })
                        .filter(|shape| shape.aabb_custom)
                        .map(|shape| {
                            logic::pick::OrientedPickBox::from_prop(
                                shape.aabb_min,
                                shape.aabb_max,
                                shape.roll_deg,
                            )
                        })
                        .or_else(|| logic::pick::store_pick_box(&c.sid))
                })
                .collect();
        }
        for b in &mut game.buildings {
            if let Some(Some(bounds)) = game.building_pick_boxes.get(b.class as usize).copied() {
                b.pick_box = Some(bounds);
            }
        }
        game.terrain.raise_building_pick_boxes(&mut game.buildings);
        game.view_revision = game.view_revision.wrapping_add(1);
        if game.building_usages.len() != w.building_classes.len() {
            game.building_usages = w.building_classes.iter().map(|c| c.usage).collect();
        }
        if !prev_buildings.is_empty() {
            logic::worldfx::building_death_cues(
                &prev_buildings,
                &game.buildings,
                &game.building_usages,
                game.gate_finished,
                &mut game.cues,
            );
        }
        game.nodes = logic::view_nodes(w);
        // Декор — по длине, как sid классов: список набирается генератором
        // один раз и за партию не меняется, а копировать тысячи записей
        // каждый кадр незачем.
        if game.decor.len() != w.decor.len() {
            game.decor = logic::view_decor(w);
        }
        game.squad_yaws = logic::squad_yaws(w);
        game.squads = logic::view_squads(w);
        if game.class_sids.len() != w.classes.len() {
            game.class_sids = w.classes.iter().map(|c| c.sid.clone()).collect();
            game.peasants = w.classes.iter().map(|c| c.is_peasant()).collect();
            // Коробки клика — тем же правилом «раз на приход карты»: `.prop`
            // за матч не меняется, а читать его на каждый клик значило бы
            // ходить в файловую систему из обработчика мыши.
            game.pick_boxes = class_pick_boxes(&game.class_sids, game_dir.0.as_deref());
        }
        // view_units знает только эталон шаблона. Применяем коробки класса
        // сразу при создании каждого снимка, до поправки на высоту рельефа.
        game.units = logic::view_units(w);
        logic::pick::apply_class_boxes(&mut game.units, &game.pick_boxes);
        game.terrain.raise_boxes(&mut game.units);
        if game.building_sids.len() != w.building_classes.len() {
            game.building_sids = w.building_classes.iter().map(|c| c.sid.clone()).collect();
            game.building_cids = w.building_classes.iter().map(|c| c.cid).collect();
        }
        // Маски классов — как и sid, один раз на приход карты: по игре они не
        // меняются (апгрейды правят числа юнитов, а не материал и `cankill`).
        if game.kill.units.len() != w.classes.len()
            || game.kill.buildings.len() != w.building_classes.len()
        {
            game.kill = logic::kill_table(w);
        }
        // Флаги захвата — тем же правилом «раз на приход карты».
        if game.capture.lens() != (w.classes.len(), w.building_classes.len()) {
            game.capture = capture_flags(w);
        }
        game.map_w = w.map.width() as f32;
        game.map_h = w.map.height() as f32;
        game.winter = w.map_options().winter();
        game.stage = w.stage();
        // Перемирие: флаг и остаток — кадром, столбы границ — один раз на
        // карту (сетка владения засевается при подъёме партии и не меняется).
        game.peace_mode = w.peace_mode();
        game.peace_left_secs = logic::peacetime::peace_left_secs(w.peacetime_ticks(), w.tick);
        let dims = w.territory().dims();
        if game.territory_dims != dims {
            game.territory_dims = dims;
            game.border_posts =
                logic::peacetime::border_posts(w.territory(), w.map.width(), w.map.height())
                    .into_iter()
                    .map(|(x, z)| (x, z, logic::peacetime::post_in_water(w, x, z)))
                    .collect();
        }
        game.tick = Some(w.tick);
        game.projectiles = sim::projectile::alive(w);
        game.teams.clear();
        game.teams
            .extend((0..sim::MAX_PLAYERS).map(|i| w.player(i as u8).team()));
        game.balloon.clear();
        game.balloon
            .extend((0..sim::MAX_PLAYERS).map(|i| w.player(i as u8).balloon()));
        if let Some(side) = net.side().filter(|s| (*s as usize) < sim::MAX_PLAYERS) {
            game.resources = w.resources(side);
            game.workers_on_res = logic::workers_on_res(w, side);
            game.pop_used = sim::population::used(w, side);
            game.pop_cap = sim::population::cap(w, side);
            game.nation = w.player(side).nation;
            game.geology = w.player(side).geology;
            game.victory = w.victory(side);
            game.match_over = game.victory != sim::victory::Victory::None;
        }
    } else if net.world.is_none() {
        game.tick = None;
    }
    game.state = net.state();
    game.host_closed = net.closed();
    game.side = net.side();
    game.lag = net.lag_ticks();
    game.rtt_ms = net.rtt_ms();
    if !waiting || resynced {
        game.alpha = game.pacer.alpha();
    }
    if !fresh_world {
        for i in game.waiting_for_view.drain(..) {
            game.units[i].hidden = false;
        }
    }
    game.waiting_for_view.clear();
    let restore = if paced && !net.closed() && !net.closing() {
        game.interp.continue_walk(
            net.world(),
            fog.as_ref().map(|res| &res.fow),
            game.side,
            game.pacer.walk_lead(),
            game.alpha,
            dt * sim::TICK_RATE as f32,
        );
        false
    } else {
        // При равном финальном тике Closing может прийти без Resync.
        game.interp.clear_walk()
    };
    if paced || (restore && !fresh_world) {
        // Ввод проверяет владельца, поколение и доступность по свежему миру,
        // а геометрию — по той же позиции, что и модель на экране.
        for (i, u) in game.units.iter_mut().enumerate() {
            if !u.alive || u.hidden {
                continue;
            }
            let shown = game.interp.curr.get(i).filter(|c| c.id == u.id);
            if let Some((c, (x, y))) = shown.zip(game.interp.pos(i, game.alpha)) {
                // Звук шага и индикатор удара читают тот же показанный тик,
                // что и аниматор. Приказы проверяются по текущему владельцу.
                u.walking = c.walking;
                u.strike_seq = c.strike_seq;
                u.work_beat = c.work_beat;
                u.hp_frac = c.hp_frac;
                if (u.x, u.y) != (x, y) {
                    if u.naval.surface().is_none() {
                        let height = game.terrain.height(x, y) - game.terrain.height(u.x, u.y);
                        u.pick_box.min.1 += height;
                        u.pick_box.max.1 += height;
                    }
                    u.x = x;
                    u.y = y;
                }
            } else {
                u.hidden = true;
                game.waiting_for_view.push(i);
            }
        }
    }

    game.interp.update_facing(&game.squad_yaws, dt);
    if let Some(w) = net.world() {
        game.interp.cannon_facing(w, game.alpha);
        for (i, h) in strikes.iter().enumerate() {
            let alpha = (i >= final_strikes).then_some(game.alpha);
            game.particles.strike(w, h, &game.interp, alpha, ground);
        }
    }
    if shown_ticks > 0 {
        game.projs
            .anchor_births(&game.interp, Some(game.alpha), ground);
    }
    game.interp.age_corpses(dt);
    game.projs.age_bursts(dt);
}

#[cfg(test)]
mod pacing_tests;

#[cfg(test)]
pub(crate) mod tests {
    mod closing;
    mod input_flow;

    pub(crate) fn np12_time(name: &str, mut sample: impl FnMut()) {
        for _ in 0..3 {
            sample();
        }
        let mut ns = [0; 31];
        for t in &mut ns {
            let start = std::time::Instant::now();
            sample();
            *t = start.elapsed().as_nanos();
        }
        ns.sort_unstable();
        println!("{name}: median {} ns, p95 {} ns", ns[15], ns[29]);
    }

    impl super::NetRes {
        pub(crate) fn test_set_migration(
            &mut self,
            status: crate::simthread::MigrationStatus,
            closed: bool,
        ) {
            self.mirror.migration = status;
            self.mirror.closed = closed;
        }

        pub(crate) fn test_migration_requested(&self) -> bool {
            self.sim.test_migration_requested()
        }

        pub(crate) fn test_set_tick_rate(&mut self, rate: u32) {
            self.mirror.tick_rate = rate;
        }

        pub(crate) fn take_test_commands(&self) -> Vec<sim::Command> {
            self.sim.take_test_commands()
        }

        pub(crate) fn for_test_world(world: sim::World) -> Self {
            Self {
                name: "test".into(),
                sim: crate::simthread::Shared::new(),
                join: None,
                world: Some(world.into()),
                mirror: Default::default(),
            }
        }
    }

    #[test]
    fn welcome_paces_live_match_at_host_rate_even_at_twenty_fps() {
        let mut session = net::ClientSession::new("test", None);
        let mut client = super::NetRes {
            name: "test".into(),
            sim: crate::simthread::Shared::new(),
            join: None,
            world: None,
            mirror: Default::default(),
        };
        for rate in [28, 20, 14] {
            session.on_msg(net::HostMsg::Welcome {
                session: 1,
                side: 0,
                tick_rate: rate,
                colors: vec![],
                roster: vec![],
            });
            client.sim.test_frame(&mut session);
            client.mirror = client.sim.take_frame().0;
            client.mirror.lag = 2;
            let mut pacer = super::Pacer::new();
            let count: u32 = (0..20)
                .map(|_| client.tick_budget(&mut pacer, 0.05 * client.game_rate()))
                .sum();
            assert_eq!(count, rate);
        }
    }

    #[test]
    fn host_close_notice_does_not_replace_the_game_result() {
        use super::{ClientState, Game, SIDE_OBSERVER};
        use crate::hud::{decided_for_me, host_closed_notice};
        let mut game = Game::new();
        game.side = Some(1);
        game.stage = sim::MatchStage::Running;
        game.state = ClientState::Live;
        assert_eq!(host_closed_notice(&game), None);
        game.host_closed = true;
        assert!(host_closed_notice(&game).unwrap().contains("F10"));
        assert!(!decided_for_me(&game, false));
        game.victory = sim::Victory::Lose;
        assert!(decided_for_me(&game, false));
        assert_eq!(host_closed_notice(&game), None);
        game.side = Some(SIDE_OBSERVER);
        assert!(host_closed_notice(&game).is_some());
        game.stage = sim::MatchStage::Over;
        assert_eq!(host_closed_notice(&game), None);
        game.state = ClientState::SnapshotFailed(net::client::SnapshotError::Timeout);
        let message = host_closed_notice(&game).unwrap();
        assert!(message.contains("итоговый снимок") && message.contains("F10"));
    }

    #[test]
    fn roster_retains_departed_players_until_replacement() {
        use super::{ClientEvent, Game, SIDE_OBSERVER};
        let mut game = Game::new();
        game.update_player_names(&ClientEvent::Welcome {
            side: SIDE_OBSERVER,
            colors: vec![],
            roster: vec![(1, "blue".into())],
        });
        game.update_player_names(&ClientEvent::Left {
            side: 1,
            name: "blue".into(),
        });
        assert_eq!(game.player_name(1), Some("blue"));
        for side in [SIDE_OBSERVER, 1] {
            game.update_player_names(&ClientEvent::Joined {
                side,
                name: "new".into(),
            });
        }
        assert_eq!(game.player_name(SIDE_OBSERVER), None);
        assert_eq!(game.player_name(1), Some("new"));
    }

    /// Сторож ПРОВОДКИ: снимок юнитов, по которому идёт клик, обязан получать
    /// классовые коробки.
    ///
    /// `logic::view_units` знает только эталон шаблона — числа артиллерии
    /// лежат в `.prop` игрока, и если пара строк «собрали взгляды» +
    /// «разложили коробки» разъедется, клик по пушке молча вернётся к
    /// эталонной коробке: у́же по краям, выше по верху. Комментарии режутся ДО
    /// поиска — обещание в пояснении проводкой не является.
    #[test]
    fn views_for_picking_get_their_class_boxes() {
        let src = include_str!("game.rs").replace("\r\n", "\n");
        let code = src.split("#[cfg(test)]").next().expect("код до тестов");
        let lines: Vec<&str> = code
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect();
        let assigns: Vec<usize> = lines
            .iter()
            .enumerate()
            .filter(|(_, l)| l.contains("game.units = "))
            .map(|(i, _)| i)
            .collect();
        assert_eq!(
            assigns.len(),
            1,
            "снимок юнитов кадра собирается ровно в одном месте, найдено: {assigns:?}"
        );
        for i in assigns {
            let to = (i + 30).min(lines.len() - 1);
            let window = lines[i..=to].join("\n");
            assert!(
                window.contains("apply_class_boxes("),
                "взгляды собраны без классовых коробок: клик по артиллерии \
                 поедет на эталонную коробку (control.script:184)"
            );
        }
        assert!(
            lines.iter().any(|l| l.contains("class_pick_boxes(&game")),
            "таблица коробок ни разу не собирается из .prop игрока"
        );
    }

    /// Клиентский путь целиком: sid класса → `.prop` игрока → коробка.
    /// Не хелпер теста, а та самая функция, которую зовёт [`pump`].
    #[test]
    fn class_boxes_come_from_the_players_game_copy() {
        use client::logic::pick::HitBox;
        let sids = vec![
            "musketeer".to_string(),
            "cannon".to_string(),
            "нет-такого-класса".to_string(),
        ];
        // Без копии игры — эталон шаблона у всех, клик работает как до кирпича.
        assert_eq!(
            super::class_pick_boxes(&sids, None),
            vec![HitBox::UNIT; 3],
            "без игры — эталонная коробка"
        );
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let boxes = super::class_pick_boxes(&sids, Some(&dir));
        assert_eq!(boxes[0], HitBox::UNIT, "мушкетёр — эталонный столбик");
        assert_eq!(
            boxes[1],
            HitBox {
                min: (-0.35, 0.1, -0.35),
                max: (0.35, 0.6, 0.35),
            },
            "пушка — своя коробка (objects/units/cannon.prop:49-54)"
        );
        assert_eq!(boxes[2], HitBox::UNIT, "файла нет — эталон, а не паника");
    }

    /// Цвет вне палитры (`>= gc_MaxColorCount = 13`) НЕ подменяется — он
    /// доезжает до материала как есть и там просто не красит:
    /// `_misc_ApplyKeyColorRecursiveChild` (`misc.script:5070`) обёрнут в
    /// `if (colorInd>=0) and (colorInd<gc_MaxColorCount)`, uniform остаётся
    /// `(0,0,0,0)`. Подмена умолчанием красила бы модель по номеру стороны —
    /// то есть выдумывала бы масть там, где у оригинала её нет (N-C13h).
    #[test]
    fn out_of_range_color_paints_nothing() {
        use client::logic::playercolor;
        let mut g = super::Game::new();
        g.set_colors(vec![200, 13, 12]);
        assert_eq!(g.color_of(0), 200, "индекс сохранён как есть");
        assert_eq!(g.color_of(1), 13);
        assert_eq!(g.color_of(2), 12, "12 — законный коричневый");
        assert!(!playercolor::applies(g.color_of(0)));
        assert!(!playercolor::applies(g.color_of(1)));
        assert!(playercolor::applies(g.color_of(2)));
        // Материал такого цвета — дефолтный: масти нет вовсе.
        assert_eq!(
            crate::render::TeamTint::new(g.color_of(0), true).cust_color,
            crate::render::TeamTint::default().cust_color,
            "цвет вне палитры не красит (misc.script:5070)"
        );
        // Хвост короткого списка по-прежнему доигран умолчанием.
        assert_eq!(g.color_of(11), playercolor::default_color(11));
    }

    /// Вторая дорога цвета — сетевая, для зашедшего по адресу: своего лобби у
    /// него нет, таблицу комнаты раздаёт хост в `Welcome`
    /// (`miscext2.script:2346` → `:2589` у оригинала). Звенья: лобби кладёт
    /// цвета в `HostArgs`, сервер — в `HostConfig`, хост шьёт их в `Welcome`,
    /// клиент применяет событием. Выпадет любое — гость снова увидит «цвет =
    /// номер стороны», и ни один тест этого не заметит.
    /// Исходник без CRLF: `include_str!` тянет файл байт в байт, а репозиторий
    /// держит `.rs` в LF только через `.gitattributes`. Отдельная функция, а не
    /// замыкание: живые эскейпы в теле замыкания `cargo fmt` разворачивает в
    /// настоящий перевод строки, и сторож молча становится no-op.
    fn wire_source(text: &str) -> String {
        text.replace("\r\n", "\n")
    }

    #[test]
    fn color_road_over_the_wire_is_wired() {
        let src = wire_source;
        let lobby = src(include_str!("lobby/host.rs"));
        assert!(
            lobby.contains("colors: match_colors(lobby),"),
            "лобби не кладёт цвета комнаты в HostArgs"
        );
        let server = src(include_str!("../../server/src/lib.rs"));
        assert!(
            server.contains("colors: args.lobby.colors.clone(),"),
            "сервер не отдаёт цвета комнаты хост-сессии"
        );
        let host = src(include_str!("../../net/src/host.rs"));
        assert!(
            host.contains("colors: self.cfg.colors.clone(),"),
            "хост не шьёт цвета комнаты в Welcome"
        );
        let this = src(include_str!("game.rs"));
        assert!(
            this.contains("if let ClientEvent::Welcome { colors, .. } = &ev {"),
            "клиент не применяет цвета из Welcome"
        );
    }
}
